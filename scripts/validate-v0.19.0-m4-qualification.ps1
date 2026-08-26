param(
    [Parameter(Mandatory)][string]$CandidateSha,
    [Parameter(Mandatory)][string]$BaselinePath,
    [Parameter(Mandatory)][string]$PromotionPath,
    [Parameter(Mandatory)][string]$LiveCanaryPath,
    [Parameter(Mandatory)][string]$RollbackPath,
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$repoRoot = Split-Path -Parent $PSScriptRoot
$blocking = [System.Collections.Generic.List[string]]::new()
$gateRows = [System.Collections.Generic.List[object]]::new()

function Add-BlockingReason([string]$Reason) {
    if (-not $blocking.Contains($Reason)) { $blocking.Add($Reason) }
}

function Resolve-RepoPath([string]$Path) {
    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
}

function Read-Manifest([string]$Path, [string]$Label) {
    $fullPath = Resolve-RepoPath $Path
    if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) {
        throw "m4.qualification.$Label`_missing"
    }
    return [ordered]@{
        label = $Label
        path = $fullPath
        sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $fullPath).Hash.ToLowerInvariant()
        value = (Get-Content -Raw -LiteralPath $fullPath | ConvertFrom-Json)
    }
}

function Test-Ancestor([string]$Ancestor, [string]$Descendant) {
    if ([string]::IsNullOrWhiteSpace($Ancestor)) { return $false }
    $null = & git -C $repoRoot merge-base --is-ancestor $Ancestor $Descendant 2>$null
    return $LASTEXITCODE -eq 0
}

function Get-TextSha256([string]$Text) {
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($Text)
    $hash = [System.Security.Cryptography.SHA256]::HashData($bytes)
    return [Convert]::ToHexString($hash).ToLowerInvariant()
}

function Get-DiscoveryCount([object[]]$Output) {
    [long]$count = 0
    foreach ($item in $Output) {
        $line = $item.ToString()
        if ($line -match 'running\s+(\d+)\s+tests?') {
            $count += [long]$Matches[1]
        }
    }
    return $count
}

function Invoke-GateCommand(
    [string]$Id,
    [string]$Executable,
    [string[]]$Arguments,
    [bool]$RequireDiscovery
) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $output = @(& $Executable @Arguments 2>&1)
    $exitCode = $LASTEXITCODE
    $watch.Stop()
    $discovered = if ($RequireDiscovery) { Get-DiscoveryCount $output } else { $null }
    $status = if ($exitCode -eq 0 -and (-not $RequireDiscovery -or $discovered -gt 0)) {
        'PASS'
    } else {
        'BLOCKED'
    }
    $rendered = $output | ForEach-Object { $_.ToString() }
    $gateRows.Add([ordered]@{
        id = $Id
        status = $status
        exit_code = $exitCode
        discovered_test_count = $discovered
        duration_ms = $watch.ElapsedMilliseconds
        output_sha256 = Get-TextSha256 ($rendered -join "`n")
    })
    if ($status -ne 'PASS') {
        if ($RequireDiscovery -and $exitCode -eq 0 -and $discovered -eq 0) {
            Add-BlockingReason 'zero_discovery_test_row'
        }
        Add-BlockingReason "gate_failed:$Id"
    }
}

function Find-ForbiddenFields($Node, [string]$Path = '$') {
    $forbidden = @('raw_prompt', 'prompt_text', 'credential', 'api_key', 'authorization', 'authorization_header', 'provider_response', 'response_text', 'tool_arguments', 'arguments_json')
    if ($null -eq $Node) { return }
    if ($Node -is [System.Collections.IDictionary]) {
        foreach ($key in $Node.Keys) {
            $name = [string]$key
            if ($name.ToLowerInvariant() -in $forbidden) { Add-BlockingReason "forbidden_field:$name" }
            Find-ForbiddenFields $Node[$key] "$Path.$name"
        }
        return
    }
    if ($Node -is [pscustomobject]) {
        foreach ($property in $Node.PSObject.Properties) {
            $name = [string]$property.Name
            if ($name.ToLowerInvariant() -in $forbidden) { Add-BlockingReason "forbidden_field:$name" }
            Find-ForbiddenFields $property.Value "$Path.$name"
        }
        return
    }
    if ($Node -is [System.Collections.IEnumerable] -and $Node -isnot [string]) {
        foreach ($item in $Node) { Find-ForbiddenFields $item $Path }
    }
}

