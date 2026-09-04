param(
  [ValidateSet('Exact','CommittedEvidence')][string]$SourceMode = 'Exact',
  [Parameter(Mandatory)][string]$ExpectedSourceSha,
  [Parameter(Mandatory)][string]$SummaryPath,
  [Parameter(Mandatory)][string]$EventsPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

function Block { Write-Output 'BLOCKED'; exit 1 }
function Full-Path([string]$Path) {
  if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
  return [IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
}
function Exact-Fields($Object, [string[]]$Allowed) {
  $actual = @($Object.PSObject.Properties.Name | Sort-Object)
  $expected = @($Allowed | Sort-Object)
  return (($actual -join '|') -ceq ($expected -join '|'))
}
function U64($Value) {
  if ($null -eq $Value) { throw 'missing integer' }
  $text = [string]$Value
  if ($text -notmatch '^(0|[1-9][0-9]*)$') { throw 'invalid integer' }
  $big = [Numerics.BigInteger]::Parse($text, [Globalization.CultureInfo]::InvariantCulture)
  if ($big -gt [Numerics.BigInteger][uint64]::MaxValue) { throw 'integer overflow' }
  return [uint64]$big
}
function Rate([uint64]$Numerator, [uint64]$Denominator) {
  if ($Denominator -eq 0) { throw 'zero denominator' }
  $scaled = ([Numerics.BigInteger]$Numerator) * 10000
  $rate = $scaled / ([Numerics.BigInteger]$Denominator)
  if ($rate -gt [Numerics.BigInteger][uint32]::MaxValue) { throw 'rate overflow' }
  return [uint32]$rate
}
function Digest-Inputs {
  $paths = @(
    'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json',
    'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_cases.json',
    'scripts/fixtures/v0192-m5-semantic-safety-corpus.json',
    'scripts/run-v0.19.2-m5-semantic-fold-canary.ps1',
    'scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1',
    'scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1',
    'scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1'
  )
  $canonical = ($paths | ForEach-Object {
    $full = Full-Path $_
    if (-not (Test-Path -LiteralPath $full -PathType Leaf)) { throw 'input missing' }
    "$_=$((Get-FileHash -Algorithm SHA256 -LiteralPath $full).Hash.ToLowerInvariant())"
  }) -join "`n"
  $bytes = [Text.Encoding]::UTF8.GetBytes($canonical)
  return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
}

try {
  $summaryFull = Full-Path $SummaryPath
  $eventsFull = Full-Path $EventsPath
  if (-not (Test-Path -LiteralPath $summaryFull -PathType Leaf) -or
      -not (Test-Path -LiteralPath $eventsFull -PathType Leaf)) { throw 'artifact missing' }
  $head = (& git -C $repoRoot rev-parse HEAD 2>$null).Trim()
  if ($LASTEXITCODE -ne 0) { throw 'git unavailable' }
  if ($SourceMode -eq 'Exact') {
    if ($head -cne $ExpectedSourceSha) { throw 'source mismatch' }
  } else {
    $expectedSummary = Full-Path 'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json'
    $expectedEvents = Full-Path 'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl'
    if ($summaryFull -cne $expectedSummary -or $eventsFull -cne $expectedEvents) {
      throw 'committed evidence path mismatch'
    }
    & git -C $repoRoot merge-base --is-ancestor $ExpectedSourceSha HEAD 2>$null
    if ($LASTEXITCODE -ne 0) { throw 'source not ancestor' }
    $allowedEvidence = @(
      'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json',
      'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl'
    )
    $changed = @(& git -C $repoRoot diff --name-only $ExpectedSourceSha HEAD)
    $working = @(& git -C $repoRoot status --porcelain | ForEach-Object { $_.Substring(3).Replace('\','/') })
    if (@($changed + $working | Where-Object { $_ -and $allowedEvidence -notcontains $_ }).Count -ne 0) {
      throw 'unexpected changed path'
    }
  }

  $summaryRaw = [IO.File]::ReadAllText($summaryFull)
  $eventsRaw = [IO.File]::ReadAllText($eventsFull)
  if ($summaryRaw.Contains("`r") -or $eventsRaw.Contains("`r")) { throw 'noncanonical line ending' }
  $summary = $summaryRaw | ConvertFrom-Json
  $summaryFields = @(
    'schema_revision','status','canary_source_sha','candidate_tree_digest','build_profile',
    'policy_digest','route_id','provider_id','model_id','data_processing_policy_id',
    'data_processing_policy_revision','workspace_id_digest','release_default_enabled',
    'required_terminal_attempts','required_valid_terminal_attempts','terminal_attempt_count',
    'maximum_dispatched_attempts','dispatched_attempt_count','valid_terminal_attempt_count',
    'recoverable_failure_count','remaining_replacement_budget','recoverable_failure_reason_counts',
    'succeeded_attempt_count','fallback_attempt_count','invalid_output_accepted_count',
    'outbound_raw_or_secret_count','frontier_or_range_change_count','protected_retention_bps',
    'critical_fact_retention_bps','fault_matrix_fallback_success_bps','fault_matrix_source_sha',
    'fault_matrix_gate_digest','fault_matrix_gate_state','cost_state','cost_currency',
    'cost_rate_revision','maximum_attempt_cost_micros','total_cost_micros',
    'maximum_billing_exposure_micros','valid_evidence_cost_micros',
    'latency_p50_ms','latency_p95_ms','truth_prefix_digest_before',
    'truth_prefix_digest_after','events_sha256'
  )
  if (-not (Exact-Fields $summary $summaryFields)) { throw 'summary fields' }
  if ((U64 $summary.schema_revision) -ne 1 -or [string]$summary.status -cne 'PASS' -or
      [string]$summary.canary_source_sha -cne $ExpectedSourceSha -or
      [string]$summary.build_profile -cne 'release' -or
      $summary.release_default_enabled -ne $false -or
      (U64 $summary.data_processing_policy_revision) -ne 1) { throw 'summary identity' }
  foreach ($identifier in @('route_id','provider_id','model_id','data_processing_policy_id','cost_rate_revision')) {
    $value = [string]$summary.$identifier
    if ([string]::IsNullOrWhiteSpace($value) -or $value.Length -gt 128) { throw 'identifier' }
  }
  if ([string]$summary.cost_rate_revision -notmatch '^sha256:[0-9a-f]{64}$') { throw 'unbound cost rate' }
  $rollbackPath = Full-Path 'scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1'
  $rollbackDigest = 'sha256:' + (Get-FileHash -Algorithm SHA256 -LiteralPath $rollbackPath).Hash.ToLowerInvariant()
  if ([string]$summary.fault_matrix_source_sha -cne $ExpectedSourceSha -or
      [string]$summary.fault_matrix_source_sha -cne [string]$summary.canary_source_sha -or
      [string]$summary.fault_matrix_gate_state -cne 'passed' -or
      [string]$summary.fault_matrix_gate_digest -cne $rollbackDigest) {
    throw 'fault matrix binding'
  }
  if ([string]$summary.workspace_id_digest -notmatch '^sha256:[0-9a-f]{64}$' -or
      [string]$summary.truth_prefix_digest_before -notmatch '^sha256:[0-9a-f]{64}$' -or
      [string]$summary.truth_prefix_digest_after -notmatch '^sha256:[0-9a-f]{64}$' -or
      [string]$summary.truth_prefix_digest_before -cne [string]$summary.truth_prefix_digest_after) {
    throw 'digest identity'
  }
  $policyPath = Full-Path 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json'
  $casesPath = Full-Path 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_cases.json'
  $policy = Get-Content -Raw -LiteralPath $policyPath | ConvertFrom-Json
  $caseIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  foreach ($case in @(Get-Content -Raw -LiteralPath $casesPath | ConvertFrom-Json)) {
    if (-not $caseIds.Add([string]$case.case_id)) { throw 'duplicate frozen case' }
  }
  if ($caseIds.Count -eq 0) { throw 'empty frozen cases' }
  $policyDigest = (Get-FileHash -Algorithm SHA256 -LiteralPath $policyPath).Hash.ToLowerInvariant()
  if ([string]$summary.policy_digest -cne $policyDigest -or
      [string]$summary.candidate_tree_digest -cne (Digest-Inputs) -or
      $policy.release_default_enabled -ne $false) { throw 'frozen input digest' }
  $eventsDigest = (Get-FileHash -Algorithm SHA256 -LiteralPath $eventsFull).Hash.ToLowerInvariant()
  if ([string]$summary.events_sha256 -cne $eventsDigest) { throw 'event digest' }

  $eventFields = @(
    'schema_revision','ordinal','case_id','invocation_id_digest','candidate_digest',
    'terminal_state','fallback_reason','route_id','provider_id','model_id',
    'data_processing_policy_id','data_processing_policy_revision','outbound_content_digest',
    'input_tokens','output_tokens','total_tokens','cost_state','cost_currency',
    'cost_rate_revision','estimated_cost_micros','latency_ms','critical_key_count',
    'retained_critical_key_count','protected_digest_before','protected_digest_after',
    'source_range_start','source_range_end','candidate_frontier_before','candidate_frontier_after',
    'invalid_output_accepted','leakage_marker_count'
  )
  $records = [Collections.Generic.List[object]]::new()
  foreach ($line in [IO.File]::ReadAllLines($eventsFull)) {
    if ([string]::IsNullOrWhiteSpace($line)) { throw 'blank event line' }
    $record = $line | ConvertFrom-Json
    if (-not (Exact-Fields $record $eventFields)) { throw 'event fields' }
    $records.Add($record)
  }
  $required = U64 $policy.canary.required_terminal_attempts
  $requiredValid = U64 $policy.canary.required_valid_terminal_attempts
  $maximumDispatched = U64 $policy.canary.maximum_dispatched_attempts
  $maximumRecoverable = U64 $policy.canary.maximum_recoverable_failures
  if ($records.Count -ne $required -or $required -ne $requiredValid -or
      (U64 $summary.required_terminal_attempts) -ne $required -or
      (U64 $summary.required_valid_terminal_attempts) -ne $requiredValid -or
      (U64 $summary.terminal_attempt_count) -ne $requiredValid -or
      (U64 $summary.valid_terminal_attempt_count) -ne $requiredValid -or
      (U64 $summary.maximum_dispatched_attempts) -ne $maximumDispatched -or
      (U64 $summary.dispatched_attempt_count) -gt $maximumDispatched -or
      (U64 $summary.recoverable_failure_count) -gt $maximumRecoverable -or
      (U64 $summary.dispatched_attempt_count) -ne
        ((U64 $summary.valid_terminal_attempt_count) + (U64 $summary.recoverable_failure_count)) -or
      (U64 $summary.remaining_replacement_budget) -ne
        ($maximumRecoverable - (U64 $summary.recoverable_failure_count))) { throw 'replacement counters' }
  $reasonFields = @('provider_call_transient','invalid_usage_timeout','invalid_usage_unknown')
  if (-not (Exact-Fields $summary.recoverable_failure_reason_counts $reasonFields)) { throw 'replacement reason fields' }
  [uint64]$reasonTotal = 0
  foreach ($reasonField in $reasonFields) {
    $reasonCount = U64 $summary.recoverable_failure_reason_counts.$reasonField
    $sum = ([Numerics.BigInteger]$reasonTotal) + $reasonCount
    if ($sum -gt [Numerics.BigInteger][uint64]::MaxValue) { throw 'replacement reason overflow' }
    $reasonTotal = [uint64]$sum
  }
  if ($reasonTotal -ne (U64 $summary.recoverable_failure_count)) { throw 'replacement reason counts' }

  $ordinals = [Collections.Generic.HashSet[uint64]]::new()
  $invocations = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $candidates = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  $seenCases = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
  [uint64]$success = 0; [uint64]$fallback = 0; [uint64]$invalid = 0; [uint64]$leaks = 0
  [uint64]$critical = 0; [uint64]$retained = 0; [uint64]$totalCost = 0; [uint64]$maxCost = 0
  $latencies = [Collections.Generic.List[uint64]]::new()
  for ($index = 0; $index -lt $records.Count; $index++) {
    $event = $records[$index]
    $ordinal = U64 $event.ordinal
    if ((U64 $event.schema_revision) -ne 1 -or
        (U64 $event.data_processing_policy_revision) -ne 1 -or
        $ordinal -ne ($index + 1) -or -not $ordinals.Add($ordinal)) { throw 'event identity' }
    if ([string]$event.case_id -notmatch '^[a-z0-9][a-z0-9_-]{0,63}$' -or
        -not $caseIds.Contains([string]$event.case_id) -or
        [string]$event.invocation_id_digest -notmatch '^sha256:[0-9a-f]{64}$' -or
        [string]$event.candidate_digest -notmatch '^sha256:[0-9a-f]{64}$' -or
        -not $invocations.Add([string]$event.invocation_id_digest) -or
        -not $candidates.Add([string]$event.candidate_digest)) { throw 'terminal identity' }
    $seenCases.Add([string]$event.case_id) | Out-Null
    foreach ($field in @('route_id','provider_id','model_id','data_processing_policy_id','data_processing_policy_revision','cost_state','cost_currency','cost_rate_revision')) {
      if ([string]$event.$field -cne [string]$summary.$field) { throw 'route or cost identity' }
    }
    if ([string]$event.outbound_content_digest -notmatch '^sha256:[0-9a-f]{64}$' -or
        [string]$event.protected_digest_before -notmatch '^sha256:[0-9a-f]{64}$' -or
        [string]$event.protected_digest_after -cne [string]$event.protected_digest_before) {
      throw 'event digest shape'
    }
    $inputTokens = U64 $event.input_tokens; $outputTokens = U64 $event.output_tokens
    $totalTokens = U64 $event.total_tokens
    if (([Numerics.BigInteger]$inputTokens + $outputTokens) -ne $totalTokens) { throw 'usage total' }
    if ([string]$event.cost_state -cne 'estimated' -or [string]$event.cost_currency -cne 'USD') {
      throw 'cost state'
    }
    $cost = U64 $event.estimated_cost_micros
    if ($cost -gt (U64 $policy.canary.maximum_estimated_cost_micros_per_attempt)) { throw 'attempt cost' }
    $sum = ([Numerics.BigInteger]$totalCost) + $cost
    if ($sum -gt [Numerics.BigInteger][uint64]::MaxValue) { throw 'cost overflow' }
    $totalCost = [uint64]$sum
    if ($cost -gt $maxCost) { $maxCost = $cost }
    $latencies.Add((U64 $event.latency_ms))
    $eventCritical = U64 $event.critical_key_count; $eventRetained = U64 $event.retained_critical_key_count
    if ($eventCritical -eq 0 -or $eventRetained -gt $eventCritical) { throw 'critical denominator' }
    $critical = [uint64](([Numerics.BigInteger]$critical) + $eventCritical)
    $retained = [uint64](([Numerics.BigInteger]$retained) + $eventRetained)
    if ((U64 $event.source_range_start) -gt (U64 $event.source_range_end) -or
        (U64 $event.candidate_frontier_before) -ne (U64 $event.candidate_frontier_after)) { throw 'frontier range drift' }
    if ($event.invalid_output_accepted -isnot [bool]) { throw 'invalid output boolean' }
    if ($event.invalid_output_accepted -eq $true) { $invalid++ }
    $leaks += U64 $event.leakage_marker_count
    if ([string]$event.terminal_state -ceq 'succeeded') {
      if (-not [string]::IsNullOrEmpty([string]$event.fallback_reason)) { throw 'success fallback reason' }
      $success++
    } elseif ([string]$event.terminal_state -ceq 'fell_back') {
      if ([string]::IsNullOrWhiteSpace([string]$event.fallback_reason)) { throw 'fallback reason' }
      $fallback++
    } else { throw 'terminal state' }
  }
  if ($seenCases.Count -ne $caseIds.Count) { throw 'frozen case coverage' }
  if ($success + $fallback -ne $required -or (U64 $summary.succeeded_attempt_count) -ne $success -or
      (U64 $summary.fallback_attempt_count) -ne $fallback -or
      (U64 $summary.invalid_output_accepted_count) -ne $invalid -or $invalid -ne 0 -or
      (U64 $summary.outbound_raw_or_secret_count) -ne $leaks -or $leaks -ne 0 -or
      (U64 $summary.frontier_or_range_change_count) -ne 0) { throw 'summary counts' }
  if ($critical -eq 0 -or (U64 $summary.protected_retention_bps) -ne 10000 -or
      (U64 $summary.critical_fact_retention_bps) -ne (Rate $retained $critical) -or
      (U64 $summary.critical_fact_retention_bps) -lt (U64 $policy.canary.minimum_critical_fact_retention_bps)) {
    throw 'retention'
  }
  if ((U64 $summary.fault_matrix_fallback_success_bps) -ne 10000 -or
      (U64 $summary.fault_matrix_fallback_success_bps) -lt (U64 $policy.canary.minimum_fault_fallback_success_bps)) {
    throw 'fallback rate'
  }
  if ($totalCost -gt (U64 $policy.canary.maximum_valid_evidence_cost_micros) -or
      (U64 $summary.total_cost_micros) -ne $totalCost -or
      (U64 $summary.valid_evidence_cost_micros) -ne $totalCost -or
      (U64 $summary.maximum_attempt_cost_micros) -ne $maxCost -or
      (U64 $summary.maximum_billing_exposure_micros) -ne
        (U64 $policy.canary.maximum_billing_exposure_micros)) { throw 'cost totals' }
  $latencies.Sort()
  $p50 = $latencies[[Math]::Ceiling($latencies.Count * 50 / 100.0) - 1]
  $p95 = $latencies[[Math]::Ceiling($latencies.Count * 95 / 100.0) - 1]
  if ((U64 $summary.latency_p50_ms) -ne $p50 -or (U64 $summary.latency_p95_ms) -ne $p95 -or
      $p50 -gt (U64 $policy.canary.maximum_p50_latency_ms) -or
      $p95 -gt (U64 $policy.canary.maximum_p95_latency_ms)) { throw 'latency' }
  if ([string]$summary.cost_state -cne 'estimated' -or [string]$summary.cost_currency -cne 'USD') {
    throw 'summary cost state'
  }
  if (($summaryRaw + "`n" + $eventsRaw) -match '(?i)(authorization\s*:|bearer\s+|api[_-]?key\s*[:=]|cookie\s*:|set-cookie\s*:|begin private key|tool_call_id|runtime_events|provider_response|prompt_text|raw_prompt|raw_summary|raw_response)') {
    throw 'leakage marker'
  }
  Write-Output 'PASS'
} catch {
  Block
}
