param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$validator = Join-Path $PSScriptRoot 'validate-v0.19.2-m5-semantic-fold-canary.ps1'
$runner = Join-Path $PSScriptRoot 'run-v0.19.2-m5-semantic-fold-canary.ps1'
$rollback = Join-Path $PSScriptRoot 'test-v0.19.2-m5-semantic-fold-rollback.ps1'
$testRoot = Join-Path $repoRoot ('target/v0192-m5-negative-' + [guid]::NewGuid().ToString('N'))
$summaryPath = Join-Path $testRoot 'summary.json'
$eventsPath = Join-Path $testRoot 'events.jsonl'
$head = (& git -C $repoRoot rev-parse HEAD).Trim()
$caseIds = @((Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_cases.json') | ConvertFrom-Json) | ForEach-Object { [string]$_.case_id })
$frozenPolicy = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json') | ConvertFrom-Json
if ([uint64]$frozenPolicy.timeout_ms -ne 45000 -or
    [uint64]$frozenPolicy.canary.required_terminal_attempts -ne 32 -or
    [uint64]$frozenPolicy.canary.required_valid_terminal_attempts -ne 32 -or
    [uint64]$frozenPolicy.canary.maximum_dispatched_attempts -ne 48 -or
    [uint64]$frozenPolicy.canary.maximum_recoverable_failures -ne 16 -or
    [uint64]$frozenPolicy.canary.maximum_billing_exposure_micros -ne 240000 -or
    [uint64]$frozenPolicy.canary.maximum_valid_evidence_cost_micros -ne 160000 -or
    [uint64]$frozenPolicy.canary.maximum_p50_latency_ms -ne 8000 -or
    [uint64]$frozenPolicy.canary.maximum_p95_latency_ms -ne 18000) {
  throw 'qualification policy v6 drift'
}
foreach ($evidencePath in @(
  'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json',
  'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_cases.json',
  'scripts/fixtures/v0192-m5-semantic-safety-corpus.json',
  'scripts/run-v0.19.2-m5-semantic-fold-canary.ps1',
  'scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1',
  'scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1',
  'scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1',
  'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json',
  'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl'
)) {
  $attribute = @(& git -C $repoRoot check-attr eol -- $evidencePath)
  if ($LASTEXITCODE -ne 0 -or $attribute.Count -ne 1 -or -not $attribute[0].EndsWith(': eol: lf', [StringComparison]::Ordinal)) {
    throw "evidence path does not freeze LF checkout: $evidencePath"
  }
}
$runnerSource = Get-Content -Raw -LiteralPath $runner
if ($runnerSource -notmatch [regex]::Escape('Do not call tools. Reply exactly OK.')) {
  throw 'runner main prompt does not prohibit tool calls'
}
foreach ($requiredFragment in @(
  '$outputFull + ''.blocked'''
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredFragment)) {
    throw "runner does not preserve sanitized blocked evidence: $requiredFragment"
  }
}
foreach ($forbiddenPartialArtifactFragment in @(
  '$eventsFull + ''.blocked''',
  'Copy-Item -LiteralPath $tempSummary',
  'Copy-Item -LiteralPath $tempEvents'
)) {
  if ($runnerSource -match [regex]::Escape($forbiddenPartialArtifactFragment)) {
    throw "runner persists forbidden partial artifact: $forbiddenPartialArtifactFragment"
  }
}
$rollbackInvocation = '$rollbackOutput = @(& pwsh -NoProfile -File $rollbackPath 2>&1)'
$rollbackIndex = $runnerSource.IndexOf($rollbackInvocation, [StringComparison]::Ordinal)
$credentialIndex = $runnerSource.IndexOf('Resolve-Credential $credentialEnv', [StringComparison]::Ordinal)
if ($rollbackIndex -lt 0 -or $credentialIndex -lt 0 -or $rollbackIndex -gt $credentialIndex) {
  throw 'runner does not execute rollback before provider credential resolution'
}
foreach ($requiredBinding in @(
  'fault_matrix_source_sha=$head',
  'fault_matrix_gate_digest=$rollbackDigest',
  "fault_matrix_gate_state='passed'"
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredBinding)) {
    throw "runner does not bind rollback evidence: $requiredBinding"
  }
}
foreach ($requiredDiagnostic in @(
  'Safe-Cli-Error-Code $ask',
  'Stop-Canary (''provider_call_'' + $safeProviderReason)',
  'Stop-Canary (''sanitized_observation_'' + $safeObservationReason)',
  'Safe-Terminal-Reason $record',
  'Stop-Canary (''invalid_usage_'' + $safeUsageReason)'
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredDiagnostic)) {
    throw "runner does not preserve safe diagnostics: $requiredDiagnostic"
  }
}
foreach ($requiredDiagnosticIntegration in @(
  ". `$diagnosticHelperPath",
  "'internal_failure'",
  "'^m5\.semantic_fold\.live_canary\.([a-z0-9_]{1,128})$'",
  'Write-V0192M5BlockedDiagnostic',
  '-DispatchedAttemptCount $dispatchedAttemptCount',
  '-ValidTerminalAttemptCount $validRecords.Count',
  '-RecoverableFailureCount $recoverableFailureCount',
  'if (-not (Test-Path -LiteralPath $blockedDiagnosticPath -PathType Leaf))'
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredDiagnosticIntegration)) {
    throw "runner blocked diagnostic integration missing: $requiredDiagnosticIntegration"
  }
}
foreach ($requiredReplacementIntegration in @(
  '$validRecords = [Collections.Generic.List[object]]::new()',
  'while ($dispatchedAttemptCount -lt [uint32]$policy.canary.maximum_dispatched_attempts',
  '$validRecords.Count -lt [int]$policy.canary.required_valid_terminal_attempts',
  'Resolve-RecoverableFailure',
  "Stop-Canary 'retry_budget_exhausted'"
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredReplacementIntegration)) {
    throw "runner resilient replacement integration missing: $requiredReplacementIntegration"
  }
}
foreach ($obsoleteFailFastFragment in @(
  'for ($ordinal = 1; $ordinal -le [int]$policy.canary.required_terminal_attempts; $ordinal++)',
  "if (`$records.Count -ne 32) { Stop-Canary 'terminal_count_mismatch' }",
  '$currentOrdinal -gt 0 -and $validRecords.Count -lt 32'
)) {
  if ($runnerSource -match [regex]::Escape($obsoleteFailFastFragment)) {
    throw "runner retains obsolete fail-fast loop: $obsoleteFailFastFragment"
  }
}
if ($runnerSource -match [regex]::Escape('$runConfig.chat_model.capabilities.tool_calls = $false') -or
    $runnerSource -match [regex]::Escape('$entry.supports_tools = $false')) {
  throw 'runner must not falsify provider or model tool capability'
}
foreach ($requiredFragment in @(
  "('TaskStateChanged',",
  'if turn == 1:',
  'SELECT sequence_no,event_kind,payload_json FROM runtime_events',
  "'critical_key_count':len(expected_critical)",
  "'retained_critical_key_count':retained"
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredFragment)) {
    throw "runner retention evidence is not derived from typed projected inputs: $requiredFragment"
  }
}
if ($runnerSource -match [regex]::Escape("critical_markers = ' '.join") -or
    $runnerSource -match [regex]::Escape('for item in critical_cases if str(item[''stable_key'']) in compressed')) {
  throw 'runner retention evidence still scores unprojected fixture text'
}
$turnSeedIndex = $runnerSource.IndexOf('for turn in range(14):', [StringComparison]::Ordinal)
$typedSeedIndex = $runnerSource.IndexOf("('TaskStateChanged',", $turnSeedIndex, [StringComparison]::Ordinal)
if ($turnSeedIndex -lt 0 -or $typedSeedIndex -lt 0) {
  throw 'runner typed critical seed is not interleaved with each foldable message pair'
}

