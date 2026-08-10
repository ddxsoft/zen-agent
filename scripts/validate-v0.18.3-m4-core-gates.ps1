[CmdletBinding()]
param(
    [ValidateSet('Legacy', 'Next')][string]$ExpectedPolicy = 'Legacy',
    [string]$EvidencePath = 'target/v0.18.3-m4-core-gates.json'
)

$ErrorActionPreference = 'Stop'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}

$gateRecords = [System.Collections.Generic.List[object]]::new()
$scanRecords = [System.Collections.Generic.List[object]]::new()
$startedUtc = [DateTime]::UtcNow

$gates = @(
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_chat_ask_mode_matrix -- --list'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_chat_ask_mode_matrix', '--', '--list') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_launch_resolver_smoke'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_launch_resolver_smoke') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_ask_pipe_smoke'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_ask_pipe_smoke') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_ask_each_line_smoke'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_ask_each_line_smoke') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_empty_turn_request_smoke'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_empty_turn_request_smoke') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_presentation_parity_smoke'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_presentation_parity_smoke') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui --test tui_presentation_parity_smoke'; Args = @('test', '-p', 'zen-agent-tui', '--test', 'tui_presentation_parity_smoke') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui-app --test operator_views_snapshot'; Args = @('test', '-p', 'zen-agent-tui-app', '--test', 'operator_views_snapshot') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui-app --test event_loop_fairness_smoke submit_dispatch_is_non_blocking_and_resize_still_draws -- --exact'; Args = @('test', '-p', 'zen-agent-tui-app', '--test', 'event_loop_fairness_smoke', 'submit_dispatch_is_non_blocking_and_resize_still_draws', '--', '--exact') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui-app --test m6_security_closure'; Args = @('test', '-p', 'zen-agent-tui-app', '--test', 'm6_security_closure') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-tui-app --test diagnostics_provider_error_safety'; Args = @('test', '-p', 'zen-agent-tui-app', '--test', 'diagnostics_provider_error_safety') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_output_redaction_property'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_output_redaction_property') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-cli --test cli_launch_pty_smoke zen_explicit_legacy_launches_quits_and_restores -- --exact'; Args = @('test', '-p', 'zen-agent-cli', '--test', 'cli_launch_pty_smoke', 'zen_explicit_legacy_launches_quits_and_restores', '--', '--exact') },
    [pscustomobject]@{ Command = 'cargo test -p zen-agent-service --test v0_18_3_m4_artifact_identity_smoke'; Args = @('test', '-p', 'zen-agent-service', '--test', 'v0_18_3_m4_artifact_identity_smoke') }
)

function Assert-NonZeroDiscovery([string[]]$Lines, [string]$Command) {
    $text = $Lines -join "`n"
    $matches = [regex]::Matches($text, '(?m)(?:running\s+|^)(\d+)\s+tests?')
    $counts = @($matches | ForEach-Object { [int]$_.Groups[1].Value })
    if ($counts.Count -eq 0 -or ($counts | Measure-Object -Maximum).Maximum -eq 0) {
        throw "zero or unreported test discovery: $Command"
    }
    ($counts | Measure-Object -Maximum).Maximum
}

