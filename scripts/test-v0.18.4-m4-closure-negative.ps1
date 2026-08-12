# Negative truth-table coverage for the v0.18.4 M4 closure validator.
# Valid fixture: serialized NOT RUN + release_ready false + Qualification-closed.

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$validator = Join-Path $PSScriptRoot 'validate-v0.18.4-m4-closure.ps1'
$scratch = Join-Path $workspaceRoot 'target/v0.18.4-m4/closure-negative'
$candidate = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'

if (-not (Test-Path -LiteralPath $validator)) {
    throw 'RED: missing validate-v0.18.4-m4-closure.ps1'
}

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

$packages = @(
    'zen-agent-client'
    'zen-agent-presentation'
    'zen-agent-tui-app'
    'zen-agent-cli'
    'zen-agent-tui'
    'zen-agent-service'
    'zen-agent-acp'
)

$validFocused = [ordered]@{
    schema_version = 1
    status = 'PASS'
    candidate_sha = $candidate
    artifact_version = '0.18.4'
    packages = @($packages | ForEach-Object {
            [ordered]@{
                package = $_
                command = "cargo test -p $_ -q -j 1 -- --test-threads=1"
                discovered_tests = 1
                exit_code = 0
                duration_ms = 10
            }
        })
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
$validRollback = [ordered]@{
    schema_version = 1
    status = 'PASS'
    candidate_sha = $candidate
    previous_sha = '703ab302f1950da3bcf839444f7c1d4356bef3a2'
    checks_total = 7
    candidate_binaries = 4
    previous_binaries = 5
    migration_commands = 0
    data_deletions = 0
    artifact_version_candidate = '0.18.4'
    artifact_version_previous = '0.18.3'
}
$validArtifact = [ordered]@{
    schema_version = 1
    status = 'PASS'
    candidate_sha = $candidate
    artifact_version = '0.18.4'
    allowed = @(
        [ordered]@{ name = 'zen-agent-service.exe'; sha256 = ('A' * 64); source_sha = $candidate; artifact_version = '0.18.4' }
        [ordered]@{ name = 'zen.exe'; sha256 = ('B' * 64); source_sha = $candidate; artifact_version = '0.18.4' }
        [ordered]@{ name = 'zen-agent-acp.exe'; sha256 = ('C' * 64); source_sha = $candidate; artifact_version = '0.18.4' }
        [ordered]@{ name = 'zen-agent-channeld.exe'; sha256 = ('D' * 64); source_sha = $candidate; artifact_version = '0.18.4' }
    )
    forbidden_present = @()
}

$paths = @{
    Focused = Write-JsonFile (Join-Path $scratch 'valid-focused.json') $validFocused
    Security = Write-JsonFile (Join-Path $scratch 'valid-security.json') $validSecurity
    Performance = Write-JsonFile (Join-Path $scratch 'valid-performance.json') $validPerformance
    Windows = Write-JsonFile (Join-Path $scratch 'valid-windows.json') $validWindows
    Linux = Write-JsonFile (Join-Path $scratch 'valid-linux.json') $validLinux
    Rollback = Write-JsonFile (Join-Path $scratch 'valid-rollback.json') $validRollback
    Artifact = Write-JsonFile (Join-Path $scratch 'valid-artifact.json') $validArtifact
}

$hashBefore = @(
    foreach ($key in @('Focused', 'Security', 'Performance', 'Windows', 'Linux', 'Rollback', 'Artifact')) {
        (Get-FileHash -Algorithm SHA256 -LiteralPath $paths[$key]).Hash
    }
) -join ':'

function Invoke-Closure(
    [string]$Name,
    [string]$Focused,
    [string]$Security,
    [string]$Performance,
    [string]$Windows,
    [string]$Linux,
    [string]$Rollback,
    [string]$Artifact,
    [string]$Sha = $candidate
) {
    $evidence = Join-Path $scratch "$Name-decision.json"
    & pwsh -NoProfile -File $validator `
        -CandidateSha $Sha `
        -FocusedEvidence $Focused `
        -SecurityEvidence $Security `
        -PerformanceEvidence $Performance `
        -WindowsEvidence $Windows `
        -LinuxEvidence $Linux `
        -RollbackEvidence $Rollback `
        -ArtifactEvidence $Artifact `
        -OutputPath $evidence *> $null
    [pscustomobject]@{ ExitCode = $LASTEXITCODE; Path = $evidence }
}

$result = Invoke-Closure 'valid' $paths.Focused $paths.Security $paths.Performance $paths.Windows $paths.Linux $paths.Rollback $paths.Artifact
if ($result.ExitCode -ne 0) { throw 'valid closure fixture was rejected' }
$decision = Get-Content -Raw -LiteralPath $result.Path | ConvertFrom-Json
if ($decision.status -cne 'PASS') { throw 'valid fixture status must be PASS' }
if ([string]$decision.classification -cne 'Implemented / Qualification-closed') {
    throw 'valid fixture must yield Qualification-closed'
}
if ([bool]$decision.release_ready) { throw 'valid fixture must keep release_ready false' }
if ([string]$decision.serialized_workspace_final_gate -cne 'NOT RUN') {
    throw 'valid fixture must keep serialized NOT RUN'
}
if ([string]$decision.v0_18_terminal_experience -cne 'INCOMPLETE') {
    throw 'valid fixture must keep terminal experience INCOMPLETE'
}
Write-Host 'PASS positive: valid'

function Assert-Rejected([string]$Name, [scriptblock]$Mutate) {
    $bundle = [pscustomobject]@{
        Focused = (Get-Content -Raw -LiteralPath $paths.Focused | ConvertFrom-Json)
        Security = (Get-Content -Raw -LiteralPath $paths.Security | ConvertFrom-Json)
        Performance = (Get-Content -Raw -LiteralPath $paths.Performance | ConvertFrom-Json)
        Windows = (Get-Content -Raw -LiteralPath $paths.Windows | ConvertFrom-Json)
        Linux = (Get-Content -Raw -LiteralPath $paths.Linux | ConvertFrom-Json)
        Rollback = (Get-Content -Raw -LiteralPath $paths.Rollback | ConvertFrom-Json)
        Artifact = (Get-Content -Raw -LiteralPath $paths.Artifact | ConvertFrom-Json)
        Sha = $candidate
        SkipFocused = $false
    }
    & $Mutate $bundle

    $focusedPath = if ($bundle.SkipFocused) {
        Join-Path $scratch "$Name-missing-focused.json"
    } else {
        Write-JsonFile (Join-Path $scratch "$Name-focused.json") $bundle.Focused
    }
    $secPath = Write-JsonFile (Join-Path $scratch "$Name-security.json") $bundle.Security
    $perfPath = Write-JsonFile (Join-Path $scratch "$Name-performance.json") $bundle.Performance
    $winPath = Write-JsonFile (Join-Path $scratch "$Name-windows.json") $bundle.Windows
    $linPath = Write-JsonFile (Join-Path $scratch "$Name-linux.json") $bundle.Linux
    $rbPath = Write-JsonFile (Join-Path $scratch "$Name-rollback.json") $bundle.Rollback
    $artPath = Write-JsonFile (Join-Path $scratch "$Name-artifact.json") $bundle.Artifact

    $outcome = Invoke-Closure $Name $focusedPath $secPath $perfPath $winPath $linPath $rbPath $artPath $bundle.Sha
    if ($outcome.ExitCode -eq 0) { throw "negative case unexpectedly accepted: $Name" }
    $blocked = Get-Content -Raw -LiteralPath $outcome.Path | ConvertFrom-Json
    if ($blocked.status -cne 'BLOCKED') {
        throw "negative case did not serialize BLOCKED: $Name"
    }
    if ([bool]$blocked.release_ready) {
        throw "negative case must keep release_ready false: $Name"
    }
    Write-Host "PASS negative: $Name"
}

Assert-Rejected 'missing-focused' { param($b) $b.SkipFocused = $true }
Assert-Rejected 'focused-zero-discovery' {
    param($b)
    $b.Focused.packages[0].discovered_tests = 0
}
Assert-Rejected 'focused-nonzero-exit' {
    param($b)
    $b.Focused.packages[0].exit_code = 1
}
Assert-Rejected 'security-fail' { param($b) $b.Security.status = 'FAIL' }
Assert-Rejected 'performance-fail' { param($b) $b.Performance.status = 'FAIL' }
Assert-Rejected 'windows-fail' { param($b) $b.Windows.status = 'FAIL' }
Assert-Rejected 'linux-fail' { param($b) $b.Linux.status = 'FAIL' }
Assert-Rejected 'linux-inferred' { param($b) $b.Linux.inferred_from_windows = $true }
Assert-Rejected 'mixed-sha' {
    param($b)
    $b.Linux.candidate_sha = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
}
Assert-Rejected 'forbidden-binary' {
    param($b)
    $b.Artifact.forbidden_present = @('zen-agent-tui.exe')
}
Assert-Rejected 'missing-allowed-binary' {
    param($b)
    $b.Artifact.allowed = @($b.Artifact.allowed | Select-Object -First 3)
}
Assert-Rejected 'rollback-fail' { param($b) $b.Rollback.status = 'FAIL' }
Assert-Rejected 'serialized-pass-claimed' {
    param($b)
    $b.Windows.serialized_workspace_final_gate = 'PASS'
}
Assert-Rejected 'release-ready-true' {
    param($b)
    $b.Focused | Add-Member -NotePropertyName release_ready -NotePropertyValue $true -Force
}
Assert-Rejected 'conditional-label' {
    param($b)
    $b.Security | Add-Member -NotePropertyName note -NotePropertyValue 'Conditional' -Force
}
Assert-Rejected 'wrong-artifact-version' {
    param($b)
    $b.Artifact.artifact_version = '0.18.3'
    $b.Artifact.allowed[0].artifact_version = '0.18.3'
}
Assert-Rejected 'false-release-ready-classification' {
    param($b)
    $b.Rollback | Add-Member -NotePropertyName classification -NotePropertyValue 'Implemented / Release-ready' -Force
}
Assert-Rejected 'false-complete-claim' {
    param($b)
    $b.Rollback | Add-Member -NotePropertyName v0_18_terminal_experience -NotePropertyValue 'COMPLETE' -Force
}

$hashAfter = @(
    foreach ($key in @('Focused', 'Security', 'Performance', 'Windows', 'Linux', 'Rollback', 'Artifact')) {
        (Get-FileHash -Algorithm SHA256 -LiteralPath $paths[$key]).Hash
    }
) -join ':'
if ($hashAfter -cne $hashBefore) {
    throw 'valid fixture files were mutated during negative coverage'
}

Write-Host 'M4 closure negative suite PASS'
