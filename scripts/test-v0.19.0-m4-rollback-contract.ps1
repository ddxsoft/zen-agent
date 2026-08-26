$ErrorActionPreference = 'Stop'

$scriptPath = Join-Path $PSScriptRoot 'rehearse-v0.19.0-m4-context-rollback.ps1'
if (-not (Test-Path -LiteralPath $scriptPath -PathType Leaf)) {
    throw 'm4.rollback.contract.script_missing'
}

$source = Get-Content -Raw -LiteralPath $scriptPath
foreach ($required in @(
    'legacy-safe',
    'shadow-safe',
    'planned-safe',
    'planned-oversize-blocked',
    'rollback-legacy-safe',
    'rollback-legacy-oversize-blocked',
    'finally',
    'rollback_legacy_digest_matches_initial',
    'oversized_provider_calls_zero',
    'runtime_events_before_rollback_readable',
    'v0.19.0-m4-rollback-v1'
)) {
    if (-not $source.Contains($required)) {
        throw "m4.rollback.contract.fragment_missing:$required"
    }
}

Write-Output 'M4 rollback contract status=PASS'
