# Zen Agent v0.18.3 M5 validation negative harness.
# Creates synthetic JSON under target/v0.18.3-m5-negative/ and asserts all 12 rejection cases.
# Never modifies preserved M3/M4 rehearsal stages.

[CmdletBinding()]
param(
    [string]$EvidenceRoot = 'target/v0.18.3-m5-negative'
)

$ErrorActionPreference = 'Stop'
$workspace = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$evidenceBase = [System.IO.Path]::GetFullPath($EvidenceRoot, $workspace)
$runDir = Join-Path $evidenceBase "run-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))-$PID"
New-Item -ItemType Directory -Path $runDir -Force | Out-Null

$focusedScript = Join-Path $PSScriptRoot 'validate-v0.18.3-m5-focused-gates.ps1'
$closureScript = Join-Path $PSScriptRoot 'validate-v0.18.3-m5-closure.ps1'
$candidateSha = (@(& git -C $workspace rev-parse HEAD) -join '').Trim()
$results = [System.Collections.Generic.List[object]]::new()

$requiredScripts = @($focusedScript, $closureScript)
$missing = @($requiredScripts | Where-Object { -not (Test-Path -LiteralPath $_) })
if ($missing.Count -gt 0) {
    Write-Host "M5 negative RED: missing validator scripts:"
    $missing | ForEach-Object { Write-Host "  $_" }
    throw "m5 validators missing (expected RED before implementation): $($missing -join ', ')"
}

function Write-Json([string]$Path, [object]$Object) {
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $Object | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $Path -Encoding utf8
}

function New-PassingFocused([string]$Sha) {
    [ordered]@{
        schema_version = 1
        candidate_sha = $Sha
        artifact_version = '0.18.3'
        policy = 'Next'
        status = 'PASS'
        m4_core = [ordered]@{ status = 'PASS'; candidate_sha = $Sha; production_default_policy = 'Next' }
        commands = @(
            [ordered]@{ command = 'cargo test -p zen-agent-cli --test cli_domain_tree_smoke'; discovered_tests = 1; exit_code = 0; duration_ms = 1 }
        )
        packages = @(
            [ordered]@{ command = 'cargo test -p zen-agent-client -q'; discovered_tests = 1; exit_code = 0; duration_ms = 1 }
        )
        scans = @(
            [ordered]@{ name = 'production_default_policy'; passed = $true; detail = 'Next' }
            [ordered]@{ name = 'security_sentinel'; passed = $true; detail = 'absent' }
        )
        failure = $null
    }
}

function New-PassingWindows([string]$Sha) {
    [ordered]@{
        schema_version = 1
        platform = 'windows'
        pty_backend = 'ConPTY via portable-pty'
        candidate_sha = $Sha
        status = 'PASS'
        scenarios = @(
            [ordered]@{ id = 'default_root_next'; core_behavior = $true; command = 'cargo test ...'; discovered_tests = 1; exit_code = 0; surface_marker = 'connection:'; sentinel_absent = $true; terminal_restored = $true; duration_ms = 1 }
        )
        failure = $null
    }
}

function New-LinuxNotObserved([string]$Sha) {
    [ordered]@{
        schema_version = 1
        platform = 'linux'
        candidate_sha = $Sha
        status = 'NOT_OBSERVED'
        commands_executed = 0
        reason = 'no Linux runner attached during M5 execution'
        inferred_from_windows = $false
        owner = 'v0.18.3 Linux PTY qualification before v0.18.4 entry'
    }
}

function Assert-Rejected([string]$Name, [string]$Expected, [scriptblock]$Action) {
    $output = @()
    $exitCode = 0
    try {
        $output = @(& $Action 2>&1 | ForEach-Object { "$_" })
        $exitCode = $LASTEXITCODE
        if ($null -eq $exitCode) { $exitCode = 0 }
    }
    catch {
        $output += $_.Exception.Message
        $exitCode = 1
    }
    $text = $output -join "`n"
    if ($exitCode -eq 0) {
        throw "negative case unexpectedly passed: $Name`n$text"
    }
    if ($text -notmatch $Expected) {
        throw "negative case '$Name' did not report '$Expected': $text"
    }
    $results.Add([ordered]@{ name = $Name; exit_code = $exitCode; expected = $Expected; result = 'PASS' })
    Write-Host "PASS negative: $Name"
}

