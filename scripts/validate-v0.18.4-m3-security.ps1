# Candidate-bound v0.18.4 M3 security, privacy, dependency and raw-fallback gate.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$EvidencePath = 'target/v0.18.4-m3/security.json'
)

$ErrorActionPreference = 'Stop'
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'

$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}

$targets = @(
    [pscustomobject]@{ Package = 'zen-agent-client'; Test = 'v0_18_4_m3_tool_completion_snapshot' }
    [pscustomobject]@{ Package = 'zen-agent-presentation'; Test = 'v0_18_4_m3_security_closure' }
    [pscustomobject]@{ Package = 'zen-agent-presentation'; Test = 'redaction_smoke' }
    [pscustomobject]@{ Package = 'zen-agent-presentation'; Test = 'operator_projection_smoke' }
    [pscustomobject]@{ Package = 'zen-agent-presentation'; Test = 'unknown_projection_smoke' }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_v0_18_4_m3_presentation_security' }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_output_redaction_property' }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_output_protocol_smoke' }
    [pscustomobject]@{ Package = 'zen-agent-cli'; Test = 'cli_output_boundary_smoke' }
    [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'v0_18_4_m3_surface_security' }
    [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'm6_security_closure' }
    [pscustomobject]@{ Package = 'zen-agent-tui-app'; Test = 'dependency_boundary_smoke' }
)

$records = [System.Collections.Generic.List[object]]::new()
$startedUtc = [DateTime]::UtcNow

function Assert-CleanExactHead {
    $head = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
    if ($head -ne $CandidateSha) {
        throw "candidate SHA mismatch: HEAD=$head expected=$CandidateSha"
    }
    if (@(& git -C $workspaceRoot status --short).Count -ne 0) {
        throw 'workspace must be clean before M3 security qualification'
    }
}

function Get-DiscoveryCount([string[]]$Lines, [string]$Command) {
    $matches = [regex]::Matches(($Lines -join "`n"), '(?m)(?:running\s+|^)(\d+)\s+tests?')
    $counts = @($matches | ForEach-Object { [int]$_.Groups[1].Value })
    if ($counts.Count -eq 0 -or ($counts | Measure-Object -Maximum).Maximum -eq 0) {
        throw "zero or unreported test discovery: $Command"
    }
    ($counts | Measure-Object -Maximum).Maximum
}

function Invoke-SecurityTarget($Target) {
    $listCommand = "cargo test -p $($Target.Package) --test $($Target.Test) -- --list"
    Write-Host "[M3 security list] $listCommand"
    $listLines = @(& cargo test -p $Target.Package --test $Target.Test -- --list 2>&1 | ForEach-Object { "$_" })
    if ($LASTEXITCODE -ne 0) {
        throw "security discovery failed: $listCommand"
    }
    $discovered = Get-DiscoveryCount $listLines $listCommand

    $runCommand = "cargo test -p $($Target.Package) --test $($Target.Test)"
    Write-Host "[M3 security run] $runCommand"
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $runLines = @(& cargo test -p $Target.Package --test $Target.Test 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
    $timer.Stop()
    $runLines | ForEach-Object { Write-Host $_ }
    $records.Add([ordered]@{
            package = $Target.Package
            test = $Target.Test
            discovered_tests = $discovered
            exit_code = $exitCode
            duration_ms = $timer.ElapsedMilliseconds
        })
    if ($exitCode -ne 0) {
        throw "security target failed: $runCommand"
    }
}

function Get-ProductionSource {
    $roots = @(
        'bins/zen-agent-cli/src'
        'bins/zen-agent-tui/src'
        'crates/zen-agent-presentation/src'
        'crates/zen-agent-tui-app/src'
    )
    @($roots | ForEach-Object {
            Get-ChildItem -LiteralPath (Join-Path $workspaceRoot $_) -Recurse -File -Filter '*.rs'
        } | ForEach-Object {
            [pscustomobject]@{ Path = $_.FullName; Text = Get-Content -Raw -LiteralPath $_.FullName }
        })
}

function Write-Evidence([string]$Status, [object]$Failure, [int]$LegacyHits, [int]$RawCloneHits) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m3-security'
        status = $Status
        candidate_sha = $CandidateSha
        artifact_version = '0.18.4'
        started_utc = $startedUtc.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        commands = @($records)
        legacy_fallback_references = $LegacyHits
        raw_payload_clone_references = $RawCloneHits
        secret_sentinel_failures = $(if ($Status -eq 'PASS') { 0 } else { 1 })
        dependency_failures = $(if ($Status -eq 'PASS') { 0 } else { 1 })
        tool_result_max_bytes = 65536
        failure = $Failure
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
}

Push-Location $workspaceRoot
$legacyHits = -1
$rawCloneHits = -1
try {
    Assert-CleanExactHead
    $source = Get-ProductionSource
    $legacyHits = @($source | Where-Object { $_.Text -match 'tool_result_legacy|format_runtime_event_line_legacy' }).Count
    $rawCloneHits = @($source | Where-Object { $_.Text.Contains('event.payload_json.clone()') }).Count
    if ($legacyHits -ne 0 -or $rawCloneHits -ne 0) {
        throw "production fallback scan failed: legacy=$legacyHits raw_clone=$rawCloneHits"
    }
    $rootManifest = Get-Content -Raw -LiteralPath (Join-Path $workspaceRoot 'Cargo.toml')
    if ($rootManifest -notmatch '(?m)^version\s*=\s*"0\.18\.4"') {
        throw 'workspace artifact identity is not 0.18.4'
    }
    foreach ($target in $targets) {
        Invoke-SecurityTarget $target
    }
    Write-Evidence 'PASS' $null $legacyHits $rawCloneHits
    Write-Host "M3 security PASS: $resolvedEvidence"
}
catch {
    Write-Evidence 'FAIL' $_.Exception.Message $legacyHits $rawCloneHits
    throw
}
finally {
    Pop-Location
}
