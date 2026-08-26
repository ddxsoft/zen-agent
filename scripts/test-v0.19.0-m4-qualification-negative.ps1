$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$validatorPath = Join-Path $PSScriptRoot 'validate-v0.19.0-m4-qualification.ps1'
if (-not (Test-Path -LiteralPath $validatorPath -PathType Leaf)) {
    throw 'm4.qualification.negative.validator_missing'
}

$targetRoot = [System.IO.Path]::GetFullPath((Join-Path $repoRoot 'target/v0.19.0-m4'))
New-Item -ItemType Directory -Force -Path $targetRoot | Out-Null
$runRoot = [System.IO.Path]::GetFullPath((Join-Path $targetRoot ('.qualification-negative-' + [guid]::NewGuid().ToString('N'))))
$expectedPrefix = $targetRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $runRoot.StartsWith($expectedPrefix, [System.StringComparison]::OrdinalIgnoreCase) -or
    -not (Split-Path -Leaf $runRoot).StartsWith('.qualification-negative-', [System.StringComparison]::Ordinal)) {
    throw 'm4.qualification.negative.unsafe_run_root'
}

function Write-JsonFile([string]$Path, $Value) {
    $Value | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $Path -Encoding utf8
}

function New-Fixture([string]$CaseId) {
    $caseRoot = Join-Path $runRoot $CaseId
    New-Item -ItemType Directory -Force -Path $caseRoot | Out-Null
    $head = (git -C $repoRoot rev-parse HEAD).Trim()
    $baseline = [ordered]@{
        schema_version = 'v0.19.0-m4-baseline-v1'; status = 'PASS'
        baseline_sha = $head; candidate_sha = $head
    }
    $promotion = [ordered]@{
        schema_version = 'v0.19.0-m4-promotion-v1'; status = 'PASS'; candidate_sha = $head
        shadow_status = 'PASS'; real_provider_result_count = 1; blocking_reasons = @()
    }
    $live = [ordered]@{
        schema_version = 'v0.19.0-m4-live-canary-v1'; status = 'PASS'; candidate_sha = $head
        mode = 'planned'; provider = 'test-provider'; model = 'test-model'
        provider_result_count = 1; actual_input_tokens = 1; guard_state = 'safe'
        provider_call_allowed = $true; provider_context_overflow_count = 0
    }
    $rollback = [ordered]@{
        schema_version = 'v0.19.0-m4-rollback-v1'; status = 'PASS'; candidate_sha = $head
        rollback_legacy_digest_matches_initial = $true
        oversized_provider_calls_zero = $true
        runtime_events_before_rollback_readable = $true
        original_override_restored = $true
    }
    $evidence = [ordered]@{
        schema_version = 'v0.19.0-m4-qualification-test-evidence-v1'
        workspace_version = '0.18.4'
        completion_claims = @()
        rows = @(
            [ordered]@{ id = 'focus.synthetic'; status = 'PASS'; exit_code = 0; discovered_test_count = 1 },
            [ordered]@{ id = 'workspace.serialized'; status = 'PASS'; exit_code = 0; discovered_test_count = 1 },
            [ordered]@{ id = 'static.scope_redaction'; status = 'PASS'; exit_code = 0; discovered_test_count = $null }
        )
    }
    return [ordered]@{
        root = $caseRoot; head = $head; baseline = $baseline; promotion = $promotion
        live = $live; rollback = $rollback; evidence = $evidence
    }
}