# Capture M3/M4 stage hashes to prove negatives do not mutate them.
function Get-StageFingerprint([string]$StageRel) {
    $stage = Join-Path $workspace $StageRel
    $files = @(
        'candidate-manifest.json'
        'previous-manifest.json'
        'rehearsal-transcript.json'
    )
    $parts = foreach ($f in $files) {
        $p = Join-Path $stage $f
        if (Test-Path -LiteralPath $p) {
            (Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash
        }
        else {
            'MISSING'
        }
    }
    ($parts -join '|')
}

$m3Before = Get-StageFingerprint 'target/v0.18.3-m3-rehearsal'
$m4Before = Get-StageFingerprint 'target/v0.18.3-m4-default-switch-attempt-2'

# --- dirty_workspace ---
Assert-Rejected 'dirty_workspace' 'workspace must be clean|dirty' {
    $marker = Join-Path $workspace ".m5-negative-dirty-$PID"
    try {
        New-Item -ItemType File -Path $marker | Out-Null
        & pwsh -NoProfile -File $focusedScript -CandidateSha $candidateSha -EvidencePath (Join-Path $runDir 'dirty-focused.json')
    }
    finally {
        Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
    }
}

# --- candidate_sha_mismatch ---
Assert-Rejected 'candidate_sha_mismatch' 'HEAD|candidate|mismatch|not current' {
    $wrong = '0123456789abcdef0123456789abcdef01234567'
    & pwsh -NoProfile -File $focusedScript -CandidateSha $wrong -EvidencePath (Join-Path $runDir 'sha-mismatch-focused.json')
}

# --- zero_discovery (via closure on synthetic focused JSON) ---
Assert-Rejected 'zero_discovery' 'zero discovery|discovered_tests' {
    $focused = New-PassingFocused $candidateSha
    $focused.commands[0].discovered_tests = 0
    $focused.status = 'PASS'
    $fp = Join-Path $runDir 'zero-discovery-focused.json'
    $wp = Join-Path $runDir 'zero-discovery-windows.json'
    $lp = Join-Path $runDir 'zero-discovery-linux.json'
    Write-Json $fp $focused
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'zero-discovery-closure.json')
}

# --- nonzero_command_exit ---
Assert-Rejected 'nonzero_command_exit' 'exit_code|nonzero|command failed|failed with exit' {
    $focused = New-PassingFocused $candidateSha
    $focused.commands[0].exit_code = 1
    $focused.status = 'PASS'
    $fp = Join-Path $runDir 'exit-focused.json'
    $wp = Join-Path $runDir 'exit-windows.json'
    $lp = Join-Path $runDir 'exit-linux.json'
    Write-Json $fp $focused
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'exit-closure.json')
}

# --- failed_security_scan ---
Assert-Rejected 'failed_security_scan' 'security|scan failed|sentinel' {
    $focused = New-PassingFocused $candidateSha
    $focused.scans = @(
        [ordered]@{ name = 'security_sentinel'; passed = $false; detail = 'sentinel present' }
    )
    $focused.status = 'PASS'
    $fp = Join-Path $runDir 'sec-focused.json'
    $wp = Join-Path $runDir 'sec-windows.json'
    $lp = Join-Path $runDir 'sec-linux.json'
    Write-Json $fp $focused
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'sec-closure.json')
}

# --- windows_sha_mismatch ---
Assert-Rejected 'windows_sha_mismatch' 'windows.*sha|candidate_sha|SHA mismatch' {
    $fp = Join-Path $runDir 'winsha-focused.json'
    $wp = Join-Path $runDir 'winsha-windows.json'
    $lp = Join-Path $runDir 'winsha-linux.json'
    Write-Json $fp (New-PassingFocused $candidateSha)
    $win = New-PassingWindows $candidateSha
    $win.candidate_sha = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
    Write-Json $wp $win
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'winsha-closure.json')
}

# --- linux_claim_without_linux_os ---
Assert-Rejected 'linux_claim_without_linux_os' 'NOT_OBSERVED|commands_executed|Linux OS|without linux' {
    $fp = Join-Path $runDir 'linuxos-focused.json'
    $wp = Join-Path $runDir 'linuxos-windows.json'
    $lp = Join-Path $runDir 'linuxos-linux.json'
    Write-Json $fp (New-PassingFocused $candidateSha)
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp ([ordered]@{
            schema_version = 1
            platform = 'linux'
            candidate_sha = $candidateSha
            status = 'PASS'
            commands_executed = 0
            os_name = 'Windows_NT'
            inferred_from_windows = $false
            scenarios = @()
            failure = $null
        })
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'linuxos-closure.json')
}

# --- linux_core_failure_classified_non_core ---
Assert-Rejected 'linux_core_failure_classified_non_core' 'core_behavior|NON_CORE|core failure' {
    $fp = Join-Path $runDir 'linuxcore-focused.json'
    $wp = Join-Path $runDir 'linuxcore-windows.json'
    $lp = Join-Path $runDir 'linuxcore-linux.json'
    Write-Json $fp (New-PassingFocused $candidateSha)
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp ([ordered]@{
            schema_version = 1
            platform = 'linux'
            candidate_sha = $candidateSha
            status = 'NON_CORE_FAIL'
            commands_executed = 1
            os_name = 'Linux'
            inferred_from_windows = $false
            scenarios = @(
                [ordered]@{
                    id = 'default_root_next'
                    core_behavior = $true
                    command = 'cargo test ...'
                    discovered_tests = 1
                    exit_code = 1
                    surface_marker = $null
                    sentinel_absent = $true
                    terminal_restored = $false
                    duration_ms = 1
                }
            )
            failure = 'default_root_next failed'
            owner = 'test'
        })
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'linuxcore-closure.json')
}