function Invoke-CoreGate($Gate) {
    Write-Host "[M4 core gate] $($Gate.Command)"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $lines = @(& cargo @($Gate.Args) 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
    $timer.Stop()
    $lines | ForEach-Object { Write-Host $_ }
    $discovered = Assert-NonZeroDiscovery $lines $Gate.Command
    $gateRecords.Add([ordered]@{
        command = $Gate.Command
        exit_code = $exitCode
        duration_ms = $timer.ElapsedMilliseconds
        discovered_tests = $discovered
    })
    if ($exitCode -ne 0) {
        throw "core gate failed with exit ${exitCode}: $($Gate.Command)"
    }
}

function Add-DependencyScan([string]$Name, [bool]$Passed, [string]$Detail) {
    $scanRecords.Add([ordered]@{ name = $Name; passed = $Passed; detail = $Detail })
    if (-not $Passed) {
        throw "dependency scan failed: $Name ($Detail)"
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

function Assert-ProductionPolicy {
    $main = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-cli/src/main.rs')
    $dispatch = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-cli/src/dispatch/mod.rs')
    $needle = "DefaultUiPolicy::$ExpectedPolicy"
    $passed = $main.Contains($needle) -and $dispatch.Contains($needle)
    Add-DependencyScan 'production_default_policy' $passed "expected=$ExpectedPolicy"
}

function Assert-DependencyBoundaries {
    $cliManifest = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-cli/Cargo.toml')
    $tuiManifest = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'bins/zen-agent-tui/Cargo.toml')
    Add-DependencyScan 'cli_to_tui_dependency' ($cliManifest -match '(?m)^zen-agent-tui\s*=') 'CLI owns the one-way TUI dependency'
    Add-DependencyScan 'no_tui_to_cli_dependency' (-not ($tuiManifest -match '(?m)^zen-agent-cli\s*=')) 'TUI does not depend on CLI'

    $boundaryText = Get-SourceText @(
        'bins/zen-agent-cli/src/compatibility/normalize.rs',
        'bins/zen-agent-cli/src/launch',
        'bins/zen-agent-cli/src/dispatch'
    )
    $subprocessPattern = '(?m)(std::process::Command|tokio::process::Command|process::Command|Command::new\s*\()'
    $directOutputPattern = '(?m)\b(e?print(?:ln)?)!\s*\('
    Add-DependencyScan 'no_subprocess_launch' (-not [regex]::IsMatch($boundaryText, $subprocessPattern)) 'normalizer/launch/domain dispatch contain no subprocess command'
    Add-DependencyScan 'no_direct_output' (-not [regex]::IsMatch($boundaryText, $directOutputPattern)) 'normalizer/launch/domain dispatch contain no print macro'
}

function Assert-M3RollbackEvidence {
    $stage = Join-Path $workspaceRoot 'target/v0.18.3-m3-rehearsal'
    $candidateManifest = Get-Content -Raw -LiteralPath (Join-Path $stage 'candidate-manifest.json') | ConvertFrom-Json
    $previousManifest = Get-Content -Raw -LiteralPath (Join-Path $stage 'previous-manifest.json') | ConvertFrom-Json
    $transcript = Get-Content -Raw -LiteralPath (Join-Path $stage 'rehearsal-transcript.json') | ConvertFrom-Json
    if (@($candidateManifest.binaries).Count -ne 5 -or @($previousManifest.binaries).Count -ne 4) {
        throw 'preserved M3 matching-set manifest count mismatch'
    }
    foreach ($set in @(
        [pscustomobject]@{ Name = 'candidate'; Manifest = $candidateManifest },
        [pscustomobject]@{ Name = 'previous'; Manifest = $previousManifest }
    )) {
        foreach ($binary in $set.Manifest.binaries) {
            $binaryPath = Join-Path (Join-Path $stage $set.Name) $binary.name
            $actual = (Get-FileHash -LiteralPath $binaryPath -Algorithm SHA256).Hash
            if ($actual -ne $binary.sha256) {
                throw "preserved M3 binary hash mismatch: $($set.Name)/$($binary.name)"
            }
        }
    }
    if (@($transcript.checks).Count -ne 7) {
        throw 'preserved M3 rehearsal checks.Count -ne 7'
    }
    if ($null -ne $transcript.restore_failure) {
        throw 'preserved M3 rehearsal restore_failure is non-null'
    }
    Add-DependencyScan 'm3_rollback_evidence' $true '5 candidate + 4 previous binaries rehashed; 7 runtime checks; restore failure null'
    [ordered]@{
        candidate_sha = $candidateManifest.source_sha
        previous_sha = $previousManifest.source_sha
        candidate_binary_count = @($candidateManifest.binaries).Count
        previous_binary_count = @($previousManifest.binaries).Count
        runtime_check_count = @($transcript.checks).Count
        restore_failure = $transcript.restore_failure
    }
}

function Write-Evidence([string]$Status, [object]$Rollback, [object]$Failure) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent | Out-Null
    }
    $head = @(& git rev-parse HEAD 2>$null) -join ''
    [ordered]@{
        schema_version = 1
        milestone = 'v0.18.3-m4-core-gates'
        status = $Status
        candidate_sha = $head.Trim()
        production_default_policy = $ExpectedPolicy
        started_utc = $startedUtc.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        cargo_build_jobs = 1
        cargo_incremental = 0
        commands = @($gateRecords)
        dependency_scans = @($scanRecords)
        inherited_m3_rollback_evidence = $Rollback
        failure = $Failure
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
}

$rollbackEvidence = $null
Push-Location $workspaceRoot
try {
    Assert-ProductionPolicy
    Assert-DependencyBoundaries
    $rollbackEvidence = Assert-M3RollbackEvidence
    foreach ($gate in $gates) {
        Invoke-CoreGate $gate
    }
    Write-Evidence 'PASS' $rollbackEvidence $null
    Write-Host "M4 core gates PASS: $resolvedEvidence"
}
catch {
    Write-Evidence 'FAIL' $rollbackEvidence $_.Exception.Message
    throw
}
finally {
    Pop-Location
}
