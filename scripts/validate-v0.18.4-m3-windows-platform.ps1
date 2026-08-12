# Native Windows ConPTY platform matrix for v0.18.4 M3. Writes Windows-only JSON evidence.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$EvidencePath = 'target/v0.18.4-m3/windows-platform.json'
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

function Invoke-CargoList([string]$Package, [string]$Test, [string[]]$ExtraArgs) {
    $listArgs = @('test', '-p', $Package, '--test', $Test) + @($ExtraArgs) + @('--', '--list')
    $listCommand = "cargo test -p $Package --test $Test $($ExtraArgs -join ' ') -- --list".Trim()
    Write-Host "[M3 windows list] $listCommand"
    $listLines = @(& cargo @listArgs 2>&1 | ForEach-Object { "$_" })
    $listExit = $LASTEXITCODE
    $listLines | ForEach-Object { Write-Host $_ }
    if ($listExit -ne 0) {
        throw "list failed exit ${listExit}: $listCommand"
    }
    [pscustomobject]@{
        Discovered = (Assert-NonZeroDiscovery $listLines $listCommand)
        Command = $listCommand
    }
}

function Invoke-CargoRun([string]$Package, [string]$Test, [string]$Filter, [string[]]$ExtraArgs, [bool]$Exact = $true) {
    $runArgs = @('test', '-p', $Package, '--test', $Test) + @($ExtraArgs)
    $runCommand = "cargo test -p $Package --test $Test $($ExtraArgs -join ' ')".Trim()
    if ($Filter) {
        if ($Exact) {
            $runArgs += @($Filter, '--', '--exact')
            $runCommand = "$runCommand $Filter -- --exact"
        }
        else {
            $runArgs += @($Filter)
            $runCommand = "$runCommand $Filter"
        }
    }
    Write-Host "[M3 windows run] $runCommand"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $runLines = @(& cargo @runArgs 2>&1 | ForEach-Object { "$_" })
    $runExit = $LASTEXITCODE
    $timer.Stop()
    $runLines | ForEach-Object { Write-Host $_ }
    [pscustomobject]@{
        ExitCode = $runExit
        DurationMs = $timer.ElapsedMilliseconds
        Command = $runCommand
        Lines = $runLines
    }
}

$scenarioRecords = [System.Collections.Generic.List[object]]::new()
$startedUtc = [DateTime]::UtcNow
$forbiddenSentinels = @(
    'M3_RAW_TOOL_SECRET'
    'M3_UNKNOWN_PAYLOAD'
    'M3_SECRET_SENTINEL_DO_NOT_LOG'
    ('explicit_root' + '_legacy')
    ('explicit_chat' + '_legacy')
    ('legacy' + '_shim')
    ('--ui' + ' legacy')
    ('zen-agent-tui' + '.exe')
)

function Assert-NoSentinel([string[]]$Lines, [string]$ScenarioId) {
    $text = $Lines -join "`n"
    foreach ($token in $forbiddenSentinels) {
        if ($text.Contains($token)) {
            throw "sentinel present in scenario ${ScenarioId}: $token"
        }
    }
}

function Add-ScenarioRecord(
    [string]$Id,
    [bool]$Core,
    [string]$Command,
    [int]$Discovered,
    [int]$ExitCode,
    [string]$Surface,
    [bool]$Pty,
    [long]$DurationMs,
    [bool]$Passed
) {
    $scenarioRecords.Add([ordered]@{
            id = $Id
            core_behavior = $Core
            command = $Command
            discovered_tests = $Discovered
            exit_code = $ExitCode
            surface_marker = $Surface
            sentinel_absent = $Passed
            terminal_restored = $(if ($Pty) { $Passed } else { $true })
            duration_ms = $DurationMs
        })
}

