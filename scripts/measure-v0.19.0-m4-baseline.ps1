param(
    [Parameter(Mandatory)][string]$BaselineSha,
    [Parameter(Mandatory)][string]$RuntimeEventsPath,
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'

function Get-NearestRankPercentile {
    param(
        [Parameter(Mandatory)][long[]]$Values,
        [Parameter(Mandatory)][ValidateRange(1, 100)][int]$Percentile
    )
    if ($Values.Count -eq 0) {
        throw 'm4.baseline.percentile_empty'
    }
    $ordered = @($Values | Sort-Object)
    $rank = [Math]::Ceiling(($Percentile / 100.0) * $ordered.Count)
    return [long]$ordered[[Math]::Max(0, $rank - 1)]
}

function Read-EventPayload {
    param([Parameter(Mandatory)]$Event)
    if ($Event.PSObject.Properties.Name -contains 'payload_json') {
        return ($Event.payload_json | ConvertFrom-Json)
    }
    if ($Event.PSObject.Properties.Name -contains 'payload') {
        return $Event.payload
    }
    throw 'm4.baseline.event_payload_missing'
}

$repoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $repoRoot
try {
    $expectedBaselineSha = (git rev-parse origin/master).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw 'm4.baseline.origin_master_unavailable'
    }
    if ($BaselineSha -ne $expectedBaselineSha) {
        throw "m4.baseline.sha_mismatch:expected=$expectedBaselineSha actual=$BaselineSha"
    }
    if (-not (Test-Path -LiteralPath $RuntimeEventsPath -PathType Leaf)) {
        throw "m4.baseline.runtime_events_missing:$RuntimeEventsPath"
    }

    $testOutput = @(
        & cargo test -p zen-agent-app --test context_planning_promotion_smoke m4_promotion_baseline_emits_only_bounded_deterministic_metrics -- --exact --nocapture 2>&1
    )
    if ($LASTEXITCODE -ne 0) {
        throw "m4.baseline.promotion_snapshot_failed:$($testOutput -join [Environment]::NewLine)"
    }
    $snapshotLine = @(
        $testOutput |
            ForEach-Object { $_.ToString() } |
            Where-Object { $_.StartsWith('M4_PROMOTION_SNAPSHOT=') }
    )
    if ($snapshotLine.Count -ne 1) {
        throw "m4.baseline.snapshot_line_count:$($snapshotLine.Count)"
    }
    $snapshot = $snapshotLine[0].Substring('M4_PROMOTION_SNAPSHOT='.Length) | ConvertFrom-Json

    $providerLabels = [System.Collections.Generic.SortedSet[string]]::new()
    $modelLabels = [System.Collections.Generic.SortedSet[string]]::new()
    $underestimates = [System.Collections.Generic.List[long]]::new()
    $providerResultCount = 0
    $providerContextOverflowCount = 0
    $providerUsageCount = 0
    $providerErrorCount = 0

    foreach ($line in Get-Content -LiteralPath $RuntimeEventsPath) {
        if ([string]::IsNullOrWhiteSpace($line)) {
            continue
        }
        $event = $line | ConvertFrom-Json
        $payload = Read-EventPayload -Event $event
        switch ($event.event_kind) {
            'ProviderUsageRecorded' {
                $providerUsageCount++
                $providerResultCount++
                if ($payload.provider) { [void]$providerLabels.Add([string]$payload.provider) }
                if ($payload.model) { [void]$modelLabels.Add([string]$payload.model) }
                if ($null -ne $payload.input_tokens -and $null -ne $payload.estimated_input_units) {
                    $delta = [long]$payload.input_tokens - [long]$payload.estimated_input_units
                    $underestimates.Add([Math]::Max(0, $delta))
                }
            }
            'ProviderErrorClassified' {
                $providerErrorCount++
                $providerResultCount++
                if ($payload.provider) { [void]$providerLabels.Add([string]$payload.provider) }
                if ($payload.model) { [void]$modelLabels.Add([string]$payload.model) }
                if ($payload.category -in @('prompt_too_long', 'context_length_exceeded', 'context_overflow')) {
                    $providerContextOverflowCount++
                }
            }
            'ContextFinalGuardEvaluated' {
                if ($payload.provider) { [void]$providerLabels.Add([string]$payload.provider) }
                if ($payload.model) { [void]$modelLabels.Add([string]$payload.model) }
            }
        }
    }

    $latencies = @($snapshot.planning_latency_micros | ForEach-Object { [long]$_ })
    $planningP50Micros = Get-NearestRankPercentile -Values $latencies -Percentile 50
    $planningP95Micros = Get-NearestRankPercentile -Values $latencies -Percentile 95
    $planningP95ThresholdMicros = [long][Math]::Ceiling($planningP95Micros * 1.10)
    $maxUnderestimateUnits = if ($underestimates.Count -gt 0) {
        [long](($underestimates | Measure-Object -Maximum).Maximum)
    } else {
        0
    }
    $documentedSafetyMarginUnits = 800

    $status = 'PASS'
    $blockingReasons = [System.Collections.Generic.List[string]]::new()
    if ($snapshot.case_count -le 0) { $blockingReasons.Add('zero_corpus_cases') }
    if ($snapshot.critical_candidate_count -ne $snapshot.retained_critical_candidate_count) {
        $blockingReasons.Add('critical_retention_below_100_percent')
    }
    if ($snapshot.decision_count -le 0 -or $snapshot.decision_count -ne $snapshot.decisions_with_reason_count) {
        $blockingReasons.Add('decision_reason_coverage_below_100_percent')
    }
    if ($snapshot.deterministic_replay_diff_count -ne 0) { $blockingReasons.Add('nondeterministic_replay') }
    if ($snapshot.estimated_hard_limit_crossing_count -ne 0) { $blockingReasons.Add('estimated_hard_limit_crossing') }
    if ($providerResultCount -le 0) { $blockingReasons.Add('provider_result_missing') }
    if ($underestimates.Count -le 0) { $blockingReasons.Add('paired_estimator_sample_missing') }
    if ($blockingReasons.Count -gt 0) {
        $status = 'BLOCKED'
    }

    $result = [ordered]@{
        schema_version = 'v0.19.0-m4-baseline-v1'
        status = $status
        blocking_reasons = @($blockingReasons)
        retrospective = $true
        m0_characterization = 'NOT AVAILABLE'
        baseline_sha = $BaselineSha
        candidate_sha = (git rev-parse HEAD).Trim()
        measured_at = [DateTimeOffset]::UtcNow.ToString('O')
        corpus_case_count = [int]$snapshot.case_count
        critical_candidate_count = [int]$snapshot.critical_candidate_count
        retained_critical_candidate_count = [int]$snapshot.retained_critical_candidate_count
        decision_count = [int]$snapshot.decision_count
        decisions_with_reason_count = [int]$snapshot.decisions_with_reason_count
        deterministic_replay_diff_count = [int]$snapshot.deterministic_replay_diff_count
        estimated_hard_limit_crossing_count = [int]$snapshot.estimated_hard_limit_crossing_count
        planning_sample_count = $latencies.Count
        planning_p50_micros = $planningP50Micros
        planning_p95_micros = $planningP95Micros
        planning_p95_threshold_micros = $planningP95ThresholdMicros
        provider_result_count = $providerResultCount
        provider_usage_count = $providerUsageCount
        provider_error_count = $providerErrorCount
        provider_context_overflow_count = $providerContextOverflowCount
        paired_estimator_sample_count = $underestimates.Count
        max_underestimate_units = $maxUnderestimateUnits
        documented_safety_margin_units = $documentedSafetyMarginUnits
        max_underestimate_threshold_units = $maxUnderestimateUnits + $documentedSafetyMarginUnits
        provider_labels = @($providerLabels)
        model_labels = @($modelLabels)
        legacy_request_sha256 = @($snapshot.legacy_request_sha256)
        thresholds = [ordered]@{
            critical_retention_basis_points = 10000
            decision_reason_coverage_basis_points = 10000
            deterministic_replay_diff_count = 0
            estimated_hard_limit_crossing_count = 0
            planning_p95_micros = $planningP95ThresholdMicros
            max_underestimate_units = $maxUnderestimateUnits + $documentedSafetyMarginUnits
        }
    }

    $outputDirectory = Split-Path -Parent $OutputPath
    if ($outputDirectory) {
        New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
    }
    $result | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $OutputPath -Encoding utf8
    Write-Output "M4 baseline status=$status output=$OutputPath"
    if ($status -ne 'PASS') {
        exit 2
    }
} finally {
    Pop-Location
}
