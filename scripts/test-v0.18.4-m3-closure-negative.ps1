# Negative truth-table coverage for the v0.18.4 M3 closure validator.

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$validator = Join-Path $PSScriptRoot 'validate-v0.18.4-m3-closure.ps1'
$scratch = Join-Path $workspaceRoot 'target/v0.18.4-m3/closure-negative'
$candidate = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
New-Item -ItemType Directory -Path $scratch -Force | Out-Null

$requiredScenarioIds = @(
    'canonical_root_tui'
    'canonical_chat_tui'
    'canonical_launch_restore'
    'terminal_restore_normal_error_panic'
    'composer_input_paste_submit'
    'resize_scroll_layout'
    'operator_navigation'
    'plain_repl_mode'
    'piped_ask_mode'
    'each_line_mode'
    'ctrl_c_ctrl_q'
    'artifact_identity_and_sentinel'
)

function New-ScenarioRows {
    @($requiredScenarioIds | ForEach-Object {
            [ordered]@{
                id = $_
                core_behavior = $true
                command = "cargo test $_"
                discovered_tests = 1
                exit_code = 0
                surface_marker = 'ok'
                sentinel_absent = $true
                terminal_restored = $true
                duration_ms = 10
            }
        })
}

function Write-JsonFile([string]$Path, [object]$Object) {
    $Object | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $Path -Encoding utf8
    $Path
}

$validSecurity = [ordered]@{
    schema_version = 1
    status = 'PASS'
    candidate_sha = $candidate
    artifact_version = '0.18.4'
    legacy_fallback_references = 0
    secret_sentinel_failures = 0
    dependency_failures = 0
    tool_result_max_bytes = 65536
    commands = @([ordered]@{ package = 'zen-agent-client'; test = 'v0_18_4_m3_tool_completion_snapshot'; discovered_tests = 1; exit_code = 0 })
}
$validPerformance = [ordered]@{
    schema_version = 1
    status = 'PASS'
    candidate_sha = $candidate
    artifact_version = '0.18.4'
    baseline_comparable = $true
    metrics = @(
        [ordered]@{ scenario = 'stable_scroll_visible_query'; samples = 200; median_p95_us = 2; absolute_limit_us = 16000; baseline_us = 2; regression_basis_points = 0; result = 'PASS' }
    )
}
$validWindows = [ordered]@{
    schema_version = 1
    platform = 'windows'
    pty_backend = 'ConPTY via portable-pty'
    os_name = 'Windows_NT'
    candidate_sha = $candidate
    artifact_version = '0.18.4'
    serialized_workspace_final_gate = 'NOT RUN'
    status = 'PASS'
    scenarios = @(New-ScenarioRows)
}
$validLinux = [ordered]@{
    schema_version = 1
    platform = 'linux'
    pty_backend = 'native PTY via portable-pty'
    os_name = 'Linux'
    candidate_sha = $candidate
    artifact_version = '0.18.4'
    serialized_workspace_final_gate = 'NOT RUN'
    status = 'PASS'
    inferred_from_windows = $false
    commands_executed = 12
    scenarios = @(New-ScenarioRows)
}

$validSecurityPath = Write-JsonFile (Join-Path $scratch 'valid-security.json') $validSecurity
$validPerformancePath = Write-JsonFile (Join-Path $scratch 'valid-performance.json') $validPerformance
$validWindowsPath = Write-JsonFile (Join-Path $scratch 'valid-windows.json') $validWindows
$validLinuxPath = Write-JsonFile (Join-Path $scratch 'valid-linux.json') $validLinux

$validHashBefore = @(
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validSecurityPath).Hash
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validPerformancePath).Hash
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validWindowsPath).Hash
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validLinuxPath).Hash
) -join ':'

function Invoke-Closure([string]$Name, [string]$Security, [string]$Performance, [string]$Windows, [string]$Linux, [string]$Sha = $candidate) {
    $evidence = Join-Path $scratch "$Name-decision.json"
    & pwsh -NoProfile -File $validator `
        -CandidateSha $Sha `
        -SecurityEvidence $Security `
        -PerformanceEvidence $Performance `
        -WindowsEvidence $Windows `
        -LinuxEvidence $Linux `
        -OutputPath $evidence *> $null
    [pscustomobject]@{ ExitCode = $LASTEXITCODE; Path = $evidence }
}

$result = Invoke-Closure 'valid' $validSecurityPath $validPerformancePath $validWindowsPath $validLinuxPath
if ($result.ExitCode -ne 0) { throw 'valid closure fixture was rejected' }
$decision = Get-Content -Raw -LiteralPath $result.Path | ConvertFrom-Json
if ($decision.status -cne 'PASS' -or $decision.m4_entry -cne 'ALLOWED') {
    throw 'valid closure fixture did not yield PASS/ALLOWED'
}
Write-Host 'PASS positive: valid'

