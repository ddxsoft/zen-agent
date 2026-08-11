# Windows PowerShell/ConPTY platform matrix for M5. Writes Windows-only JSON evidence.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$EvidencePath = 'target/v0.18.3-m5/windows-platform.json'
)

$ErrorActionPreference = 'Stop'
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'

$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}

if ($env:OS -ne 'Windows_NT') {
    throw 'non-Windows OS rejected by windows platform runner'
}

function Assert-CleanExactHead([string]$ExpectedSha) {
    $head = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
    if ($head -ne $ExpectedSha) {
        throw "candidate SHA mismatch: HEAD=$head expected=$ExpectedSha"
    }
    $status = @(& git -C $workspaceRoot status --short)
    if ($status.Count -gt 0) {
        throw 'workspace must be clean before windows platform runner'
    }
}

function Assert-NonZeroDiscovery([string[]]$Lines, [string]$Command) {
    $text = $Lines -join "`n"
    $matches = [regex]::Matches($text, '(?m)(?:running\s+|^)(\d+)\s+tests?')
    $counts = @($matches | ForEach-Object { [int]$_.Groups[1].Value })
    if ($counts.Count -eq 0 -or ($counts | Measure-Object -Maximum).Maximum -eq 0) {
        throw "zero discovery: $Command"
    }
    ($counts | Measure-Object -Maximum).Maximum
}

$scenarios = @(
    [pscustomobject]@{
        Id = 'default_root_next'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'default_entry_pty_smoke'
        Filter = 'root_omitted_ui_launches_next_and_restores_terminal'
        Surface = 'connection:'
        Pty = $true
    }
    [pscustomobject]@{
        Id = 'default_chat_next'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'default_entry_pty_smoke'
        Filter = 'chat_omitted_ui_launches_next_and_restores_terminal'
        Surface = 'connection:'
        Pty = $true
    }
    [pscustomobject]@{
        Id = 'explicit_root_legacy'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'cli_launch_pty_smoke'
        Filter = 'zen_explicit_legacy_launches_quits_and_restores'
        Surface = 'Zen Agent Dashboard'
        Pty = $true
    }
    [pscustomobject]@{
        Id = 'explicit_chat_legacy'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'cli_launch_pty_smoke'
        Filter = 'zen_explicit_legacy_launches_quits_and_restores'
        Surface = 'Zen Agent Dashboard'
        Pty = $true
    }
    [pscustomobject]@{
        Id = 'legacy_shim'
        Core = $true
        Package = 'zen-agent-tui'
        Test = 'legacy_escape_pty_smoke'
        Filter = 'zen_tui_shim_launches_legacy_in_process'
        Surface = 'Zen Agent Dashboard'
        Pty = $true
    }
    [pscustomobject]@{
        Id = 'next_interaction_restore'
        Core = $true
        Package = 'zen-agent-tui'
        Test = 'next_ui_m6_pty_smoke'
        Filter = 'next_ui_m6_core_preview_scenario_restores_terminal'
        Surface = 'connection:'
        Pty = $true
    }
    [pscustomobject]@{
        Id = 'plain_repl_mode'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'cli_chat_ask_mode_matrix'
        Filter = 'canonical_chat_accepts_explicit_plain_mode'
        Surface = 'plain'
        Pty = $false
    }
    [pscustomobject]@{
        Id = 'piped_ask_mode'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'cli_ask_pipe_smoke'
        Filter = $null
        Surface = 'ask-pipe'
        Pty = $false
    }
    [pscustomobject]@{
        Id = 'each_line_mode'
        Core = $true
        Package = 'zen-agent-cli'
        Test = 'cli_ask_each_line_smoke'
        Filter = $null
        Surface = 'each-line'
        Pty = $false
    }
)

$scenarioRecords = [System.Collections.Generic.List[object]]::new()
$startedUtc = [DateTime]::UtcNow

function Invoke-Scenario($Scenario) {
    $listArgs = @('test', '-p', $Scenario.Package, '--test', $Scenario.Test, '--', '--list')
    $listCommand = "cargo test -p $($Scenario.Package) --test $($Scenario.Test) -- --list"
    Write-Host "[M5 windows list] $($Scenario.Id): $listCommand"
    $listLines = @(& cargo @listArgs 2>&1 | ForEach-Object { "$_" })
    $listExit = $LASTEXITCODE
    $listLines | ForEach-Object { Write-Host $_ }
    if ($listExit -ne 0) {
        throw "list failed exit ${listExit}: $listCommand"
    }
    $discovered = Assert-NonZeroDiscovery $listLines $listCommand

    $runArgs = @('test', '-p', $Scenario.Package, '--test', $Scenario.Test)
    $runCommand = "cargo test -p $($Scenario.Package) --test $($Scenario.Test)"
    if ($Scenario.Filter) {
        $runArgs += @($Scenario.Filter, '--', '--exact')
        $runCommand = "$runCommand $($Scenario.Filter) -- --exact"
    }
    Write-Host "[M5 windows run] $($Scenario.Id): $runCommand"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $runLines = @(& cargo @runArgs 2>&1 | ForEach-Object { "$_" })
    $runExit = $LASTEXITCODE
    $timer.Stop()
    $runLines | ForEach-Object { Write-Host $_ }

    $passed = ($runExit -eq 0)
    $scenarioRecords.Add([ordered]@{
            id = $Scenario.Id
            core_behavior = [bool]$Scenario.Core
            command = $runCommand
            discovered_tests = $discovered
            exit_code = $runExit
            surface_marker = $Scenario.Surface
            sentinel_absent = $passed
            terminal_restored = $(if ($Scenario.Pty) { $passed } else { $true })
            duration_ms = $timer.ElapsedMilliseconds
        })
    if (-not $passed) {
        throw "windows scenario $($Scenario.Id) failed with exit $runExit"
    }
}

function Write-Evidence([string]$Status, [object]$Failure) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [ordered]@{
        schema_version = 1
        platform = 'windows'
        pty_backend = 'ConPTY via portable-pty'
        os_name = 'Windows_NT'
        os_version = [string][System.Environment]::OSVersion.Version
        architecture = [string][System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
        candidate_sha = $CandidateSha
        status = $Status
        started_utc = $startedUtc.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        scenarios = @($scenarioRecords)
        failure = $Failure
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
}

Push-Location $workspaceRoot
try {
    Assert-CleanExactHead $CandidateSha
    foreach ($scenario in $scenarios) {
        Invoke-Scenario $scenario
    }
    Write-Evidence 'PASS' $null
    Write-Host "M5 windows platform PASS: $resolvedEvidence"
}
catch {
    Write-Evidence 'FAIL' $_.Exception.Message
    throw
}
finally {
    Pop-Location
}
