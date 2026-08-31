param(
    [Parameter(Mandatory)][string]$ProfileDir,
    [Parameter(Mandatory)][string]$PromotionKeyManifest,
    [Parameter(Mandatory)][string]$ScenarioManifest,
    [Parameter(Mandatory)][string]$ExpectedSourceSha,
    [Parameter(Mandatory)][string]$SummaryPath,
    [Parameter(Mandatory)][string]$EventsPath
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

function Resolve-RepoPath([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
    return [IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
}

function Stop-Gate([string]$Reason) {
    [Console]::Error.WriteLine("m3.calibration.canary.$Reason")
    exit 1
}

function Require-File([string]$Path, [string]$Reason) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { Stop-Gate $Reason }
}

$profile = Resolve-RepoPath $ProfileDir
$keyPath = Resolve-RepoPath $PromotionKeyManifest
$scenarioPath = Resolve-RepoPath $ScenarioManifest
$summaryFullPath = Resolve-RepoPath $SummaryPath
$eventsFullPath = Resolve-RepoPath $EventsPath
$serviceConfigPath = Join-Path $profile 'service.json'
Require-File $serviceConfigPath 'service_config_missing'
Require-File $keyPath 'promotion_key_manifest_missing'
Require-File $scenarioPath 'scenario_manifest_missing'
Require-File $summaryFullPath 'summary_missing'
Require-File $eventsFullPath 'events_missing'

$keys = Get-Content -Raw -LiteralPath $keyPath | ConvertFrom-Json
$scenario = Get-Content -Raw -LiteralPath $scenarioPath | ConvertFrom-Json
$summary = Get-Content -Raw -LiteralPath $summaryFullPath | ConvertFrom-Json
if ([int]$scenario.schema_revision -ne 1 -or
    [string]$scenario.promotion_key_source -ne 'frozen_promotion_key_manifest' -or
    [int]$scenario.estimator_revision -ne 1 -or
    [int]$scenario.warmup_usage_success_minimum -ne 32 -or
    [int]$scenario.active_mid_pressure_minimum -ne 8 -or
    [int]$scenario.active_high_pressure_safe_minimum -ne 4 -or
    [int]$scenario.total_usage_success_minimum -ne 44 -or
    [int]$scenario.mid_pressure_min_bps -ne 7000 -or
    [int]$scenario.mid_pressure_max_bps -ne 9000 -or
    [int]$scenario.high_pressure_min_exclusive_bps -ne 9000 -or
    [int]$scenario.high_pressure_max_bps -ne 10000 -or
    [string]$scenario.utilization_denominator -ne 'hard_input_limit_units' -or
    [int]$scenario.context_overflow_maximum -ne 0 -or
    [int]$scenario.invalid_accepted_maximum -ne 0) {
    Stop-Gate 'scenario_schema_invalid'
}
if ([int]$summary.schema_revision -ne 1 -or [string]$summary.status -ne 'PASS') {
    Stop-Gate 'summary_not_pass'
}
if ([string]$summary.canary_source_sha -ne $ExpectedSourceSha) { Stop-Gate 'source_sha_mismatch' }
if ([string]$summary.build_profile -ne 'release') { Stop-Gate 'release_build_required' }
if ([string]$summary.configured_mode -ne 'canary' -or [int]$summary.canary_basis_points -ne 10000) {
    Stop-Gate 'mode_not_full_canary'
}

$sourceProfileHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $serviceConfigPath).Hash.ToLowerInvariant()
if ($sourceProfileHash -ne [string]$keys.source_profile_sha256 -or
    $sourceProfileHash -ne [string]$summary.source_profile_sha256) {
    Stop-Gate 'source_profile_sha_mismatch'
}
$keyDigest = (Get-FileHash -Algorithm SHA256 -LiteralPath $keyPath).Hash.ToLowerInvariant()
$scenarioDigest = (Get-FileHash -Algorithm SHA256 -LiteralPath $scenarioPath).Hash.ToLowerInvariant()
if ($keyDigest -ne [string]$summary.promotion_key_manifest_digest) {
    Stop-Gate 'promotion_key_manifest_digest_mismatch'
}
if ($scenarioDigest -ne [string]$summary.scenario_manifest_digest) {
    Stop-Gate 'scenario_manifest_digest_mismatch'
}
if ([string]$summary.corpus_digest -ne 'ad7875704c5496384432d3b0258f27f1d011b2b5da6ac5e13162d6019a8c258f' -or
    [string]$summary.policy_digest -ne '61e979e0d26e63702266783f2012add98a11f1c4a9d5ac266449380243f3d98c' -or
    [string]$summary.result_digest -ne '132b7c93363be53344fac51f02823ca474408e6457c0db6abb4e54651733c0f0') {
    Stop-Gate 'frozen_digest_mismatch'
}

function Key-Id($Node) {
    return "$([string]$Node.provider_id)`n$([string]$Node.model_id)`n$([int]$Node.estimator_revision)"
}
$expectedKeys = @($keys.keys | ForEach-Object { Key-Id $_ } | Sort-Object)
$service = Get-Content -Raw -LiteralPath $serviceConfigPath | ConvertFrom-Json
if ($service.chat_model.PSObject.Properties.Name -contains 'api_key' -and
    -not [string]::IsNullOrWhiteSpace([string]$service.chat_model.api_key)) {
    Stop-Gate 'inline_credential_forbidden'
}
$resolvedKeys = [Collections.Generic.List[string]]::new()
$resolvedKeys.Add("$([string]$service.chat_model.provider)`n$([string]$service.chat_model.model)`n1")
$fallback = $service.chat_model.reliability.fallback
if ($null -ne $fallback -and $fallback.enabled -eq $true) {
    foreach ($route in @($fallback.routes)) {
        if ($route.PSObject.Properties.Name -contains 'api_key' -and
            -not [string]::IsNullOrWhiteSpace([string]$route.api_key)) {
            Stop-Gate 'inline_credential_forbidden'
        }
        $resolvedKeys.Add("$([string]$route.provider)`n$([string]$route.model)`n1")
    }
}
$resolvedKeySet = @($resolvedKeys | Sort-Object)
if (($resolvedKeySet | Select-Object -Unique).Count -ne $resolvedKeySet.Count) {
    Stop-Gate 'resolved_promotion_key_duplicate'
}
if (($expectedKeys -join '|') -ne ($resolvedKeySet -join '|')) {
    Stop-Gate 'resolved_promotion_key_set_mismatch'
}
$summaryKeys = @($summary.promotion_keys | ForEach-Object {
    "$([string]$_.provider)`n$([string]$_.model)`n$([int]$_.estimator_revision)"
} | Sort-Object)
if ($expectedKeys.Count -eq 0) { Stop-Gate 'zero_promotion_keys' }
if (($summaryKeys | Select-Object -Unique).Count -ne $summaryKeys.Count) { Stop-Gate 'duplicate_promotion_key' }
if (($expectedKeys -join "|") -ne ($summaryKeys -join "|")) { Stop-Gate 'promotion_key_set_mismatch' }

$allowed = @(
    'attempt_id_digest','provider','model','estimator_revision','production_path',
    'calibration_state','raw_estimated_input_units','calibrated_estimated_input_units',
    'hard_input_limit_units','calibrated_utilization_bps','final_guard_state',
    'provider_result','usage_present','context_overflow','observation_disposition'
)
$records = [Collections.Generic.List[object]]::new()
foreach ($line in @(Get-Content -LiteralPath $eventsFullPath)) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $record = $line | ConvertFrom-Json
    $names = @($record.PSObject.Properties.Name | Sort-Object)
    if (($names -join '|') -ne (@($allowed | Sort-Object) -join '|')) { Stop-Gate 'event_field_allowlist_violation' }
    if ([int]$record.estimator_revision -ne [int]$scenario.estimator_revision) { Stop-Gate 'event_revision_mismatch' }
    if ([string]$record.attempt_id_digest -notmatch '^sha256:[0-9a-f]{64}$') { Stop-Gate 'attempt_digest_missing' }
    $eventKey = "$([string]$record.provider)`n$([string]$record.model)`n$([int]$record.estimator_revision)"
    if ($expectedKeys -notcontains $eventKey) { Stop-Gate 'event_promotion_key_set_mismatch' }
    if ($record.context_overflow -eq $true) { Stop-Gate 'context_overflow_detected' }
    if ([string]$record.observation_disposition -eq 'invalid_accepted') {
        Stop-Gate 'invalid_acceptance_detected'
    }
    if ([string]$record.production_path -eq 'calibrated') {
        if ($null -eq $record.calibrated_estimated_input_units -or $null -eq $record.hard_input_limit_units) {
            Stop-Gate 'utilization_input_missing'
        }
        $denominator = [uint64]$record.hard_input_limit_units
        if ($denominator -eq 0) { Stop-Gate 'utilization_denominator_zero' }
        $numerator = [uint64]$record.calibrated_estimated_input_units * 10000
        $expectedBps = [uint64][Math]::Ceiling($numerator / [double]$denominator)
        if ([uint64]$record.calibrated_utilization_bps -ne $expectedBps) {
            Stop-Gate 'utilization_arithmetic_mismatch'
        }
        if ($expectedBps -gt 10000) { Stop-Gate 'utilization_tier_invalid' }
    }
    $records.Add($record)
}
if ($records.Count -eq 0) { Stop-Gate 'zero_event_samples' }