function Assert-Rejected([string]$Name, [scriptblock]$Mutate) {
    $sec = Get-Content -Raw -LiteralPath $validSecurityPath | ConvertFrom-Json -Depth 12
    $perf = Get-Content -Raw -LiteralPath $validPerformancePath | ConvertFrom-Json -Depth 12
    $win = Get-Content -Raw -LiteralPath $validWindowsPath | ConvertFrom-Json -Depth 12
    $lin = Get-Content -Raw -LiteralPath $validLinuxPath | ConvertFrom-Json -Depth 12
    $sha = $candidate
    $bundle = [pscustomobject]@{ Security = $sec; Performance = $perf; Windows = $win; Linux = $lin; Sha = $sha; SkipSecurity = $false }
    & $Mutate $bundle

    $secPath = if ($bundle.SkipSecurity) { Join-Path $scratch "$Name-missing-security.json" } else { Write-JsonFile (Join-Path $scratch "$Name-security.json") $bundle.Security }
    $perfPath = Write-JsonFile (Join-Path $scratch "$Name-performance.json") $bundle.Performance
    $winPath = Write-JsonFile (Join-Path $scratch "$Name-windows.json") $bundle.Windows
    $linPath = Write-JsonFile (Join-Path $scratch "$Name-linux.json") $bundle.Linux

    $outcome = Invoke-Closure $Name $secPath $perfPath $winPath $linPath $bundle.Sha
    if ($outcome.ExitCode -eq 0) { throw "negative case unexpectedly accepted: $Name" }
    $blocked = Get-Content -Raw -LiteralPath $outcome.Path | ConvertFrom-Json
    if ($blocked.status -cne 'BLOCKED' -or $blocked.m4_entry -cne 'FORBIDDEN') {
        throw "negative case did not serialize BLOCKED/FORBIDDEN: $Name"
    }
    Write-Host "PASS negative: $Name"
}

Assert-Rejected 'missing-file' { param($b) $b.SkipSecurity = $true }
Assert-Rejected 'security-fail' { param($b) $b.Security.status = 'FAIL' }
Assert-Rejected 'performance-fail' { param($b) $b.Performance.status = 'FAIL' }
Assert-Rejected 'windows-fail' { param($b) $b.Windows.status = 'FAIL' }
Assert-Rejected 'linux-fail' { param($b) $b.Linux.status = 'FAIL' }
Assert-Rejected 'missing-scenario' {
    param($b)
    $b.Windows.scenarios = @($b.Windows.scenarios | Where-Object { $_.id -ne 'ctrl_c_ctrl_q' })
}
Assert-Rejected 'duplicate-scenario' {
    param($b)
    $b.Linux.scenarios = @($b.Linux.scenarios + $b.Linux.scenarios[0])
}
Assert-Rejected 'zero-discovery' {
    param($b)
    $b.Windows.scenarios[0].discovered_tests = 0
}
Assert-Rejected 'sentinel-false' {
    param($b)
    $b.Windows.scenarios[0].sentinel_absent = $false
}
Assert-Rejected 'restore-false' {
    param($b)
    $b.Linux.scenarios[0].terminal_restored = $false
}
Assert-Rejected 'linux-inferred' {
    param($b)
    $b.Linux.inferred_from_windows = $true
}
Assert-Rejected 'os-mismatch' {
    param($b)
    $b.Linux.os_name = 'Darwin'
}
Assert-Rejected 'mixed-sha' {
    param($b)
    $b.Linux.candidate_sha = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
}
Assert-Rejected 'wrong-artifact-version' {
    param($b)
    $b.Windows.artifact_version = '0.18.3'
}
Assert-Rejected 'legacy-fallback-positive' {
    param($b)
    $b.Security.legacy_fallback_references = 1
}
Assert-Rejected 'performance-regression' {
    param($b)
    $b.Performance.metrics[0].regression_basis_points = 2001
    $b.Performance.metrics[0].result = 'FAIL'
}
Assert-Rejected 'not-observed' {
    param($b)
    $b.Linux.status = 'NOT_OBSERVED'
}
Assert-Rejected 'conditional' {
    param($b)
    $b.Windows.status = 'Conditional'
}
Assert-Rejected 'false-serialized-gate' {
    param($b)
    $b.Windows.serialized_workspace_final_gate = 'PASS'
}

$validHashAfter = @(
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validSecurityPath).Hash
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validPerformancePath).Hash
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validWindowsPath).Hash
    (Get-FileHash -Algorithm SHA256 -LiteralPath $validLinuxPath).Hash
) -join ':'
if ($validHashAfter -cne $validHashBefore) {
    throw 'valid fixture changed during negative testing'
}

Write-Host 'M3 closure negative suite PASS (19 rejection branches)'
