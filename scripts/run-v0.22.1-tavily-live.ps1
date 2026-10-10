[CmdletBinding()]
param(
    [switch]$EnablePaidRequests,
    [string]$CredentialRef,
    [int]$MaxCredits = 4,
    [string]$ProfileDir,
    [string]$EvidenceDirectory
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if (-not $ProfileDir) { $ProfileDir = Join-Path $repo '.zen-agent' }
$evidenceBase = Join-Path $repo 'target/v0221-m5'
if (-not $EvidenceDirectory) { $EvidenceDirectory = Join-Path $evidenceBase ('live-' + [guid]::NewGuid().ToString('N')) }
$evidenceRoot = [IO.Path]::GetFullPath($EvidenceDirectory)
if (-not $evidenceRoot.StartsWith($evidenceBase + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'BLOCKED:evidence_directory_boundary' }
if (Test-Path -LiteralPath $evidenceRoot) { throw 'BLOCKED:evidence_directory_must_be_fresh' }
$taskParent = Split-Path -Parent $evidenceRoot
while ($taskParent -and (Test-Path -LiteralPath $taskParent)) {
    if ((Get-Item -LiteralPath $taskParent).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'BLOCKED:evidence_parent_alias' }
    $taskParent = Split-Path -Parent $taskParent
}
New-Item -ItemType Directory -Path $evidenceRoot -Force | Out-Null
function Sha([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function HashText([string]$Value) { [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Value))).ToLowerInvariant() }
$report = [ordered]@{ schema_revision='v0.22.1-tavily-product-live-v1'; status='BLOCKED'; phase='preflight'; release_ready=$false; paid_requests_enabled=[bool]$EnablePaidRequests; budget_upper_bound=$MaxCredits; provider_dispatches=0; evidence_directory=$evidenceRoot }
$saved = @{}
$exitCode = 2
try {
    $report.source_candidate = (& git -C $repo rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:candidate_head' }
    $status = @(& git -C $repo status --short)
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:candidate_status' }
    $report.dirty_paths = $status
    $diff = (& git -C $repo diff --binary HEAD) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:candidate_diff' }
    $untracked = @(& git -C $repo ls-files --others --exclude-standard)
    $untrackedHashes = @($untracked | Sort-Object | ForEach-Object { "$_=$(Sha (Join-Path $repo $_))" })
    $report.dirty_digest = HashText ($diff + "`n" + ($untrackedHashes -join "`n"))
    $report.dirty_digest_algorithm = 'SHA256 UTF8(git diff --binary HEAD LF + sorted untracked paths and file SHA256)'
    $report.runner_sha256 = Sha $PSCommandPath
    $report.test_sha256 = Sha (Join-Path $repo 'bins/zen-agent-service/tests/v0221_tavily_live.rs')
    $report.lock_sha256 = Sha (Join-Path $repo 'Cargo.lock')
    $report.toolchain = (& rustc +1.91.1 --version)
    $report.cargo = (& cargo +1.91.1 --version)
    if (-not $EnablePaidRequests) { throw 'BLOCKED:paid_switch_missing' }
    if ($MaxCredits -lt 1 -or $MaxCredits -gt 4) { throw 'BLOCKED:credit_limit' }
    if (-not $CredentialRef -or $CredentialRef.Length -gt 128 -or $CredentialRef -match '\s') { throw 'BLOCKED:credential_reference' }
    if ($status.Count -ne 0) { throw 'BLOCKED:dirty_candidate' }
    $profilePath = Join-Path $ProfileDir 'service.json'
    if (-not (Test-Path -LiteralPath $profilePath -PathType Leaf)) { throw 'BLOCKED:profile_missing' }
    $profile = Get-Content -LiteralPath $profilePath -Raw -Encoding UTF8 | ConvertFrom-Json
    $web = $profile.web_retrieval
    $blockers = @()
    if ($null -eq $web) { $blockers += 'web_profile_missing' }
    else {
        if (-not $web.enabled -or $web.allow_advanced -or ($web.provider -and $web.provider -cne 'tavily')) { $blockers += 'basic_profile_required' }
        if ($web.credential_ref -cne $CredentialRef) { $blockers += 'credential_reference' }
        # Omitted limits mean production defaults 20/200, which cannot enter this gate.
        if ($null -eq $web.session_credit_limit -or $null -eq $web.runtime_credit_limit -or $web.session_credit_limit -lt 1 -or $web.runtime_credit_limit -lt 1 -or $web.session_credit_limit -gt $MaxCredits -or $web.runtime_credit_limit -gt $MaxCredits) { $blockers += 'profile_credit_limit' }
    }
    if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable('TAVILY_API_KEY'))) { $blockers += 'credential_env_missing' }
    $report.blockers = $blockers
    if ($blockers.Count -ne 0) { throw ('BLOCKED:' + ($blockers -join ',')) }
    $report.profile_web_digest = HashText ($web | ConvertTo-Json -Compress)
    $liveEnvironment = @{
        'CARGO_INCREMENTAL'='0';
        'ZEN_AGENT_V0221_TAVILY_PAID'='1';
        'ZEN_AGENT_V0221_TAVILY_REFERENCE'=$CredentialRef;
        'ZEN_AGENT_V0221_TAVILY_MAX_CREDITS'=[string]$MaxCredits;
        'ZEN_AGENT_V0221_TAVILY_PROFILE'=[IO.Path]::GetFullPath($ProfileDir);
        'ZEN_AGENT_V0221_TAVILY_HEAD'=$report.source_candidate;
        'ZEN_AGENT_V0221_TAVILY_REPORT'=(Join-Path $evidenceRoot 'live-result.json')
    }
    foreach ($name in $liveEnvironment.Keys) {
        $saved[$name] = [Environment]::GetEnvironmentVariable($name)
        [Environment]::SetEnvironmentVariable($name, $liveEnvironment[$name])
    }
    $testArgs = @('+1.91.1','test','-p','zen-agent-service','--locked','--offline','-j','1','--config','profile.test.package.sha2.opt-level=3','--test','v0221_tavily_live','v0221_tavily_live_search_then_extract')
    $report.command = 'cargo ' + ($testArgs -join ' ') + ' -- --ignored --exact --nocapture'
    Push-Location $repo
    try {
        & cargo @testArgs -- --list --exact *> (Join-Path $evidenceRoot 'list.log')
        if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:test_discovery_failed' }
        $listing = Get-Content -LiteralPath (Join-Path $evidenceRoot 'list.log') -Raw
        $report.discovered = [regex]::Matches($listing,'(?m)^v0221_tavily_live_search_then_extract: test\r?$').Count
        if ($report.discovered -ne 1) { throw 'BLOCKED:live_entry_not_found' }
        $report.phase = 'execute'
        # Mark unknown before execution: a failed paid run must never be recorded as zero requests.
        $report.provider_dispatches = $null
        & cargo @testArgs -- --ignored --exact --nocapture *> (Join-Path $evidenceRoot 'live.log')
        $report.cargo_exit = $LASTEXITCODE
    } finally { Pop-Location }
    $after = @(& git -C $repo status --short)
    $afterHead = (& git -C $repo rev-parse HEAD).Trim()
    if ($after.Count -ne 0 -or $afterHead -cne $report.source_candidate) { throw 'FAIL:candidate_changed' }
    if (Test-Path -LiteralPath (Join-Path $evidenceRoot 'live-result.json')) {
        $product = Get-Content -LiteralPath (Join-Path $evidenceRoot 'live-result.json') -Raw | ConvertFrom-Json
        $report.product = $product
        $report.provider_dispatches = $product.provider_dispatches
    } else { throw 'FAIL:product_evidence_missing' }
    $actual = Get-Content -LiteralPath (Join-Path $evidenceRoot 'live.log') -Raw
    $report.executed = [regex]::Matches($actual,'test result: ok\. 1 passed; 0 failed; 0 ignored;').Count
    if ($report.cargo_exit -ne 0 -or $report.executed -ne 1 -or $product.status -cne 'PASS' -or $product.source_candidate -cne $report.source_candidate -or $product.provider_dispatches -ne 2 -or $product.budget_charged_credits -gt $MaxCredits -or -not $product.secret_absent -or -not $product.owned_resources_cleaned) { throw 'FAIL:live_product_gate' }
    $report.status = 'TAVILY_LIVE_PASS'
    $exitCode = 0
} catch {
    $reason = $_.Exception.Message
    if ($reason.StartsWith('BLOCKED:') -or $reason.StartsWith('FAIL:')) { $report.reason_code = $reason }
    else { $report.reason_code = 'runner_preflight_or_execution_failed' }
    if ($report.phase -eq 'execute') { $report.status = 'FAIL'; $exitCode=1 }
} finally {
    foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
    foreach ($logName in @('list.log','live.log','live-result.json')) {
        $path = Join-Path $evidenceRoot $logName
        if (Test-Path -LiteralPath $path) { $report[$logName.Replace('.','_')+'_sha256'] = Sha $path }
    }
    $report | ConvertTo-Json -Depth 16 | Set-Content -LiteralPath (Join-Path $evidenceRoot 'report.json') -Encoding UTF8
    [pscustomobject]@{status=$report.status;reason_code=$report.reason_code;evidence_directory=$evidenceRoot} | ConvertTo-Json -Compress
}
exit $exitCode