foreach ($key in @($summary.promotion_keys)) {
    $matching = @($records | Where-Object {
        $_.provider -eq $key.provider -and $_.model -eq $key.model -and
        [int]$_.estimator_revision -eq [int]$key.estimator_revision
    })
    $usage = @($matching | Where-Object {
        $_.usage_present -eq $true -and [string]$_.provider_result -eq 'success'
    })
    $active = @($usage | Where-Object production_path -eq 'calibrated')
    $mid = @($active | Where-Object {
        [int]$_.calibrated_utilization_bps -ge [int]$scenario.mid_pressure_min_bps -and
        [int]$_.calibrated_utilization_bps -le [int]$scenario.mid_pressure_max_bps
    })
    $high = @($active | Where-Object {
        [int]$_.calibrated_utilization_bps -gt [int]$scenario.high_pressure_min_exclusive_bps -and
        [int]$_.calibrated_utilization_bps -le [int]$scenario.high_pressure_max_bps -and
        [string]$_.final_guard_state -eq 'safe'
    })
    $warm = @($usage | Where-Object production_path -ne 'calibrated')
    if ($warm.Count -lt [int]$scenario.warmup_usage_success_minimum) { Stop-Gate 'warmup_minimum_not_met' }
    if ($mid.Count -lt [int]$scenario.active_mid_pressure_minimum) { Stop-Gate 'mid_pressure_minimum_not_met' }
    if ($high.Count -lt [int]$scenario.active_high_pressure_safe_minimum) { Stop-Gate 'high_pressure_minimum_not_met' }
    if ($usage.Count -lt [int]$scenario.total_usage_success_minimum) { Stop-Gate 'total_usage_minimum_not_met' }
    if ([int]$key.warmup_usage_success_count -ne $warm.Count -or
        [int]$key.active_mid_pressure_count -ne $mid.Count -or
        [int]$key.active_high_pressure_safe_count -ne $high.Count -or
        [int]$key.total_usage_success_count -ne $usage.Count) {
        Stop-Gate 'summary_count_mismatch'
    }
    if ([int]$key.context_overflow_count -ne 0 -or [int]$key.invalid_accepted_count -ne 0) {
        Stop-Gate 'invalid_or_overflow_count_nonzero'
    }
    $safe = @($matching | Where-Object { [string]$_.final_guard_state -eq 'safe' })
    if ($safe.Count -lt 12 -or [int]$key.final_guard_safe_count -ne $safe.Count) {
        Stop-Gate 'final_guard_safe_evidence_missing'
    }
}

$forbiddenText = (Get-Content -Raw -LiteralPath $summaryFullPath) + "`n" + (Get-Content -Raw -LiteralPath $eventsFullPath)
if ($forbiddenText -match '(?i)api[_-]?key|authorization|credential|prompt_text|raw_prompt|provider_response|tool_arguments|arguments_json|secret') {
    Stop-Gate 'forbidden_content_detected'
}
Write-Output 'M3 calibration canary validation status=PASS'