function Test-ForbiddenScopeClaims($Node) {
    if ($null -eq $Node) { return }
    if ($Node -is [string]) {
        if ($Node -match '(?i)\bfrontier\b|ReplayFrame|LLM[-_ ]fold') {
            Add-BlockingReason 'forbidden_scope_claim'
        }
        return
    }
    if ($Node -is [System.Collections.IDictionary]) {
        foreach ($value in $Node.Values) { Test-ForbiddenScopeClaims $value }
        return
    }
    if ($Node -is [pscustomobject]) {
        foreach ($property in $Node.PSObject.Properties) { Test-ForbiddenScopeClaims $property.Value }
        return
    }
    if ($Node -is [System.Collections.IEnumerable]) {
        foreach ($item in $Node) { Test-ForbiddenScopeClaims $item }
    }
}

function Add-TestEvidenceRows($Evidence) {
    foreach ($row in @($Evidence.rows)) {
        $gateRows.Add([ordered]@{
            id = [string]$row.id
            status = [string]$row.status
            exit_code = [int]$row.exit_code
            discovered_test_count = $row.discovered_test_count
            duration_ms = 0
            output_sha256 = ('0' * 64)
        })
    }
}

$baselineRecord = Read-Manifest $BaselinePath 'baseline'
$promotionRecord = Read-Manifest $PromotionPath 'promotion'
$liveRecord = Read-Manifest $LiveCanaryPath 'live_canary'
$rollbackRecord = Read-Manifest $RollbackPath 'rollback'
$baseline = $baselineRecord.value
$promotion = $promotionRecord.value
$live = $liveRecord.value
$rollback = $rollbackRecord.value
$headSha = (& git -C $repoRoot rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0) { throw 'm4.qualification.git_head_unavailable' }

if ($CandidateSha -ne $headSha) { Add-BlockingReason 'candidate_sha_mismatch' }
if ($baseline.schema_version -ne 'v0.19.0-m4-baseline-v1' -or $baseline.status -ne 'PASS') {
    Add-BlockingReason 'baseline_not_pass'
}
if ($promotion.schema_version -ne 'v0.19.0-m4-promotion-v1' -or $promotion.status -ne 'PASS') {
    Add-BlockingReason 'promotion_not_pass'
}
$shadowStatus = if ($promotion.PSObject.Properties.Name -contains 'shadow_status') {
    [string]$promotion.shadow_status
} else {
    [string]$promotion.status
}
if ($shadowStatus -ne 'PASS') { Add-BlockingReason 'shadow_not_pass' }
if ($live.schema_version -ne 'v0.19.0-m4-live-canary-v1' -or $live.status -ne 'PASS') {
    Add-BlockingReason 'live_not_pass'
}
if ($rollback.schema_version -ne 'v0.19.0-m4-rollback-v1' -or $rollback.status -ne 'PASS') {
    Add-BlockingReason 'rollback_not_pass'
}
if ([string]$promotion.candidate_sha -ne $CandidateSha) { Add-BlockingReason 'promotion_candidate_sha_mismatch' }
if ([string]$live.candidate_sha -ne $CandidateSha) { Add-BlockingReason 'live_candidate_sha_mismatch' }
if ([string]$rollback.candidate_sha -ne $CandidateSha) { Add-BlockingReason 'rollback_candidate_sha_mismatch' }
if (-not (Test-Ancestor ([string]$baseline.baseline_sha) $CandidateSha) -or
    -not (Test-Ancestor ([string]$baseline.candidate_sha) $CandidateSha)) {
    Add-BlockingReason 'baseline_ancestry_invalid'
}
if ([int]$promotion.real_provider_result_count -le 0 -or [int]$live.provider_result_count -le 0) {
    Add-BlockingReason 'real_provider_result_missing'
}
if ([string]::IsNullOrWhiteSpace([string]$live.provider) -or
    [string]::IsNullOrWhiteSpace([string]$live.model) -or
    $null -eq $live.actual_input_tokens -or
    $live.guard_state -ne 'safe' -or
    $live.provider_call_allowed -ne $true -or
    [int]$live.provider_context_overflow_count -ne 0) {
    Add-BlockingReason 'actual_provider_disposition_missing'
}
if ($rollback.rollback_legacy_digest_matches_initial -ne $true -or
    $rollback.oversized_provider_calls_zero -ne $true -or
    $rollback.runtime_events_before_rollback_readable -ne $true -or
    $rollback.original_override_restored -ne $true) {
    Add-BlockingReason 'rollback_contract_failed'
}
foreach ($record in @($baselineRecord, $promotionRecord, $liveRecord, $rollbackRecord)) {
    Find-ForbiddenFields $record.value
    Test-ForbiddenScopeClaims $record.value
}