function Invoke-SingleCargoScenario($Scenario) {
    $extra = @()
    if ($Scenario.Features) {
        $extra += @('--features', $Scenario.Features)
    }
    $exact = if ($null -ne $Scenario.Exact) { [bool]$Scenario.Exact } else { $true }
    $list = Invoke-CargoList $Scenario.Package $Scenario.Test $extra
    $run = Invoke-CargoRun $Scenario.Package $Scenario.Test $Scenario.Filter $extra $exact
    Assert-NoSentinel $run.Lines $Scenario.Id
    $passed = ($run.ExitCode -eq 0)
    Add-ScenarioRecord $Scenario.Id $true $run.Command $list.Discovered $run.ExitCode $Scenario.Surface ([bool]$Scenario.Pty) $run.DurationMs $passed
    if (-not $passed) {
        throw "windows scenario $($Scenario.Id) failed with exit $($run.ExitCode)"
    }
}

function Invoke-MultiCargoScenario($Scenario) {
    $discoveredTotal = 0
    $commands = [System.Collections.Generic.List[string]]::new()
    $durationTotal = [int64]0
    $lines = [System.Collections.Generic.List[string]]::new()
    $exitCode = 0
    foreach ($part in $Scenario.Parts) {
        $extra = @()
        if ($part.Features) {
            $extra += @('--features', $part.Features)
        }
        $exact = if ($null -ne $part.Exact) { [bool]$part.Exact } else { $true }
        $list = Invoke-CargoList $part.Package $part.Test $extra
        $discoveredTotal += [int]$list.Discovered
        $run = Invoke-CargoRun $part.Package $part.Test $part.Filter $extra $exact
        $commands.Add($run.Command)
        $durationTotal += [int64]$run.DurationMs
        $lines.AddRange([string[]]$run.Lines)
        if ($run.ExitCode -ne 0) {
            $exitCode = $run.ExitCode
            break
        }
    }
    Assert-NoSentinel @($lines) $Scenario.Id
    $passed = ($exitCode -eq 0)
    Add-ScenarioRecord $Scenario.Id $true ($commands -join ' && ') $discoveredTotal $exitCode $Scenario.Surface ([bool]$Scenario.Pty) $durationTotal $passed
    if (-not $passed) {
        throw "windows scenario $($Scenario.Id) failed with exit $exitCode"
    }
}