# --- conditional_marked_v0_18_4_eligible ---
Assert-Rejected 'conditional_marked_v0_18_4_eligible' 'v0\.18\.4|eligible|FORBIDDEN|Conditional' {
    $fp = Join-Path $runDir 'eligible-focused.json'
    $wp = Join-Path $runDir 'eligible-windows.json'
    $lp = Join-Path $runDir 'eligible-linux.json'
    Write-Json $fp (New-PassingFocused $candidateSha)
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -ExpectedClassification 'Implemented / Default-switched' `
        -ExpectedV0184Entry true `
        -OutputPath (Join-Path $runDir 'eligible-closure.json')
}

# --- rollback_required_but_missing ---
Assert-Rejected 'rollback_required_but_missing' 'rollback|Level 2|missing' {
    $focused = New-PassingFocused $candidateSha
    $focused.status = 'FAIL'
    $focused.m4_core.status = 'FAIL'
    $focused.failure = 'core gate failed'
    $fp = Join-Path $runDir 'rbmissing-focused.json'
    $wp = Join-Path $runDir 'rbmissing-windows.json'
    $lp = Join-Path $runDir 'rbmissing-linux.json'
    Write-Json $fp $focused
    $win = New-PassingWindows $candidateSha
    $win.status = 'FAIL'
    $win.failure = 'windows core failed'
    Write-Json $wp $win
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -OutputPath (Join-Path $runDir 'rbmissing-closure.json')
}

# --- rollback_failure_with_release_closure ---
Assert-Rejected 'rollback_failure_with_release_closure' 'Blocked|rollback incomplete|release.closure' {
    $focused = New-PassingFocused $candidateSha
    $focused.status = 'FAIL'
    $focused.m4_core.status = 'FAIL'
    $focused.failure = 'core gate failed'
    $fp = Join-Path $runDir 'rbfail-focused.json'
    $wp = Join-Path $runDir 'rbfail-windows.json'
    $lp = Join-Path $runDir 'rbfail-linux.json'
    $rp = Join-Path $runDir 'rbfail-rollback.json'
    Write-Json $fp $focused
    $win = New-PassingWindows $candidateSha
    $win.status = 'FAIL'
    Write-Json $wp $win
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    Write-Json $rp ([ordered]@{
            schema_version = 1
            candidate_sha = $candidateSha
            status = 'FAIL'
            level2_complete = $false
            final_default_known = $false
            restore_failure = 'incomplete matching set'
            allow_release_closure = $true
        })
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -RollbackEvidencePath $rp `
        -ReleaseClosurePath (Join-Path $runDir 'forbidden-release-closure.md') `
        -OutputPath (Join-Path $runDir 'rbfail-closure.json')
}

# --- non_document_descendant_after_freeze ---
Assert-Rejected 'non_document_descendant_after_freeze' 'non-document|docs/|after freeze|descendant' {
    $fp = Join-Path $runDir 'nondoc-focused.json'
    $wp = Join-Path $runDir 'nondoc-windows.json'
    $lp = Join-Path $runDir 'nondoc-linux.json'
    Write-Json $fp (New-PassingFocused $candidateSha)
    Write-Json $wp (New-PassingWindows $candidateSha)
    Write-Json $lp (New-LinuxNotObserved $candidateSha)
    & pwsh -NoProfile -File $closureScript `
        -CandidateSha $candidateSha `
        -FocusedEvidencePath $fp `
        -WindowsEvidencePath $wp `
        -LinuxEvidencePath $lp `
        -FrozenCandidateSha $candidateSha `
        -SimulateNonDocumentChange 'scripts/fake-post-freeze.rs' `
        -OutputPath (Join-Path $runDir 'nondoc-closure.json')
}

$m3After = Get-StageFingerprint 'target/v0.18.3-m3-rehearsal'
$m4After = Get-StageFingerprint 'target/v0.18.3-m4-default-switch-attempt-2'
if ($m3Before -ne $m3After) { throw 'preserved M3 stage fingerprint changed during negatives' }
if ($m4Before -ne $m4After) { throw 'preserved M4 stage fingerprint changed during negatives' }

if ($results.Count -ne 12) {
    throw "expected exactly 12 rejection cases, observed $($results.Count)"
}

$resultPath = Join-Path $runDir 'negative-validation-results.json'
[ordered]@{
    result = 'PASS'
    candidate_sha = $candidateSha
    case_count = $results.Count
    cases = @($results)
    m3_stage_fingerprint = $m3Before
    m4_stage_fingerprint = $m4Before
} | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $resultPath -Encoding utf8

Write-Host "M5 negative validation PASS: $resultPath"
exit 0