$testEvidencePath = $env:ZEN_AGENT_M4_QUALIFICATION_TEST_EVIDENCE
$workspaceVersion = $null
if (-not [string]::IsNullOrWhiteSpace($testEvidencePath)) {
    $testEvidence = Get-Content -Raw -LiteralPath $testEvidencePath | ConvertFrom-Json
    if ($testEvidence.schema_version -ne 'v0.19.0-m4-qualification-test-evidence-v1') {
        Add-BlockingReason 'test_evidence_schema_invalid'
    }
    Add-TestEvidenceRows $testEvidence
    $workspaceVersion = [string]$testEvidence.workspace_version
    Find-ForbiddenFields $testEvidence
    Test-ForbiddenScopeClaims $testEvidence
    Add-BlockingReason 'test_evidence_not_qualifiable'
} elseif ($blocking.Count -eq 0) {
    $previousJobs = $env:CARGO_BUILD_JOBS
    try {
        $env:CARGO_BUILD_JOBS = '1'
        $focus = @(
            @('zen-agent-domain','context_domain_smoke'),
            @('zen-agent-domain','runtime_event_domain_smoke'),
            @('zen-agent-app','provider_attempt_preparation_smoke'),
            @('zen-agent-app','context_planning_promotion_smoke'),
            @('zen-agent-app','submit_prompt_smoke'),
            @('zen-agent-app','tool_turn_loop_smoke'),
            @('zen-agent-app','reduction_replay_corpus_smoke'),
            @('zen-agent-app','compression_recovery_smoke'),
            @('zen-agent-app','diagnostics_runtime_smoke'),
            @('zen-agent-app','profile_prompt_assembly_smoke'),
            @('zen-agent-app','memory_context_smoke'),
            @('zen-agent-app','knowledge_prompt_context_smoke'),
            @('zen-agent-app','model_reliability_runtime_smoke'),
            @('zen-agent-app','turn_cancellation_smoke'),
            @('zen-agent-app','resume_interrupt_smoke')
        )
        foreach ($item in $focus) {
            Invoke-GateCommand "focus.$($item[1])" 'cargo' @('test','-p',$item[0],'--test',$item[1],'--','--nocapture') $true
        }

        foreach ($package in @('zen-agent-domain','zen-agent-core','zen-agent-ports','zen-agent-adapters','zen-agent-app','zen-agent-proto','zen-agent-service')) {
            Invoke-GateCommand "crate.$package" 'cargo' @('test','-p',$package,'-q') $true
        }
        Invoke-GateCommand 'static.clippy' 'cargo' @('clippy','-p','zen-agent-domain','-p','zen-agent-app','--all-targets','--no-deps','--','-D','warnings') $false

        $metadataOutput = @(& cargo metadata --no-deps --format-version 1 2>&1)
        $metadataExit = $LASTEXITCODE
        $metadataText = ($metadataOutput | ForEach-Object { $_.ToString() }) -join "`n"
        $gateRows.Add([ordered]@{
            id = 'static.cargo_metadata'; status = $(if ($metadataExit -eq 0) { 'PASS' } else { 'BLOCKED' })
            exit_code = $metadataExit; discovered_test_count = $null; duration_ms = 0
            output_sha256 = Get-TextSha256 $metadataText
        })
        if ($metadataExit -ne 0) {
            Add-BlockingReason 'gate_failed:static.cargo_metadata'
        } else {
            $metadata = $metadataText | ConvertFrom-Json
            $versions = @($metadata.packages.version | Sort-Object -Unique)
            if ($versions.Count -ne 1) {
                Add-BlockingReason 'workspace_version_mixed'
            } else {
                $workspaceVersion = [string]$versions[0]
            }
            foreach ($package in @($metadata.packages.name | Sort-Object -Unique)) {
                Invoke-GateCommand "static.rustfmt.$package" 'cargo' @('fmt','-p',$package,'--','--check') $false
            }
        }
        Invoke-GateCommand 'workspace.serialized' 'cargo' @('test','-q','-j','1') $true

        $forbiddenOutput = @(& rg -n 'struct ReplayFrame|FrontierStore|frontier_cas|tool_llm_summarizer_enabled:\s*true|transcript_llm_autocompact_enabled:\s*true' 'crates/zen-agent-app/src' 'crates/zen-agent-domain/src' 2>&1)
        $forbiddenExit = $LASTEXITCODE
        $duplicatesOutput = @(& rg -n 'plan_context\(|render_context_plan\(|evaluate_final_hard_limit\(' 'crates/zen-agent-app/src/app' 'crates/zen-agent-app/src/session/workflow' 2>&1)
        $duplicatesExit = $LASTEXITCODE
        $scopePass = $forbiddenExit -eq 1 -and $duplicatesExit -eq 1
        $scopeText = (@($forbiddenOutput) + @($duplicatesOutput) | ForEach-Object { $_.ToString() }) -join "`n"
        $gateRows.Add([ordered]@{
            id = 'static.scope_redaction'; status = $(if ($scopePass) { 'PASS' } else { 'BLOCKED' })
            exit_code = $(if ($scopePass) { 0 } else { 1 }); discovered_test_count = $null; duration_ms = 0
            output_sha256 = Get-TextSha256 $scopeText
        })
        if (-not $scopePass) { Add-BlockingReason 'forbidden_scope_or_duplicate_preparation' }
    } finally {
        $env:CARGO_BUILD_JOBS = $previousJobs
    }
}