function Invoke-ArtifactScenario {
    $artifactScript = Join-Path $workspaceRoot 'scripts/test-v0.18.4-m2-artifact-contract.ps1'
    $command = "pwsh -NoProfile -File scripts/test-v0.18.4-m2-artifact-contract.ps1"
    Write-Host "[M3 windows run] artifact_identity_and_sentinel: $command"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $lines = @(& pwsh -NoProfile -File $artifactScript 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
    $timer.Stop()
    $lines | ForEach-Object { Write-Host $_ }
    Assert-NoSentinel $lines 'artifact_identity_and_sentinel'
    $joined = $lines -join "`n"
    if ($exitCode -eq 0 -and $joined -notmatch 'M2_ARTIFACT_CONTRACT_PASS') {
        $exitCode = 1
    }
    if ($exitCode -eq 0 -and $joined -notmatch 'release_terminal_client=zen') {
        throw 'artifact identity missing release_terminal_client=zen'
    }
    $meta = @(& cargo metadata --no-deps --format-version 1 2>&1 | ForEach-Object { "$_" })
    if ($LASTEXITCODE -ne 0) {
        throw 'cargo metadata failed during artifact identity scenario'
    }
    $versions = @(($meta -join "`n") | Select-String -Pattern '"version"\s*:\s*"([^"]+)"' -AllMatches |
            ForEach-Object { $_.Matches } | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    if ($versions -notcontains '0.18.4') {
        throw 'artifact version 0.18.4 missing from cargo metadata'
    }
    $passed = ($exitCode -eq 0)
    Add-ScenarioRecord 'artifact_identity_and_sentinel' $true $command 1 $exitCode 'artifact-0.18.4' $false $timer.ElapsedMilliseconds $passed
    if (-not $passed) {
        throw "windows scenario artifact_identity_and_sentinel failed with exit $exitCode"
    }
}

$scenarios = @(
    [pscustomobject]@{
        Id = 'canonical_root_tui'; Kind = 'cargo'; Package = 'zen-agent-cli'; Test = 'default_entry_pty_smoke'
        Filter = 'root_omitted_ui_launches_next_and_restores_terminal'; Surface = 'connection:'; Pty = $true
    }
    [pscustomobject]@{
        Id = 'canonical_chat_tui'; Kind = 'cargo'; Package = 'zen-agent-cli'; Test = 'default_entry_pty_smoke'
        Filter = 'chat_omitted_ui_launches_next_and_restores_terminal'; Surface = 'connection:'; Pty = $true
    }
    [pscustomobject]@{
        Id = 'canonical_launch_restore'; Kind = 'cargo'; Package = 'zen-agent-cli'; Test = 'cli_launch_pty_smoke'
        Filter = $null; Surface = 'connection:'; Pty = $true
    }
    [pscustomobject]@{
        Id = 'terminal_restore_normal_error_panic'; Kind = 'cargo'; Package = 'zen-agent-tui'; Test = 'preview_pty_smoke'
        Filter = $null; Features = 'test-helpers'; Surface = 'restore'; Pty = $true
    }
    [pscustomobject]@{
        Id = 'composer_input_paste_submit'; Kind = 'cargo'; Package = 'zen-agent-tui-app'; Test = 'composer_interaction_smoke'
        Filter = $null; Surface = 'composer'; Pty = $false
    }
    [pscustomobject]@{
        Id = 'resize_scroll_layout'; Kind = 'multi'; Surface = 'layout'; Pty = $false
        Parts = @(
            [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'layout_property_smoke'; Filter = $null }
            [pscustomobject]@{
                Package = 'zen-agent-tui-app'; Test = 'reducer_smoke'
                Filter = 'resync_snapshot_preserves_upscrolled_viewport_and_terminal_resize_reflows'
            }
        )
    }
    [pscustomobject]@{
        Id = 'operator_navigation'; Kind = 'cargo'; Package = 'zen-agent-tui-app'; Test = 'operator_navigation_smoke'
        Filter = $null; Surface = 'operator'; Pty = $false
    }
    [pscustomobject]@{
        Id = 'plain_repl_mode'; Kind = 'cargo'; Package = 'zen-agent-cli'; Test = 'cli_chat_ask_mode_matrix'
        Filter = 'canonical_chat_accepts_explicit_plain_mode'; Surface = 'plain'; Pty = $false
    }
    [pscustomobject]@{
        Id = 'piped_ask_mode'; Kind = 'cargo'; Package = 'zen-agent-cli'; Test = 'cli_ask_pipe_smoke'
        Filter = $null; Surface = 'ask-pipe'; Pty = $false
    }
    [pscustomobject]@{
        Id = 'each_line_mode'; Kind = 'cargo'; Package = 'zen-agent-cli'; Test = 'cli_ask_each_line_smoke'
        Filter = $null; Surface = 'each-line'; Pty = $false
    }
    [pscustomobject]@{
        Id = 'ctrl_c_ctrl_q'; Kind = 'multi'; Surface = 'chords'; Pty = $false
        Parts = @(
            [pscustomobject]@{
                Package = 'zen-agent-tui-app'; Test = 'action_registry_smoke'
                Filter = 'required_chords_resolve_to_the_frozen_commands'
            }
            [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'reducer_smoke'; Filter = 'ctrl_c'; Exact = $false }
        )
    }
    [pscustomobject]@{ Id = 'artifact_identity_and_sentinel'; Kind = 'artifact' }
)

function Write-Evidence([string]$Status, [object]$Failure) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m3-windows-platform'
        platform = 'windows'
        pty_backend = 'ConPTY via portable-pty'
        os_name = 'Windows_NT'
        os_version = [string][System.Environment]::OSVersion.Version
        architecture = [string][System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
        candidate_sha = $CandidateSha
        artifact_version = '0.18.4'
        serialized_workspace_final_gate = 'NOT RUN'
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
        switch ($scenario.Kind) {
            'cargo' { Invoke-SingleCargoScenario $scenario }
            'multi' { Invoke-MultiCargoScenario $scenario }
            'artifact' { Invoke-ArtifactScenario }
            default { throw "unknown scenario kind: $($scenario.Kind)" }
        }
    }
    Write-Evidence 'PASS' $null
    Write-Host "M3 windows platform PASS: $resolvedEvidence"
}
catch {
    Write-Evidence 'FAIL' $_.Exception.Message
    throw
}
finally {
    Pop-Location
}
