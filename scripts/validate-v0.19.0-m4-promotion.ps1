param(
    [Parameter(Mandatory)][string]$BaselinePath,
    [Parameter(Mandatory)][string]$CandidatePath,
    [Parameter(Mandatory)][string]$SemanticReviewPath,
    [Parameter(Mandatory)][string]$LiveCanaryPath,
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

function Read-Manifest([string]$Path, [string]$Label) {
    $fullPath = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
    if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) {
        throw "m4.promotion.$Label`_missing"
    }
    return Get-Content -Raw -LiteralPath $fullPath | ConvertFrom-Json
}

function Basis-Points([long]$Numerator, [long]$Denominator) {
    if ($Denominator -le 0) { return $null }
    return [math]::Floor(($Numerator * 10000) / $Denominator)
}

$baseline = Read-Manifest $BaselinePath 'baseline'
$candidate = Read-Manifest $CandidatePath 'candidate'
$semantic = Read-Manifest $SemanticReviewPath 'semantic_review'
$live = Read-Manifest $LiveCanaryPath 'live_canary'
$blocking = [System.Collections.Generic.List[string]]::new()

if ($baseline.schema_version -ne 'v0.19.0-m4-baseline-v1' -or $baseline.status -ne 'PASS') {
    $blocking.Add('baseline_not_pass')
}
if ($candidate.schema_version -ne 'v0.19.0-m4-candidate-v1') {
    $blocking.Add('candidate_schema_invalid')
}
$headSha = (git -C $repoRoot rev-parse HEAD).Trim()
if ([string]$candidate.candidate_sha -ne $headSha) { $blocking.Add('candidate_sha_mismatch') }
if ([DateTimeOffset]$baseline.measured_at -gt [DateTimeOffset]$candidate.measured_at) {
    $blocking.Add('thresholds_not_frozen_before_candidate')
}

$criticalBp = Basis-Points $candidate.retained_critical_candidate_count $candidate.critical_candidate_count
$reasonBp = Basis-Points $candidate.decisions_with_reason_count $candidate.decision_count
if ($null -eq $criticalBp -or $criticalBp -ne $baseline.thresholds.critical_retention_basis_points) {
    $blocking.Add('critical_retention_failed')
}
if ($null -eq $reasonBp -or $reasonBp -ne $baseline.thresholds.decision_reason_coverage_basis_points) {
    $blocking.Add('decision_reason_coverage_failed')
}
if ($candidate.deterministic_replay_diff_count -ne $baseline.thresholds.deterministic_replay_diff_count) {
    $blocking.Add('deterministic_replay_failed')
}
if ($candidate.estimated_hard_limit_crossing_count -ne $baseline.thresholds.estimated_hard_limit_crossing_count) {
    $blocking.Add('hard_limit_crossing_failed')
}
if ($candidate.planning_p95_micros -gt $baseline.thresholds.planning_p95_micros) {
    $blocking.Add('planning_latency_failed')
}
if ($candidate.max_underestimate_units -gt $baseline.thresholds.max_underestimate_units) {
    $blocking.Add('estimator_underestimate_failed')
}

$semanticCases = @($semantic.cases)
if ($semantic.schema_version -ne 'v0.19.0-m4-semantic-review-v1' -or $semanticCases.Count -eq 0) {
    $blocking.Add('semantic_review_empty_or_invalid')
} elseif (@($semanticCases | Where-Object { $_.disposition -notin @('accepted', 'equivalent') }).Count -ne 0) {
    $blocking.Add('semantic_disposition_unresolved')
}

if ($live.schema_version -ne 'v0.19.0-m4-live-canary-v1' -or
    $live.status -ne 'PASS' -or $live.mode -ne 'planned' -or
    $live.provider_result_count -ne 1 -or $live.guard_state -ne 'safe' -or
    $live.provider_call_allowed -ne $true -or $live.provider_context_overflow_count -ne 0) {
    $blocking.Add('planned_live_canary_failed')
}
if ([string]$live.candidate_sha -ne $headSha) { $blocking.Add('live_canary_sha_mismatch') }

$outputFullPath = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $OutputPath))
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outputFullPath) | Out-Null
$manifest = [ordered]@{
    schema_version = 'v0.19.0-m4-promotion-v1'
    status = $(if ($blocking.Count -eq 0) { 'PASS' } else { 'BLOCKED' })
    candidate_sha = $headSha
    measured_at = [DateTimeOffset]::UtcNow.ToString('O')
    critical_retention_basis_points = $criticalBp
    decision_reason_coverage_basis_points = $reasonBp
    deterministic_replay_diff_count = $candidate.deterministic_replay_diff_count
    estimated_hard_limit_crossing_count = $candidate.estimated_hard_limit_crossing_count
    planning_p95_micros = $candidate.planning_p95_micros
    max_underestimate_units = $candidate.max_underestimate_units
    semantic_case_count = $semanticCases.Count
    real_provider_result_count = $live.provider_result_count
    blocking_reasons = @($blocking)
}
$manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $outputFullPath -Encoding utf8
if ($blocking.Count -ne 0) {
    throw ('m4.promotion.blocked:' + ($blocking -join ','))
}
Write-Output "M4 promotion status=PASS candidate_sha=$headSha output=$OutputPath"