if ($workspaceVersion -ne '0.18.4') { Add-BlockingReason 'workspace_version_changed' }
$serialized = @($gateRows | Where-Object { $_.id -eq 'workspace.serialized' })
if ($serialized.Count -eq 0) {
    Add-BlockingReason 'serialized_workspace_gate_missing'
} elseif ($serialized.Count -ne 1 -or $serialized[0].status -ne 'PASS' -or [int]$serialized[0].exit_code -ne 0) {
    Add-BlockingReason 'serialized_workspace_gate_not_pass'
}
foreach ($row in @($gateRows)) {
    if ($null -ne $row.discovered_test_count -and [long]$row.discovered_test_count -le 0) {
        Add-BlockingReason 'zero_discovery_test_row'
    }
}

$allowedDirty = @(
    'docs/architecture/v0.19/2026-08-08-zen-agent-v0.19-development-milestones.md',
    'docs/architecture/v0.19/2026-08-08-zen-agent-v0.19-long-session-endurance-design.md',
    'docs/architecture/v0.19/v0.19.0/2026-08-08-zen-agent-v0.19.0-deterministic-long-session-endurance-design.md',
    'docs/architecture/v0.19/v0.19.0/2026-08-08-zen-agent-v0.19.0-development-milestones.md'
)
$dirty = @(& git -C $repoRoot status --porcelain=v1 --untracked-files=all)
foreach ($line in $dirty) {
    if ($line.Length -lt 4) { continue }
    $path = $line.Substring(3).Replace('\\','/')
    if ($path -notin $allowedDirty) { Add-BlockingReason 'candidate_worktree_not_frozen' }
}

$outputFullPath = Resolve-RepoPath $OutputPath
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outputFullPath) | Out-Null
$manifest = [ordered]@{
    schema_version = 'v0.19.0-m4-qualification-v1'
    candidate_label = 'M4_RUNTIME_CANDIDATE'
    status = $(if ($blocking.Count -eq 0) { 'PASS' } else { 'BLOCKED' })
    candidate_sha = $CandidateSha
    measured_at = [DateTimeOffset]::UtcNow.ToString('O')
    workspace_version = $workspaceVersion
    input_manifests = @($baselineRecord, $promotionRecord, $liveRecord, $rollbackRecord | ForEach-Object {
        [ordered]@{ label = $_.label; file = [System.IO.Path]::GetFileName($_.path); sha256 = $_.sha256 }
    })
    gate_rows = @($gateRows)
    serialized_workspace_regression = $(if ($serialized.Count -eq 1) { $serialized[0].status } else { 'MISSING' })
    scope_redaction_gate = $(
        $scope = @($gateRows | Where-Object { $_.id -eq 'static.scope_redaction' })
        if ($scope.Count -eq 1) { $scope[0].status } else { 'MISSING' }
    )
    blocking_reasons = @($blocking)
    redaction = 'bounded hashes, counts, statuses, versions, durations, and exit codes only'
}
$manifest | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $outputFullPath -Encoding utf8
if ($blocking.Count -ne 0) {
    throw ('m4.qualification.blocked:' + ($blocking -join ','))
}
Write-Output "M4 qualification status=PASS candidate_sha=$CandidateSha output=$OutputPath"
