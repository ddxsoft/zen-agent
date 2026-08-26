param(
    [string]$OutputPath = 'target/v0.19.0-m4/rollback.json'
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$outputFullPath = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $OutputPath))
$outputDirectory = Split-Path -Parent $outputFullPath
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null

$runRoot = [System.IO.Path]::GetFullPath((Join-Path $outputDirectory ('.rollback-' + [guid]::NewGuid().ToString('N'))))
$expectedPrefix = $outputDirectory.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $runRoot.StartsWith($expectedPrefix, [System.StringComparison]::OrdinalIgnoreCase) -or
    -not (Split-Path -Leaf $runRoot).StartsWith('.rollback-', [System.StringComparison]::Ordinal)) {
    throw 'm4.rollback.unsafe_run_root'
}
$profilePath = Join-Path $runRoot 'profile'
$rawManifestPath = Join-Path $runRoot 'rollback.raw.json'
$previousOutput = $env:ZEN_AGENT_M4_ROLLBACK_OUTPUT
$previousProfile = $env:ZEN_AGENT_M4_ROLLBACK_PROFILE
$manifest = $null

try {
    New-Item -ItemType Directory -Force -Path $profilePath | Out-Null
    $env:ZEN_AGENT_M4_ROLLBACK_OUTPUT = $rawManifestPath
    $env:ZEN_AGENT_M4_ROLLBACK_PROFILE = $profilePath
    $env:CARGO_BUILD_JOBS = '1'

    $testOutput = @(& cargo test -p zen-agent-app --test submit_prompt_smoke `
        rollback_rehearsal_runs_all_modes_and_emits_bounded_manifest -- --exact --nocapture 2>&1)
    if ($LASTEXITCODE -ne 0) {
        throw "m4.rollback.rehearsal_test_failed:$($testOutput -join [Environment]::NewLine)"
    }
    if (-not (Test-Path -LiteralPath $rawManifestPath -PathType Leaf)) {
        throw 'm4.rollback.raw_manifest_missing'
    }
    $manifest = Get-Content -Raw -LiteralPath $rawManifestPath | ConvertFrom-Json
    if ($manifest.status -ne 'PASS' -or $manifest.schema_version -ne 'v0.19.0-m4-rollback-v1') {
        throw 'm4.rollback.raw_manifest_invalid'
    }

    $expectedPhases = @(
        'legacy-safe',
        'shadow-safe',
        'planned-safe',
        'planned-oversize-blocked',
        'rollback-legacy-safe',
        'rollback-legacy-oversize-blocked'
    )
    if ($manifest.phases.Count -ne $expectedPhases.Count) {
        throw 'm4.rollback.phase_count_invalid'
    }
    for ($index = 0; $index -lt $expectedPhases.Count; $index++) {
        if ([string]$manifest.phases[$index].phase -ne $expectedPhases[$index]) {
            throw "m4.rollback.phase_order_invalid:$index"
        }
    }

    $legacyDigest = [string]$manifest.phases[0].request_sha256
    $shadowDigest = [string]$manifest.phases[1].request_sha256
    $plannedDigest = [string]$manifest.phases[2].request_sha256
    $rollbackDigest = [string]$manifest.phases[4].request_sha256
    if ([string]::IsNullOrWhiteSpace($legacyDigest) -or
        $legacyDigest -ne $shadowDigest -or
        $legacyDigest -ne $rollbackDigest -or
        $plannedDigest -eq $legacyDigest) {
        throw 'm4.rollback.request_digest_contract_failed'
    }
    foreach ($index in @(3, 5)) {
        $phase = $manifest.phases[$index]
        if ([int]$phase.provider_call_count -ne 0 -or $phase.provider_call_allowed -ne $false) {
            throw "m4.rollback.oversized_provider_call_detected:$($phase.phase)"
        }
    }
    if ($manifest.rollback_legacy_digest_matches_initial -ne $true -or
        $manifest.oversized_provider_calls_zero -ne $true -or
        $manifest.runtime_events_before_rollback_readable -ne $true) {
        throw 'm4.rollback.acceptance_flag_failed'
    }
} finally {
    $env:ZEN_AGENT_M4_ROLLBACK_OUTPUT = $previousOutput
    $env:ZEN_AGENT_M4_ROLLBACK_PROFILE = $previousProfile
    if (Test-Path -LiteralPath $runRoot) {
        if (-not $runRoot.StartsWith($expectedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw 'm4.rollback.cleanup_outside_output_directory'
        }
        Remove-Item -LiteralPath $runRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}

if ($null -eq $manifest) {
    throw 'm4.rollback.manifest_unavailable'
}
$manifest | Add-Member -NotePropertyName candidate_sha -NotePropertyValue ((git -C $repoRoot rev-parse HEAD).Trim())
$manifest | Add-Member -NotePropertyName measured_at -NotePropertyValue ([DateTimeOffset]::UtcNow.ToString('O'))
$manifest | Add-Member -NotePropertyName temporary_profile -NotePropertyValue $true
$manifest | Add-Member -NotePropertyName original_override_restored -NotePropertyValue $true
$manifest | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $outputFullPath -Encoding utf8

Write-Output "M4 rollback status=PASS output=$OutputPath"