function Invoke-Rejection([string]$CaseId, [string]$ExpectedReason, [scriptblock]$Mutate) {
    $fixture = New-Fixture -CaseId $CaseId
    & $Mutate $fixture
    $baselinePath = Join-Path $fixture.root 'baseline.json'
    $promotionPath = Join-Path $fixture.root 'promotion.json'
    $livePath = Join-Path $fixture.root 'live.json'
    $rollbackPath = Join-Path $fixture.root 'rollback.json'
    $evidencePath = Join-Path $fixture.root 'test-evidence.json'
    $outputPath = Join-Path $fixture.root 'qualification.json'
    Write-JsonFile $baselinePath $fixture.baseline
    Write-JsonFile $promotionPath $fixture.promotion
    Write-JsonFile $livePath $fixture.live
    Write-JsonFile $rollbackPath $fixture.rollback
    Write-JsonFile $evidencePath $fixture.evidence

    $previousEvidence = $env:ZEN_AGENT_M4_QUALIFICATION_TEST_EVIDENCE
    try {
        $env:ZEN_AGENT_M4_QUALIFICATION_TEST_EVIDENCE = $evidencePath
        $null = & pwsh -NoProfile -File $validatorPath `
            -CandidateSha $fixture.head `
            -BaselinePath $baselinePath `
            -PromotionPath $promotionPath `
            -LiveCanaryPath $livePath `
            -RollbackPath $rollbackPath `
            -OutputPath $outputPath 2>&1
        if ($LASTEXITCODE -eq 0) {
            throw "m4.qualification.negative.unexpected_pass:$CaseId"
        }
    } finally {
        $env:ZEN_AGENT_M4_QUALIFICATION_TEST_EVIDENCE = $previousEvidence
    }
    if (-not (Test-Path -LiteralPath $outputPath -PathType Leaf)) {
        throw "m4.qualification.negative.output_missing:$CaseId"
    }
    $result = Get-Content -Raw -LiteralPath $outputPath | ConvertFrom-Json
    if ($result.status -ne 'BLOCKED' -or $ExpectedReason -notin @($result.blocking_reasons)) {
        throw "m4.qualification.negative.reason_missing:$CaseId expected=$ExpectedReason"
    }
}

try {
    New-Item -ItemType Directory -Force -Path $runRoot | Out-Null
    Invoke-Rejection 'stale-sha' 'promotion_candidate_sha_mismatch' { param($f) $f.promotion.candidate_sha = '0' * 40 }
    foreach ($label in @('baseline', 'promotion', 'live', 'rollback')) {
        Invoke-Rejection "$label-status" "$($label)_not_pass" {
            param($f) $f[$label].status = 'BLOCKED'
        }.GetNewClosure()
    }
    Invoke-Rejection 'shadow-status' 'shadow_not_pass' { param($f) $f.promotion.shadow_status = 'BLOCKED' }
    Invoke-Rejection 'zero-provider' 'real_provider_result_missing' { param($f) $f.live.provider_result_count = 0 }
    Invoke-Rejection 'missing-disposition' 'actual_provider_disposition_missing' { param($f) $f.live.actual_input_tokens = $null }
    Invoke-Rejection 'workspace-row-missing' 'serialized_workspace_gate_missing' {
        param($f) $f.evidence.rows = @($f.evidence.rows | Where-Object { $_.id -ne 'workspace.serialized' })
    }
    Invoke-Rejection 'workspace-row-blocked' 'serialized_workspace_gate_not_pass' {
        param($f) ($f.evidence.rows | Where-Object id -eq 'workspace.serialized').status = 'BLOCKED'
    }
    Invoke-Rejection 'zero-discovery' 'zero_discovery_test_row' {
        param($f) ($f.evidence.rows | Where-Object id -eq 'focus.synthetic').discovered_test_count = 0
    }
    foreach ($field in @('raw_prompt', 'credential', 'authorization', 'provider_response')) {
        Invoke-Rejection "forbidden-$field" "forbidden_field:$field" {
            param($f) $f.live[$field] = 'must-not-qualify'
        }.GetNewClosure()
    }
    foreach ($claim in @('frontier', 'ReplayFrame', 'LLM-fold')) {
        Invoke-Rejection "claim-$claim" 'forbidden_scope_claim' {
            param($f) $f.evidence.completion_claims = @($claim)
        }.GetNewClosure()
    }
    Invoke-Rejection 'workspace-version' 'workspace_version_changed' {
        param($f) $f.evidence.workspace_version = '0.19.0'
    }
    Write-Output 'M4 qualification negative harness status=PASS'
} finally {
    if (Test-Path -LiteralPath $runRoot) {
        if (-not $runRoot.StartsWith($expectedPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw 'm4.qualification.negative.cleanup_outside_target'
        }
        Remove-Item -LiteralPath $runRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
