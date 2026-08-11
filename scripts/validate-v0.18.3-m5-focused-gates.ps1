# Candidate-bound M5 focused gates: M4 core + CLI/TUI focused tests + five packages + scans.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$EvidencePath = 'target/v0.18.3-m5/focused-gates.json'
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

$gateRecords = [System.Collections.Generic.List[object]]::new()
$packageRecords = [System.Collections.Generic.List[object]]::new()
$scanRecords = [System.Collections.Generic.List[object]]::new()
$startedUtc = [DateTime]::UtcNow
$m4Core = $null

$focusedTargets = @(
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_domain_tree_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_help_snapshot'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_completions_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_legacy_manifest_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_typed_request_capture_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_output_protocol_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_output_mode_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_exit_code_matrix'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_jsonl_sequence_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_deprecation_stream_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_ask_pipe_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_ask_each_line_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_empty_turn_request_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_output_redaction_property'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-tui'; Test = 'tui_presentation_parity_smoke'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'm6_security_closure'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'diagnostics_provider_error_safety'; Filter = $null }
    [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'event_loop_fairness_smoke'; Filter = $null }
)

$packageCommands = @(
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-client -q'; Args = @('test', '-p', 'zen-agent-client', '-q') }
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-presentation -q'; Args = @('test', '-p', 'zen-agent-presentation', '-q') }
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui-app -q'; Args = @('test', '-p', 'zen-agent-tui-app', '-q') }
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli -q'; Args = @('test', '-p', 'zen-agent-cli', '-q') }
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui -q'; Args = @('test', '-p', 'zen-agent-tui', '-q') }
)

function Assert-CleanExactHead([string]$ExpectedSha) {
    $head = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
    if ($head -ne $ExpectedSha) {
        throw "candidate SHA mismatch: HEAD=$head expected=$ExpectedSha (not current HEAD)"
    }
    $status = @(& git -C $workspaceRoot status --short)
    if ($status.Count -gt 0) {
        throw 'workspace must be clean before m5 focused gates'
    }
}

function Assert-NonZeroDiscovery([string[]]$Lines, [string]$Command) {
    $text = $Lines -join "`n"
    $matches = [regex]::Matches($text, '(?m)(?:running\s+|^)(\d+)\s+tests?')
    $counts = @($matches | ForEach-Object { [int]$_.Groups[1].Value })
    if ($counts.Count -eq 0 -or ($counts | Measure-Object -Maximum).Maximum -eq 0) {
        throw "zero or unreported test discovery: $Command"
    }
    ($counts | Measure-Object -Maximum).Maximum
}

function Add-Scan([string]$Name, [bool]$Passed, [string]$Detail) {
    $scanRecords.Add([ordered]@{ name = $Name; passed = $Passed; detail = $Detail })
    if (-not $Passed) {
        throw "security/dependency scan failed: $Name ($Detail)"
    }
}

function Get-SourceText([string[]]$Paths) {
    $files = @($Paths | ForEach-Object {
            $resolved = Join-Path $workspaceRoot $_
            if (Test-Path -LiteralPath $resolved -PathType Container) {
                Get-ChildItem -LiteralPath $resolved -Recurse -File -Filter '*.rs'
            }
            elseif (Test-Path -LiteralPath $resolved -PathType Leaf) {
                Get-Item -LiteralPath $resolved
            }
        })
    ($files | ForEach-Object { Get-Content -Raw -LiteralPath $_.FullName }) -join "`n"
}

function Assert-M5Scans {
    $main = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-cli/src/main.rs')
    $dispatch = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-cli/src/dispatch/mod.rs')
    $policyOk = $main.Contains('DefaultUiPolicy::Next') -and $dispatch.Contains('DefaultUiPolicy::Next')
    Add-Scan 'production_default_policy' $policyOk 'expected=Next'

    $cliManifest = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-cli/Cargo.toml')
    $tuiManifest = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-tui/Cargo.toml')
    Add-Scan 'cli_to_tui_dependency' ($cliManifest -match '(?m)^zen-agent-tui\s*=') 'CLI owns one-way TUI dependency'
    Add-Scan 'no_tui_to_cli_dependency' (-not ($tuiManifest -match '(?m)^zen-agent-cli\s*=')) 'TUI does not depend on CLI'

    $boundaryText = Get-SourceText @(
        'bins/zen-agent-cli/src/compatibility/normalize.rs'
        'bins/zen-agent-cli/src/launch'
        'bins/zen-agent-cli/src/dispatch'
    )
    $subprocessPattern = '(?m)(std::process::Command|tokio::process::Command|process::Command|Command::new\s*\()'
    $directOutputPattern = '(?m)\b(e?print(?:ln)?)!\s*\('
    Add-Scan 'no_subprocess_launch' (-not [regex]::IsMatch($boundaryText, $subprocessPattern)) 'no subprocess in normalizer/launch/dispatch'
    Add-Scan 'no_direct_output' (-not [regex]::IsMatch($boundaryText, $directOutputPattern)) 'no direct print in normalizer/launch/dispatch'

    $rootToml = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'Cargo.toml')
    $artifactOk = [regex]::IsMatch($rootToml, '(?m)^version\s*=\s*"0\.18\.3"')
    Add-Scan 'artifact_identity' $artifactOk 'workspace artifact_version=0.18.3'

    # Sentinel scan: ensure known secret-bearing fixture tokens are not emitted by committed evidence docs.
    $sentinelPattern = 'ZEN_AGENT_M5_SECRET_SENTINEL_DO_NOT_EMIT'
    $hit = Select-String -Path (Join-Path $workspaceRoot 'docs/plans/v0.18.3/*.md') -Pattern $sentinelPattern -SimpleMatch -ErrorAction SilentlyContinue
    Add-Scan 'security_sentinel' ($null -eq $hit -or @($hit).Count -eq 0) 'M5 secret sentinel absent from docs'
}