function Write-Json([string]$Path, $Value) {
  $json = ($Value | ConvertTo-Json -Depth 20).Replace("`r`n", "`n").Replace("`r", "`n")
  [IO.File]::WriteAllText($Path, ($json + "`n"), [Text.UTF8Encoding]::new($false))
}
function Hash-Text([string]$Text) {
  [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()
}
function Candidate-Digest {
  $paths = @(
    'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json',
    'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_cases.json',
    'scripts/fixtures/v0192-m5-semantic-safety-corpus.json',
    'scripts/run-v0.19.2-m5-semantic-fold-canary.ps1',
    'scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1',
    'scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1',
    'scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1'
  )
  $canonical = ($paths | ForEach-Object { "$_=$((Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $repoRoot $_)).Hash.ToLowerInvariant())" }) -join "`n"
  Hash-Text $canonical
}
function New-Event([int]$Ordinal) {
  [ordered]@{
    schema_revision=1; ordinal=$Ordinal; case_id=$caseIds[($Ordinal - 1) % $caseIds.Count]
    invocation_id_digest=('sha256:' + $Ordinal.ToString('x64'))
    candidate_digest=('sha256:' + ($Ordinal + 100).ToString('x64'))
    terminal_state=$(if ($Ordinal -le 16) {'succeeded'} else {'fell_back'})
    fallback_reason=$(if ($Ordinal -le 16) {''} else {'provider_failure'})
    route_id='primary'; provider_id='provider-a'; model_id='model-a'
    data_processing_policy_id='shareable-v1'; data_processing_policy_revision=1
    outbound_content_digest=('sha256:' + ($Ordinal + 200).ToString('x64'))
    input_tokens=40; output_tokens=8; total_tokens=48; cost_state='estimated'
    cost_currency='USD'; cost_rate_revision=('sha256:' + 'd'.PadLeft(64,'d')); estimated_cost_micros=100
    latency_ms=100; critical_key_count=1; retained_critical_key_count=1
    protected_digest_before=('sha256:' + 'a'.PadLeft(64,'a'))
    protected_digest_after=('sha256:' + 'a'.PadLeft(64,'a'))
    source_range_start=$Ordinal; source_range_end=$Ordinal
    candidate_frontier_before=$Ordinal; candidate_frontier_after=$Ordinal
    invalid_output_accepted=$false; leakage_marker_count=0
  }
}
function Write-Fixture($Events, $Summary) {
  $lines = @($Events | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 })
  [IO.File]::WriteAllText($eventsPath, (($lines -join "`n") + "`n"), [Text.UTF8Encoding]::new($false))
  $Summary.events_sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $eventsPath).Hash.ToLowerInvariant()
  Write-Json $summaryPath $Summary
}
function New-Summary {
  [ordered]@{
    schema_revision=1; status='PASS'; canary_source_sha=$head; candidate_tree_digest=(Candidate-Digest)
    build_profile='release'
    policy_digest=(Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $repoRoot 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json')).Hash.ToLowerInvariant()
    route_id='primary'; provider_id='provider-a'; model_id='model-a'
    data_processing_policy_id='shareable-v1'; data_processing_policy_revision=1
    workspace_id_digest=('sha256:' + 'b'.PadLeft(64,'b')); release_default_enabled=$false
    required_terminal_attempts=32; required_valid_terminal_attempts=32; terminal_attempt_count=32
    maximum_dispatched_attempts=48; dispatched_attempt_count=33; valid_terminal_attempt_count=32
    recoverable_failure_count=1; remaining_replacement_budget=15
    recoverable_failure_reason_counts=[ordered]@{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 }
    succeeded_attempt_count=16; fallback_attempt_count=16; invalid_output_accepted_count=0
    outbound_raw_or_secret_count=0; frontier_or_range_change_count=0
    protected_retention_bps=10000; critical_fact_retention_bps=10000
    fault_matrix_fallback_success_bps=10000; fault_matrix_source_sha=$head
    fault_matrix_gate_digest=('sha256:' + (Get-FileHash -Algorithm SHA256 -LiteralPath $rollback).Hash.ToLowerInvariant())
    fault_matrix_gate_state='passed'; cost_state='estimated'; cost_currency='USD'
    cost_rate_revision=('sha256:' + 'd'.PadLeft(64,'d')); maximum_attempt_cost_micros=100; total_cost_micros=3200
    maximum_billing_exposure_micros=240000; valid_evidence_cost_micros=3200
    latency_p50_ms=100; latency_p95_ms=100
    truth_prefix_digest_before=('sha256:' + 'c'.PadLeft(64,'c'))
    truth_prefix_digest_after=('sha256:' + 'c'.PadLeft(64,'c')); events_sha256=''
  }
}
function Invoke-Validator([string]$ExpectedSha = $head) {
  $output = @(& pwsh -NoProfile -File $validator -SourceMode Exact -ExpectedSourceSha $ExpectedSha -SummaryPath $summaryPath -EventsPath $eventsPath 2>&1)
  [pscustomobject]@{ Code=$LASTEXITCODE; Output=($output -join "`n").Trim() }
}
function Expect-Blocked([string]$Label, [scriptblock]$Mutation, [int]$Count = 32) {
  $events = [Collections.Generic.List[object]]::new()
  1..$Count | ForEach-Object { $events.Add((New-Event $_)) }
  $summary = New-Summary
  & $Mutation $events $summary
  Write-Fixture $events $summary
  $result = Invoke-Validator
  if ($result.Code -eq 0 -or $result.Output -cne 'BLOCKED') { throw "negative case failed: $Label output=$($result.Output)" }
}

[IO.Directory]::CreateDirectory($testRoot) | Out-Null
try {
  $diagnosticHelper = Join-Path $PSScriptRoot 'v0192-m5-semantic-fold-canary-diagnostics.ps1'
  if (-not (Test-Path -LiteralPath $diagnosticHelper -PathType Leaf)) {
    throw 'blocked diagnostic helper missing'
  }
  . $diagnosticHelper
  $blockedPath = Join-Path $testRoot 'mid-loop-summary.json.blocked'
  Write-V0192M5BlockedDiagnostic -Path $blockedPath -SourceSha $head `
    -FailureReason 'invalid_usage_timeout' -RequiredValidTerminalAttempts 32 `
    -MaximumDispatchedAttempts 48 -DispatchedAttemptCount 18 `
    -ValidTerminalAttemptCount 17 -RecoverableFailureCount 1 `
    -RecoverableFailureReasonCounts @{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 }
  $blockedRaw = [IO.File]::ReadAllText($blockedPath)
  $blockedBytes = [IO.File]::ReadAllBytes($blockedPath)
  $blocked = $blockedRaw | ConvertFrom-Json
  $blockedFields = @($blocked.PSObject.Properties.Name | Sort-Object) -join '|'
  $expectedBlockedFields = @(
    'canary_source_sha','dispatched_attempt_count','failure_reason',
    'maximum_dispatched_attempts','partial_events_persisted',
    'recoverable_failure_count','recoverable_failure_reason_counts',
    'required_valid_terminal_attempts','schema_revision','status',
    'valid_terminal_attempt_count'
  ) | Sort-Object
  if ($blockedFields -cne ($expectedBlockedFields -join '|') -or
      $blocked.schema_revision -ne 2 -or $blocked.status -cne 'BLOCKED' -or
      $blocked.canary_source_sha -cne $head -or
      $blocked.failure_reason -cne 'invalid_usage_timeout' -or
      $blocked.required_valid_terminal_attempts -ne 32 -or
      $blocked.maximum_dispatched_attempts -ne 48 -or
      $blocked.dispatched_attempt_count -ne 18 -or
      $blocked.valid_terminal_attempt_count -ne 17 -or
      $blocked.recoverable_failure_count -ne 1 -or
      $blocked.recoverable_failure_reason_counts.provider_call_transient -ne 0 -or
      $blocked.recoverable_failure_reason_counts.invalid_usage_timeout -ne 1 -or
      $blocked.recoverable_failure_reason_counts.invalid_usage_unknown -ne 0 -or
      $blocked.partial_events_persisted -ne $false -or
      $blockedRaw.Contains("`r") -or
      ($blockedBytes.Count -ge 3 -and $blockedBytes[0] -eq 0xEF -and $blockedBytes[1] -eq 0xBB -and $blockedBytes[2] -eq 0xBF)) {
    throw 'blocked diagnostic contract mismatch'
  }
  $budgetBlockedPath = Join-Path $testRoot 'budget-summary.json.blocked'
  Write-V0192M5BlockedDiagnostic -Path $budgetBlockedPath -SourceSha $head `
    -FailureReason 'retry_budget_exhausted' -RequiredValidTerminalAttempts 32 `
    -MaximumDispatchedAttempts 48 -DispatchedAttemptCount 17 `
    -ValidTerminalAttemptCount 0 -RecoverableFailureCount 17 `
    -RecoverableFailureReasonCounts @{ provider_call_transient=0; invalid_usage_timeout=17; invalid_usage_unknown=0 }
  $budgetBlocked = (Get-Content -LiteralPath $budgetBlockedPath -Raw | ConvertFrom-Json)
  if ($budgetBlocked.failure_reason -cne 'retry_budget_exhausted' -or
      $budgetBlocked.dispatched_attempt_count -ne 17 -or
      $budgetBlocked.valid_terminal_attempt_count -ne 0 -or
      $budgetBlocked.recoverable_failure_count -ne 17 -or
      $budgetBlocked.recoverable_failure_reason_counts.invalid_usage_timeout -ne 17) {
    throw 'retry budget diagnostic contract mismatch'
  }
  $unsafePath = Join-Path $testRoot 'unsafe-summary.json.blocked'
  $unsafeRejected = $false
  try {
    Write-V0192M5BlockedDiagnostic -Path $unsafePath -SourceSha $head `
      -FailureReason 'Bearer secret' -RequiredValidTerminalAttempts 32 `
      -MaximumDispatchedAttempts 48 -DispatchedAttemptCount 18 `
      -ValidTerminalAttemptCount 17 -RecoverableFailureCount 1 `
      -RecoverableFailureReasonCounts @{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 }
  } catch {
    if ($_.Exception.Message -cne 'blocked_diagnostic.failure_reason') { throw }
    $unsafeRejected = $true
  }
  if (-not $unsafeRejected -or (Test-Path -LiteralPath $unsafePath)) {
    throw 'unsafe blocked diagnostic reason passed'
  }
  $invalidDiagnostics = @(
    @{ Label='source'; Expected='blocked_diagnostic.source_sha'; Values=@{ SourceSha=('0' * 39); Required=32; Maximum=48; Dispatched=18; Valid=17; Recoverable=1; Counts=@{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 } } },
    @{ Label='required'; Expected='blocked_diagnostic.required_valid_count'; Values=@{ SourceSha=$head; Required=31; Maximum=48; Dispatched=18; Valid=17; Recoverable=1; Counts=@{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 } } },
    @{ Label='maximum'; Expected='blocked_diagnostic.maximum_dispatched_count'; Values=@{ SourceSha=$head; Required=32; Maximum=47; Dispatched=18; Valid=17; Recoverable=1; Counts=@{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 } } },
    @{ Label='counts'; Expected='blocked_diagnostic.counts'; Values=@{ SourceSha=$head; Required=32; Maximum=48; Dispatched=18; Valid=17; Recoverable=0; Counts=@{ provider_call_transient=0; invalid_usage_timeout=1; invalid_usage_unknown=0 } } },
    @{ Label='histogram'; Expected='blocked_diagnostic.reason_counts'; Values=@{ SourceSha=$head; Required=32; Maximum=48; Dispatched=18; Valid=17; Recoverable=1; Counts=@{ provider_call_transient=0; invalid_usage_timeout=1; unsafe_reason=0 } } }
  )
  foreach ($case in $invalidDiagnostics) {
    $rejected = $false
    try {
      Write-V0192M5BlockedDiagnostic -Path (Join-Path $testRoot "$($case.Label).blocked") `
        -SourceSha $case.Values.SourceSha -FailureReason 'invalid_usage_timeout' `
        -RequiredValidTerminalAttempts $case.Values.Required `
        -MaximumDispatchedAttempts $case.Values.Maximum `
        -DispatchedAttemptCount $case.Values.Dispatched `
        -ValidTerminalAttemptCount $case.Values.Valid `
        -RecoverableFailureCount $case.Values.Recoverable `
        -RecoverableFailureReasonCounts $case.Values.Counts
    } catch {
      if ($_.Exception.Message -cne $case.Expected) { throw }
      $rejected = $true
    }
    if (-not $rejected) { throw "invalid blocked diagnostic passed: $($case.Label)" }
  }
  $events = [Collections.Generic.List[object]]::new(); 1..32 | ForEach-Object { $events.Add((New-Event $_)) }
  $summary = New-Summary; Write-Fixture $events $summary
  $valid = Invoke-Validator
  if ($valid.Code -ne 0 -or $valid.Output -cne 'PASS') { throw "valid fixture blocked: $($valid.Output)" }

  foreach ($event in $events) { $event.terminal_state = 'succeeded'; $event.fallback_reason = '' }
  $summary.succeeded_attempt_count = 32; $summary.fallback_attempt_count = 0
  Write-Fixture $events $summary
  $allSuccess = Invoke-Validator
  if ($allSuccess.Code -ne 0 -or $allSuccess.Output -cne 'PASS') { throw "all-success fixture blocked: $($allSuccess.Output)" }

  $crlfEvents = [Collections.Generic.List[object]]::new(); 1..32 | ForEach-Object { $crlfEvents.Add((New-Event $_)) }
  $crlfSummary = New-Summary
  $crlfLines = @($crlfEvents | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 })
  [IO.File]::WriteAllText($eventsPath, (($crlfLines -join "`r`n") + "`r`n"), [Text.UTF8Encoding]::new($false))
  $crlfSummary.events_sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $eventsPath).Hash.ToLowerInvariant()
  Write-Json $summaryPath $crlfSummary
  $crlf = Invoke-Validator
  if ($crlf.Code -eq 0 -or $crlf.Output -cne 'BLOCKED') { throw 'non-canonical CRLF evidence passed' }

  $sourceMismatch = Invoke-Validator ('0' * 40)
  if ($sourceMismatch.Code -eq 0 -or $sourceMismatch.Output -cne 'BLOCKED') { throw 'source mismatch passed' }

  Expect-Blocked 'v6 summary shape' { param($e,$s) [void]$s.Remove('valid_terminal_attempt_count') }
  Expect-Blocked 'replacement counter mismatch' { param($e,$s) $s.dispatched_attempt_count = 33; $s.recoverable_failure_count = 0 }
  Expect-Blocked 'replacement histogram mismatch' { param($e,$s) $s.recoverable_failure_reason_counts.invalid_usage_timeout = 2 }
  Expect-Blocked 'billing exposure mismatch' { param($e,$s) $s.maximum_billing_exposure_micros = 240001 }
  Expect-Blocked 'partial event publication' { param($e,$s) $e.Add((New-Event 33)) }
  Expect-Blocked 'candidate tree digest' { param($e,$s) $s.candidate_tree_digest = '0' * 64 }
  Expect-Blocked 'release default' { param($e,$s) $s.release_default_enabled = $true }
  Expect-Blocked 'missing workspace opt-in' { param($e,$s) $s.workspace_id_digest = '' }
  Expect-Blocked 'route mismatch' { param($e,$s) $e[0].route_id = 'secondary' }
  Expect-Blocked 'event schema revision' { param($e,$s) $e[0].schema_revision = 2 }
  Expect-Blocked 'policy revision shape' { param($e,$s) $e[0].data_processing_policy_revision = 'one'; $s.data_processing_policy_revision = 'one' }
  Expect-Blocked 'unknown public case' { param($e,$s) $e[0].case_id = 'unknown-case' }
  Expect-Blocked '31 samples' {} 31
  Expect-Blocked '33 samples' {} 33
  Expect-Blocked 'missing usage' { param($e,$s) $e[0].input_tokens = $null }
  Expect-Blocked 'inconsistent usage' { param($e,$s) $e[0].total_tokens = 49 }
  Expect-Blocked 'unknown rate' { param($e,$s) $e[0].cost_state = 'unknown_rate' }
  Expect-Blocked 'unbound cost rate revision' { param($e,$s) $e[0].cost_rate_revision = 'rates-v1'; $s.cost_rate_revision = 'rates-v1' }
  Expect-Blocked 'unsupported currency' { param($e,$s) $e[0].cost_currency = 'EUR' }
  Expect-Blocked 'cost overflow' { param($e,$s) $e[0].estimated_cost_micros = '18446744073709551616' }
  Expect-Blocked 'metric overflow' { param($e,$s) $e[0].critical_key_count = '18446744073709551616' }
  Expect-Blocked 'p50 overflow' { param($e,$s) 0..16 | ForEach-Object { $e[$_].latency_ms = 8001 } }
  Expect-Blocked 'p95 overflow' { param($e,$s) 0..30 | ForEach-Object { $e[$_].latency_ms = 18001 } }
  Expect-Blocked 'critical loss' { param($e,$s) $e[0].retained_critical_key_count = 0 }
  Expect-Blocked 'invalid output accepted' { param($e,$s) $e[0].invalid_output_accepted = $true }
  Expect-Blocked 'invalid output pseudo boolean' { param($e,$s) $e[0].invalid_output_accepted = 'false' }
  Expect-Blocked 'leakage marker' { param($e,$s) $e[0].fallback_reason = 'authorization: bearer synthetic' }
  Expect-Blocked 'range drift' { param($e,$s) $e[0].candidate_frontier_after = 2 }
  Expect-Blocked 'fault matrix rate below 10000' { param($e,$s) $s.fault_matrix_fallback_success_bps = 9999 }
  Expect-Blocked 'fault matrix source mismatch' { param($e,$s) $s.fault_matrix_source_sha = '0' * 40 }
  Expect-Blocked 'fault matrix state mismatch' { param($e,$s) $s.fault_matrix_gate_state = 'failed' }
  Expect-Blocked 'fault matrix digest mismatch' { param($e,$s) $s.fault_matrix_gate_digest = 'sha256:' + ('0' * 64) }
  Expect-Blocked 'extra field' { param($e,$s) $e[0].extra_field = 'x' }
  Expect-Blocked 'duplicate identity' { param($e,$s) $e[1].invocation_id_digest = $e[0].invocation_id_digest }
  Expect-Blocked 'zero denominator' { param($e,$s) $e[0].critical_key_count = 0; $e[0].retained_critical_key_count = 0 }

  [IO.File]::WriteAllText($eventsPath, "not-json`n", [Text.UTF8Encoding]::new($false)); $summary = New-Summary
  $summary.events_sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $eventsPath).Hash.ToLowerInvariant(); Write-Json $summaryPath $summary
  $malformed = Invoke-Validator
  if ($malformed.Code -eq 0 -or $malformed.Output -cne 'BLOCKED') { throw 'malformed JSONL passed' }

  $savedAck = $env:ZEN_AGENT_M5_LIVE_CANARY_ACK
  try {
    Remove-Item Env:ZEN_AGENT_M5_LIVE_CANARY_ACK -ErrorAction SilentlyContinue
    $runnerOutput = @(& pwsh -NoProfile -File $runner -ProfileDir $testRoot -WorkspaceId 'workspace-m5' -ExpectedSourceSha $head -OutputPath $summaryPath -EventsPath $eventsPath 2>&1)
    if ($LASTEXITCODE -eq 0 -or ($runnerOutput -join "`n") -notmatch 'provider_cost_ack_missing') { throw 'runner did not require cost acknowledgement' }
  } finally {
    if ($null -ne $savedAck) { $env:ZEN_AGENT_M5_LIVE_CANARY_ACK = $savedAck }
  }
  Write-Output 'M5_SEMANTIC_FOLD_CANARY_NEGATIVE_PASS'
} finally {
  if (Test-Path -LiteralPath $testRoot) {
    $targetPrefix = [IO.Path]::GetFullPath((Join-Path $repoRoot 'target')).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    $resolved = [IO.Path]::GetFullPath($testRoot)
    if (-not $resolved.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'unsafe cleanup path' }
    Remove-Item -LiteralPath $resolved -Recurse -Force
  }
}