function Invoke-ListedTest($Target) {
    $listArgs = @('test', '-p', $Target.Package, '--test', $Target.Test, '--', '--list')
    $listCommand = "cargo test -p $($Target.Package) --test $($Target.Test) -- --list"
    Write-Host "[M5 focused list] $listCommand"
    $listLines = @(& cargo @listArgs 2>&1 | ForEach-Object { "$_" })
    $listExit = $LASTEXITCODE
    $listLines | ForEach-Object { Write-Host $_ }
    if ($listExit -ne 0) {
        throw "list discovery failed with exit ${listExit}: $listCommand"
    }
    $discovered = Assert-NonZeroDiscovery $listLines $listCommand

    $runArgs = @('test', '-p', $Target.Package, '--test', $Target.Test)
    $runCommand = "cargo test -p $($Target.Package) --test $($Target.Test)"
    if ($Target.Filter) {
        $runArgs += @($Target.Filter, '--', '--exact')
        $runCommand = "$runCommand $($Target.Filter) -- --exact"
    }
    Write-Host "[M5 focused run] $runCommand"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $runLines = @(& cargo @runArgs 2>&1 | ForEach-Object { "$_" })
    $runExit = $LASTEXITCODE
    $timer.Stop()
    $runLines | ForEach-Object { Write-Host $_ }
    $gateRecords.Add([ordered]@{
            command = $runCommand
            discovered_tests = $discovered
            exit_code = $runExit
            duration_ms = $timer.ElapsedMilliseconds
        })
    if ($runExit -ne 0) {
        throw "focused gate failed with exit ${runExit}: $runCommand"
    }
}

function Invoke-PackageGate($Gate) {
    Write-Host "[M5 package] $($Gate.Command)"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $lines = @(& cargo @($Gate.Args) 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
    $timer.Stop()
    $lines | ForEach-Object { Write-Host $_ }
    # Quiet package runs may not print discovery; prove via a separate --list when quiet output lacks counts.
    $discovered = 0
    try {
        $discovered = Assert-NonZeroDiscovery $lines $Gate.Command
    }
    catch {
        $pkg = ($Gate.Args | Select-Object -Skip 2 -First 1)
        $listLines = @(& cargo test -p $pkg -- --list 2>&1 | ForEach-Object { "$_" })
        $discovered = Assert-NonZeroDiscovery $listLines "$($Gate.Command) (list)"
    }
    $packageRecords.Add([ordered]@{
            command = $Gate.Command
            discovered_tests = $discovered
            exit_code = $exitCode
            duration_ms = $timer.ElapsedMilliseconds
        })
    if ($exitCode -ne 0) {
        throw "package gate failed with exit ${exitCode}: $($Gate.Command)"
    }
}

function Write-Evidence([string]$Status, [object]$Failure) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [ordered]@{
        schema_version = 1
        milestone = 'v0.18.3-m5-focused-gates'
        status = $Status
        candidate_sha = $CandidateSha
        artifact_version = '0.18.3'
        policy = 'Next'
        started_utc = $startedUtc.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        cargo_build_jobs = 1
        cargo_incremental = 0
        m4_core = $m4Core
        commands = @($gateRecords)
        packages = @($packageRecords)
        scans = @($scanRecords)
        failure = $Failure
    } | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
}

Push-Location $workspaceRoot
try {
    Assert-CleanExactHead $CandidateSha

    $m4Script = Join-Path $PSScriptRoot 'validate-v0.18.3-m4-core-gates.ps1'
    $m4Evidence = Join-Path (Split-Path -Parent $resolvedEvidence) 'm4-core-from-m5.json'
    Write-Host "[M5] invoking M4 core validator with ExpectedPolicy Next"
    & pwsh -NoProfile -File $m4Script -ExpectedPolicy Next -EvidencePath $m4Evidence
    if ($LASTEXITCODE -ne 0) {
        throw "m4 core validator failed with exit $LASTEXITCODE"
    }
    $m4Core = Get-Content -Raw -LiteralPath $m4Evidence | ConvertFrom-Json
    if ($m4Core.status -ne 'PASS') {
        throw "m4 core status is $($m4Core.status), expected PASS"
    }
    if ($m4Core.candidate_sha -ne $CandidateSha) {
        throw "m4 core candidate SHA mismatch: $($m4Core.candidate_sha) vs $CandidateSha"
    }
    if ($m4Core.production_default_policy -ne 'Next') {
        throw "m4 core policy is $($m4Core.production_default_policy), expected Next"
    }

    Assert-M5Scans

    foreach ($target in $focusedTargets) {
        Invoke-ListedTest $target
    }
    foreach ($pkg in $packageCommands) {
        Invoke-PackageGate $pkg
    }

    Write-Evidence 'PASS' $null
    Write-Host "M5 focused gates PASS: $resolvedEvidence"
}
catch {
    Write-Evidence 'FAIL' $_.Exception.Message
    throw
}
finally {
    Pop-Location
}
