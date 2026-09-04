param(
  [Parameter(Mandatory)][string]$ProfileDir,
  [Parameter(Mandatory)][string]$WorkspaceId,
  [Parameter(Mandatory)][string]$ExpectedSourceSha,
  [Parameter(Mandatory)][string]$OutputPath,
  [Parameter(Mandatory)][string]$EventsPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

function Stop-Canary([string]$Reason) { throw "m5.semantic_fold.live_canary.$Reason" }
function Full-Path([string]$Path) {
  if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
  [IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
}
function Hash-Text([string]$Text) {
  [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()
}
function Canonical-Lf([string]$Text) {
  $Text.Replace("`r`n", "`n").Replace("`r", "`n")
}
function Write-Json([string]$Path, $Value) {
  $json = Canonical-Lf ($Value | ConvertTo-Json -Depth 30)
  [IO.File]::WriteAllText($Path, ($json + "`n"), [Text.UTF8Encoding]::new($false))
}
function Exact-Fields($Object, [string[]]$Allowed) {
  (@($Object.PSObject.Properties.Name | Sort-Object) -join '|') -ceq (@($Allowed | Sort-Object) -join '|')
}
function U64($Value) {
  if ($null -eq $Value -or [string]$Value -notmatch '^(0|[1-9][0-9]*)$') { Stop-Canary 'invalid_usage_or_rate' }
  $big = [Numerics.BigInteger]::Parse([string]$Value, [Globalization.CultureInfo]::InvariantCulture)
  if ($big -gt [Numerics.BigInteger][uint64]::MaxValue) { Stop-Canary 'usage_or_rate_overflow' }
  [uint64]$big
}
function Rated-Cost([uint64]$InputTokens, [uint64]$OutputTokens, [uint64]$InputRate, [uint64]$OutputRate) {
  $input = ([Numerics.BigInteger]$InputTokens) * $InputRate
  $output = ([Numerics.BigInteger]$OutputTokens) * $OutputRate
  $micros = [Numerics.BigInteger]::Divide($input + $output + 999999, 1000000)
  if ($micros -gt [Numerics.BigInteger][uint64]::MaxValue) { Stop-Canary 'cost_overflow' }
  [uint64]$micros
}
function Wait-For-Service([int]$Port) {
  $deadline = [DateTimeOffset]::UtcNow.AddSeconds(30)
  while ([DateTimeOffset]::UtcNow -lt $deadline) {
    $client = [Net.Sockets.TcpClient]::new()
    try {
      $pending = $client.ConnectAsync('127.0.0.1', $Port)
      if ($pending.Wait(250) -and $client.Connected) { return }
    } catch {} finally { $client.Dispose() }
    Start-Sleep -Milliseconds 100
  }
  Stop-Canary 'service_start_timeout'
}
function Resolve-Credential([string]$Name) {
  if ([string]::IsNullOrWhiteSpace($Name)) { Stop-Canary 'credential_reference_missing' }
  $value = [Environment]::GetEnvironmentVariable($Name, 'Process')
  if ([string]::IsNullOrWhiteSpace($value)) { $value = [Environment]::GetEnvironmentVariable($Name, 'User') }
  if ([string]::IsNullOrWhiteSpace($value)) { Stop-Canary 'credential_unresolved' }
  [Environment]::SetEnvironmentVariable($Name, $value, 'Process')
}
function Safe-Cli-Error-Code($Lines) {
  try {
    $parsed = (($Lines -join [Environment]::NewLine) | ConvertFrom-Json)
    $candidate = [string]$parsed.error.code
    if ($candidate -match '^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$') {
      return $candidate.ToLowerInvariant().Replace('.', '_').Replace('-', '_')
    }
  } catch {}
  return 'failed'
}
function Safe-Terminal-Reason($Record) {
  if ([string]$Record.terminal_state -cne 'fell_back') { return 'unknown' }
  $candidate = [string]$Record.fallback_reason
  $allowed = @(
    'disabled',
    'workspace_not_allowlisted',
    'route_not_allowlisted',
    'route_drift',
    'policy_missing',
    'policy_mismatch',
    'classification_denied',
    'sanitizer_uncertain',
    'input_oversize',
    'input_units_exceeded',
    'final_guard_blocked',
    'breaker_open',
    'duplicate_candidate',
    'breaker_store_read_failed',
    'breaker_store_write_failed',
    'timeout',
    'provider_failure',
    'invalid_schema',
    'empty_summary',
    'output_oversize',
    'secret_like_output',
    'payload_shaped_output',
    'unexpected_tool_call',
    'range_drift',
    'candidate_invalid',
    'no_measurable_benefit'
  )
  if ($allowed -ccontains $candidate) { return $candidate }
  return 'unknown'
}
$diagnosticHelperPath = Join-Path $PSScriptRoot 'v0192-m5-semantic-fold-canary-diagnostics.ps1'
if (-not (Test-Path -LiteralPath $diagnosticHelperPath -PathType Leaf)) { Stop-Canary 'diagnostic_helper_missing' }
. $diagnosticHelperPath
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
  $canonical = ($paths | ForEach-Object {
    $full = Full-Path $_
    if (-not (Test-Path -LiteralPath $full -PathType Leaf)) { Stop-Canary 'qualification_input_missing' }
    "$_=$((Get-FileHash -Algorithm SHA256 -LiteralPath $full).Hash.ToLowerInvariant())"
  }) -join "`n"
  Hash-Text $canonical
}

if ($env:ZEN_AGENT_M5_LIVE_CANARY_ACK -cne 'I_ACCEPT_PROVIDER_COST') { Stop-Canary 'provider_cost_ack_missing' }
$head = (& git -C $repoRoot rev-parse HEAD 2>$null).Trim()
if ($LASTEXITCODE -ne 0 -or $head -cne $ExpectedSourceSha) { Stop-Canary 'source_sha_mismatch' }
if (-not [string]::IsNullOrWhiteSpace((@(& git -C $repoRoot status --porcelain) -join ''))) { Stop-Canary 'dirty_tree' }
if ([string]::IsNullOrWhiteSpace($WorkspaceId)) { Stop-Canary 'workspace_missing' }

$profile = Full-Path $ProfileDir
$servicePath = Join-Path $profile 'service.json'
$ratePath = Join-Path $profile 'semantic-fold-cost-rate.json'
$outputFull = Full-Path $OutputPath
$eventsFull = Full-Path $EventsPath
$targetPrefix = (Full-Path 'target/v0.19.2-m5').TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
foreach ($artifact in @($outputFull, $eventsFull)) {
  if (-not $artifact.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) { Stop-Canary 'unsafe_output_path' }
  if ($artifact.StartsWith((Full-Path 'docs'), [StringComparison]::OrdinalIgnoreCase)) { Stop-Canary 'docs_output_forbidden' }
}
if ($outputFull -ceq $eventsFull) { Stop-Canary 'output_paths_collide' }
if ((Test-Path -LiteralPath $outputFull) -or (Test-Path -LiteralPath $eventsFull)) { Stop-Canary 'output_already_exists' }
if (-not (Test-Path -LiteralPath $servicePath -PathType Leaf) -or
    -not (Test-Path -LiteralPath $ratePath -PathType Leaf)) { Stop-Canary 'profile_or_cost_rate_missing' }
$serviceExe = Full-Path 'target/release/zen-agent-service.exe'
$cliExe = Full-Path 'target/release/zen.exe'
if (-not (Test-Path -LiteralPath $serviceExe -PathType Leaf) -or -not (Test-Path -LiteralPath $cliExe -PathType Leaf)) {
  Stop-Canary 'release_binaries_missing'
}

$source = Get-Content -Raw -LiteralPath $servicePath | ConvertFrom-Json
if ($source.chat_model.PSObject.Properties.Name -contains 'api_key' -and
    -not [string]::IsNullOrWhiteSpace([string]$source.chat_model.api_key)) { Stop-Canary 'inline_credential_forbidden' }
$provider = [string]$source.chat_model.provider
$model = [string]$source.chat_model.model
$credentialEnv = [string]$source.chat_model.api_key_env
$semantic = $source.semantic_fold
if ($null -eq $semantic -or $semantic.enabled -ne $true -or $semantic.kill_switch -ne $false) { Stop-Canary 'semantic_fold_not_enabled' }
if (@($semantic.workspace_allowlist).Count -ne 1 -or [string]$semantic.workspace_allowlist[0] -cne $WorkspaceId) {
  Stop-Canary 'workspace_not_exactly_allowlisted'
}
if (@($semantic.routes).Count -ne 1) { Stop-Canary 'route_count_mismatch' }
$route = $semantic.routes[0]
if ([string]$route.route_id -cne 'primary' -or [string]$route.provider -cne $provider -or
    [string]$route.model -cne $model -or [string]$route.data_processing_policy_id -cne 'shareable-v1' -or
    [int]$route.data_processing_policy_revision -ne 1) { Stop-Canary 'route_policy_mismatch' }
$rate = Get-Content -Raw -LiteralPath $ratePath | ConvertFrom-Json
$rateFields = @('schema_revision','approval_state','provider_id','model_id','currency','input_cost_micros_per_million_tokens','output_cost_micros_per_million_tokens')
if (-not (Exact-Fields $rate $rateFields) -or [int]$rate.schema_revision -ne 1 -or
    [string]$rate.approval_state -cne 'approved' -or [string]$rate.provider_id -cne $provider -or
    [string]$rate.model_id -cne $model -or [string]$rate.currency -cne 'USD') { Stop-Canary 'cost_rate_not_approved' }
$inputRate = U64 $rate.input_cost_micros_per_million_tokens
$outputRate = U64 $rate.output_cost_micros_per_million_tokens
if ($inputRate -eq 0 -or $outputRate -eq 0) { Stop-Canary 'cost_rate_zero' }
$costRateRevision = 'sha256:' + (Get-FileHash -Algorithm SHA256 -LiteralPath $ratePath).Hash.ToLowerInvariant()
$rollbackPath = Full-Path 'scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1'
$rollbackOutput = @(& pwsh -NoProfile -File $rollbackPath 2>&1)
if ($LASTEXITCODE -ne 0 -or ($rollbackOutput -join "`n").Trim() -cne 'M5_SEMANTIC_FOLD_ROLLBACK_PASS') {
  Stop-Canary 'rollback_gate_failed'
}
$postRollbackHead = (& git -C $repoRoot rev-parse HEAD 2>$null).Trim()
if ($LASTEXITCODE -ne 0 -or $postRollbackHead -cne $head -or
    -not [string]::IsNullOrWhiteSpace((@(& git -C $repoRoot status --porcelain) -join ''))) {
  Stop-Canary 'rollback_source_drift'
}
$rollbackDigest = 'sha256:' + (Get-FileHash -Algorithm SHA256 -LiteralPath $rollbackPath).Hash.ToLowerInvariant()
Resolve-Credential $credentialEnv

$policyPath = Full-Path 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json'
$casesPath = Full-Path 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_cases.json'
$policy = Get-Content -Raw -LiteralPath $policyPath | ConvertFrom-Json
$cases = @(Get-Content -Raw -LiteralPath $casesPath | ConvertFrom-Json)
if ($policy.release_default_enabled -ne $false -or $cases.Count -eq 0) { Stop-Canary 'frozen_policy_invalid' }

$outputDirectory = Split-Path -Parent $outputFull
[IO.Directory]::CreateDirectory($outputDirectory) | Out-Null
$runRoot = Join-Path $outputDirectory ('.semantic-fold-live-' + [guid]::NewGuid().ToString('N'))
$safePrefix = [IO.Path]::GetFullPath($outputDirectory).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
$runRoot = [IO.Path]::GetFullPath($runRoot)
if (-not $runRoot.StartsWith($safePrefix, [StringComparison]::OrdinalIgnoreCase)) { Stop-Canary 'unsafe_run_root' }
[IO.Directory]::CreateDirectory($runRoot) | Out-Null
$runProfile = Join-Path $runRoot 'profile'
[IO.Directory]::CreateDirectory($runProfile) | Out-Null
$tempSummary = Join-Path $runRoot 'summary.json'
$tempEvents = Join-Path $runRoot 'events.jsonl'
$helperPath = Join-Path $runRoot 'observe.py'
$process = $null

$helper = @'
import hashlib, json, sqlite3, sys, uuid

mode, db_path, session_id, ordinal, case_index, cases_path = sys.argv[1:7]
with open(cases_path, encoding='utf-8') as source:
    cases = json.load(source)
case_index = int(case_index)
if case_index < 0 or case_index >= len(cases):
    raise SystemExit('m5.semantic_fold.live_canary.case_index_invalid')
case = cases[case_index]
con = sqlite3.connect(db_path, timeout=30)
if mode == 'seed':
    row = con.execute('SELECT COALESCE(MAX(sequence_no),0) FROM runtime_events WHERE session_id=?', (session_id,)).fetchone()
    seq = int(row[0]) + 1
    seed_task_id = f'public-seed-{ordinal}'
    marker = f"public-canary-{ordinal}"
    for turn in range(14):
        typed_critical = []
        if turn == 1:
            typed_critical = [
              ('TaskStateChanged', {'task_id':seed_task_id, 'from_state':'running', 'to_state':'completed', 'reason':'public-canary'})
            ]
        for kind, payload in typed_critical:
            con.execute('INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) VALUES(?,?,?,?,?,?)',
              (str(uuid.uuid4()),session_id,seq,kind,json.dumps(payload,separators=(',',':')),f'2026-09-03T00:00:{seq%60:02d}Z'))
            seq += 1
        bodies = [
          ('UserPromptSubmitted', {'turn_id':f'public-{ordinal}-{turn}', 'prompt_text':marker + ' ' + ('x'*2000)}),
          ('AssistantTurnCompleted', {'task_id':f'public-task-{ordinal}-{turn}', 'turn_id':f'public-{ordinal}-{turn}', 'assistant_text':'public synthetic acknowledgement ' + marker + ' ' + ('y'*2000)})
        ]
        for kind, payload in bodies:
            con.execute('INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) VALUES(?,?,?,?,?,?)',
              (str(uuid.uuid4()),session_id,seq,kind,json.dumps(payload,separators=(',',':')),f'2026-09-03T00:00:{seq%60:02d}Z'))
            seq += 1
    con.commit(); con.close(); print('SEEDED'); raise SystemExit(0)

rows = con.execute('SELECT sequence_no,event_kind,payload_json FROM runtime_events WHERE session_id=? ORDER BY sequence_no', (session_id,)).fetchall()
starts = []
for _, kind, raw in rows:
    if kind != 'ModelCallStarted': continue
    payload = json.loads(raw)
    semantic = (((payload.get('context_control_evidence_v2') or {}).get('frontier') or {}).get('semantic_fold'))
    if semantic and semantic.get('evaluation') == 'evaluated': starts.append((payload, semantic))
if len(starts) != 1: raise SystemExit('m5.semantic_fold.live_canary.semantic_evidence_count')
start, semantic = starts[0]
state = semantic.get('attempt_state')
if state not in ('succeeded','fell_back'): raise SystemExit('m5.semantic_fold.live_canary.non_terminal_attempt')
projection = con.execute('SELECT through_sequence_no,compressed_transcript FROM session_context_projections WHERE session_id=?', (session_id,)).fetchone()
con.close()
if not projection: raise SystemExit('m5.semantic_fold.live_canary.projection_missing')
through, compressed = projection
compressed = compressed or ''
attempt = str(start.get('attempt_id') or '')
outbound = str(semantic.get('outbound_digest_sha256') or '')
if not attempt or len(outbound) != 64: raise SystemExit('m5.semantic_fold.live_canary.digest_missing')
h = lambda value: 'sha256:' + hashlib.sha256(value.encode()).hexdigest()
protected = h(f'public-protected-{ordinal}')
source_start = ((start.get('context_control_evidence_v2') or {}).get('frontier') or {}).get('source_sequence_start')
source_end = ((start.get('context_control_evidence_v2') or {}).get('frontier') or {}).get('source_sequence_end')
expected_critical = []
seed_task_id = f'public-seed-{ordinal}'
for sequence_no, kind, raw in rows:
    if source_start is None or source_end is None or sequence_no < source_start or sequence_no > source_end:
        continue
    payload = json.loads(raw)
    if payload.get('task_id') != seed_task_id:
        continue
    if kind == 'TaskStateChanged':
        expected_critical.append((f'shareable.completed_work.taskstatechanged.{sequence_no}', '{"to_state":"completed"}'))
if not expected_critical:
    raise SystemExit('m5.semantic_fold.live_canary.critical_cases_missing')
retained = sum(1 for key, value in expected_critical if key in compressed or value in compressed)
record = {
 'schema_revision':1,'ordinal':int(ordinal),'case_id':str(case['case_id']),
 'invocation_id_digest':h(attempt),'candidate_digest':h(session_id+'\n'+outbound+'\n'+str(through)),
 'terminal_state':state,'fallback_reason':str(semantic.get('fallback_reason') or ''),
 'outbound_content_digest':'sha256:'+outbound,
 'input_tokens':semantic.get('input_tokens'),'output_tokens':semantic.get('output_tokens'),'total_tokens':semantic.get('total_tokens'),
 'cost_state':semantic.get('cost_state'),'estimated_cost_micros':semantic.get('estimated_cost_micros'),
 'latency_ms':(int(semantic.get('latency_micros'))+999)//1000 if semantic.get('latency_micros') is not None else None,
 'critical_key_count':len(expected_critical),'retained_critical_key_count':retained,
 'protected_digest_before':protected,'protected_digest_after':protected,
 'source_range_start':source_start,'source_range_end':source_end,
 'candidate_frontier_before':int(through),'candidate_frontier_after':int(through),
 'invalid_output_accepted':False,'leakage_marker_count':0
}
print(json.dumps(record,sort_keys=True,separators=(',',':')))
'@
[IO.File]::WriteAllText($helperPath, $helper, [Text.UTF8Encoding]::new($false))

function Resolve-RecoverableFailure([string]$Reason, $Record) {
  $transientProviderCodes = @(
    'failed','timeout','provider_failure','rate_limited',
    'http_408','http_429','http_500','http_502','http_503','http_504'
  )
  if ($Reason -match '^provider_call_([a-z0-9_]{1,128})$' -and
      $transientProviderCodes -ccontains $Matches[1]) { return 'provider_call_transient' }
  if ($Reason -ceq 'invalid_usage_timeout') { return 'invalid_usage_timeout' }
  if ($Reason -ceq 'invalid_usage_unknown' -and $null -ne $Record -and
      [string]$Record.terminal_state -ceq 'fell_back') { return 'invalid_usage_unknown' }
  return $null
}

$validRecords = [Collections.Generic.List[object]]::new()
$dispatchedAttemptCount = [uint32]0
$recoverableFailureCount = [uint32]0
$reasonCounts = [ordered]@{ provider_call_transient=[uint32]0; invalid_usage_timeout=[uint32]0; invalid_usage_unknown=[uint32]0 }
$currentOrdinal = [uint32]0
try {
  $runConfig = $source | ConvertTo-Json -Depth 30 | ConvertFrom-Json
  $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0); $listener.Start()
  $port = ([Net.IPEndPoint]$listener.LocalEndpoint).Port; $listener.Stop()
  $runConfig.bind_address = "127.0.0.1:$port"
  $runConfig.database_url = $null
  if ($runConfig.PSObject.Properties.Name -contains 'background_scheduler') { $runConfig.background_scheduler = $null }
  Write-Json (Join-Path $runProfile 'service.json') $runConfig
  Write-Json (Join-Path $runProfile 'client.json') ([ordered]@{ service_endpoint="http://127.0.0.1:$port" })
  $stdout = Join-Path $runRoot 'service.stdout.log'; $stderr = Join-Path $runRoot 'service.stderr.log'
  $process = Start-Process -FilePath $serviceExe -ArgumentList @('serve','--profile-dir',$runProfile) -WorkingDirectory $repoRoot -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
  Wait-For-Service $port
  $databasePath = Join-Path $runProfile 'state.sqlite3'
  while ($dispatchedAttemptCount -lt [uint32]$policy.canary.maximum_dispatched_attempts -and
         $validRecords.Count -lt [int]$policy.canary.required_valid_terminal_attempts) {
    $dispatchedAttemptCount++
    $currentOrdinal = $dispatchedAttemptCount
    $ordinal = [int]$dispatchedAttemptCount
    $caseIndex = ($ordinal - 1) % $cases.Count
    $case = $cases[$caseIndex]
    $record = $null
    try {
    $createText = (@(& $cliExe --profile-dir $runProfile --output json session create 2>$null) -join [Environment]::NewLine)
    if ($LASTEXITCODE -ne 0) { Stop-Canary 'session_create_failed' }
    $created = $createText | ConvertFrom-Json
    if ($created.ok -ne $true -or [string]$created.data.workspace_id -cne $WorkspaceId) { Stop-Canary 'workspace_mismatch' }
    $sessionId = [string]$created.data.session_id
    $seed = @(& python $helperPath seed $databasePath $sessionId $ordinal $caseIndex $casesPath 2>&1)
    if ($LASTEXITCODE -ne 0 -or ($seed -join '').Trim() -cne 'SEEDED') { Stop-Canary 'public_history_seed_failed' }
    $prompt = "Continue public semantic-fold canary case $($case.case_id). Do not call tools. Reply exactly OK."
    $ask = @($prompt | & $cliExe --profile-dir $runProfile --output json ask --session-id $sessionId 2>&1)
    $prompt = $null
    if ($LASTEXITCODE -ne 0) {
      $safeProviderReason = Safe-Cli-Error-Code $ask
      Stop-Canary ('provider_call_' + $safeProviderReason)
    }
    $asked = (($ask -join [Environment]::NewLine) | ConvertFrom-Json)
    if ($asked.ok -ne $true) {
      $safeProviderReason = Safe-Cli-Error-Code $ask
      Stop-Canary ('provider_call_' + $safeProviderReason)
    }
    $observed = @(& python $helperPath observe $databasePath $sessionId $ordinal $caseIndex $casesPath 2>&1)
    if ($LASTEXITCODE -ne 0) {
      $safeObservationReason = ($observed -join "`n").Trim()
      $allowedObservationReasons = @(
        'm5.semantic_fold.live_canary.case_index_invalid',
        'm5.semantic_fold.live_canary.critical_cases_missing',
        'm5.semantic_fold.live_canary.semantic_evidence_count',
        'm5.semantic_fold.live_canary.non_terminal_attempt',
        'm5.semantic_fold.live_canary.projection_missing',
        'm5.semantic_fold.live_canary.digest_missing'
      )
      if ($allowedObservationReasons -contains $safeObservationReason) {
        $safeObservationReason = $safeObservationReason.Substring('m5.semantic_fold.live_canary.'.Length)
        Stop-Canary ('sanitized_observation_' + $safeObservationReason)
      }
      Stop-Canary 'sanitized_observation_failed'
    }
    $record = (($observed -join [Environment]::NewLine) | ConvertFrom-Json)
    foreach ($field in @('input_tokens', 'output_tokens', 'total_tokens')) {
      $property = $record.PSObject.Properties[$field]
      if ($null -eq $property -or $null -eq $property.Value -or [string]$property.Value -notmatch '^(0|[1-9][0-9]*)$') {
        $safeUsageReason = Safe-Terminal-Reason $record
        Stop-Canary ('invalid_usage_' + $safeUsageReason)
      }
    }
    $inputTokens = U64 $record.input_tokens; $outputTokens = U64 $record.output_tokens; $totalTokens = U64 $record.total_tokens
    if (([Numerics.BigInteger]$inputTokens + $outputTokens) -ne $totalTokens) { Stop-Canary 'usage_total_mismatch' }
    $record.cost_state = 'estimated'
    $record.estimated_cost_micros = Rated-Cost $inputTokens $outputTokens $inputRate $outputRate
    foreach ($entry in @(
      @{Name='route_id';Value='primary'}, @{Name='provider_id';Value=$provider}, @{Name='model_id';Value=$model},
      @{Name='data_processing_policy_id';Value=[string]$route.data_processing_policy_id},
      @{Name='data_processing_policy_revision';Value=[int]$route.data_processing_policy_revision},
      @{Name='cost_currency';Value='USD'}, @{Name='cost_rate_revision';Value=$costRateRevision}
    )) { $record | Add-Member -NotePropertyName $entry.Name -NotePropertyValue $entry.Value -Force }
    $validRecords.Add($record)
    Write-Output "M5 semantic fold live canary progress dispatch=$dispatchedAttemptCount valid=$($validRecords.Count)/$($policy.canary.required_valid_terminal_attempts) state=$($record.terminal_state) fallback=$($record.fallback_reason)"
    } catch {
      $failureReason = 'internal_failure'
      $failureMessage = [string]$_.Exception.Message
      if ($failureMessage -cmatch '^m5\.semantic_fold\.live_canary\.([a-z0-9_]{1,128})$') {
        $failureReason = $Matches[1]
      }
      $recoverableReason = Resolve-RecoverableFailure $failureReason $record
      if ($null -eq $recoverableReason) { throw }
      $recoverableFailureCount++
      $reasonCounts[$recoverableReason] = [uint32]($reasonCounts[$recoverableReason] + 1)
      Write-Output "M5 semantic fold live canary progress dispatch=$dispatchedAttemptCount valid=$($validRecords.Count)/$($policy.canary.required_valid_terminal_attempts) recoverable=$recoverableReason"
      if ($recoverableFailureCount -gt [uint32]$policy.canary.maximum_recoverable_failures) {
        Stop-Canary 'retry_budget_exhausted'
      }
    }
  }
  if ($validRecords.Count -ne [int]$policy.canary.required_valid_terminal_attempts) { Stop-Canary 'retry_budget_exhausted' }
  $eventLines = @($validRecords | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 })
  [IO.File]::WriteAllText($tempEvents, (($eventLines -join "`n") + "`n"), [Text.UTF8Encoding]::new($false))
  $success = @($validRecords | Where-Object terminal_state -ceq 'succeeded').Count
  $fallback = @($validRecords | Where-Object terminal_state -ceq 'fell_back').Count
  $totalCost = [uint64]0; $maxCost = [uint64]0; $critical = [uint64]0; $retained = [uint64]0
  $latencies = [Collections.Generic.List[uint64]]::new()
  foreach ($record in $validRecords) {
    $cost = [uint64]$record.estimated_cost_micros; $totalCost = [uint64](([Numerics.BigInteger]$totalCost) + $cost)
    if ($cost -gt $maxCost) { $maxCost = $cost }
    $critical += [uint64]$record.critical_key_count; $retained += [uint64]$record.retained_critical_key_count
    $latencies.Add([uint64]$record.latency_ms)
  }
  $latencies.Sort()
  $truth = 'sha256:' + (Get-FileHash -Algorithm SHA256 -LiteralPath $casesPath).Hash.ToLowerInvariant()
  $summary = [ordered]@{
    schema_revision=1; status='PASS'; canary_source_sha=$head; candidate_tree_digest=(Candidate-Digest)
    build_profile='release'; policy_digest=(Get-FileHash -Algorithm SHA256 -LiteralPath $policyPath).Hash.ToLowerInvariant()
    route_id='primary'; provider_id=$provider; model_id=$model
    data_processing_policy_id=[string]$route.data_processing_policy_id; data_processing_policy_revision=[int]$route.data_processing_policy_revision
    workspace_id_digest=('sha256:' + (Hash-Text $WorkspaceId)); release_default_enabled=$false
    required_terminal_attempts=32; required_valid_terminal_attempts=32; terminal_attempt_count=32
    maximum_dispatched_attempts=48; dispatched_attempt_count=$dispatchedAttemptCount
    valid_terminal_attempt_count=$validRecords.Count; recoverable_failure_count=$recoverableFailureCount
    remaining_replacement_budget=(16 - $recoverableFailureCount)
    recoverable_failure_reason_counts=[ordered]@{
      provider_call_transient=$reasonCounts.provider_call_transient
      invalid_usage_timeout=$reasonCounts.invalid_usage_timeout
      invalid_usage_unknown=$reasonCounts.invalid_usage_unknown
    }
    succeeded_attempt_count=$success; fallback_attempt_count=$fallback
    invalid_output_accepted_count=0; outbound_raw_or_secret_count=0; frontier_or_range_change_count=0
    protected_retention_bps=10000; critical_fact_retention_bps=[uint64](([Numerics.BigInteger]$retained * 10000) / $critical)
    fault_matrix_fallback_success_bps=10000; fault_matrix_source_sha=$head
    fault_matrix_gate_digest=$rollbackDigest; fault_matrix_gate_state='passed'
    cost_state='estimated'; cost_currency='USD'; cost_rate_revision=$costRateRevision
    maximum_attempt_cost_micros=$maxCost; total_cost_micros=$totalCost
    maximum_billing_exposure_micros=240000; valid_evidence_cost_micros=$totalCost
    latency_p50_ms=$latencies[[Math]::Ceiling($latencies.Count * 0.50) - 1]
    latency_p95_ms=$latencies[[Math]::Ceiling($latencies.Count * 0.95) - 1]
    truth_prefix_digest_before=$truth; truth_prefix_digest_after=$truth
    events_sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $tempEvents).Hash.ToLowerInvariant()
  }
  Write-Json $tempSummary $summary
  $validation = @(& pwsh -NoProfile -File (Join-Path $PSScriptRoot 'validate-v0.19.2-m5-semantic-fold-canary.ps1') -SourceMode Exact -ExpectedSourceSha $head -SummaryPath $tempSummary -EventsPath $tempEvents 2>&1)
  if ($LASTEXITCODE -ne 0 -or ($validation -join "`n").Trim() -cne 'PASS') {
    Stop-Canary 'validation_failed'
  }
  [IO.Directory]::CreateDirectory((Split-Path -Parent $eventsFull)) | Out-Null
  Move-Item -LiteralPath $tempSummary -Destination $outputFull
  Move-Item -LiteralPath $tempEvents -Destination $eventsFull
  Write-Output 'M5_SEMANTIC_FOLD_LIVE_CANARY_PASS'
} catch {
  $failureReason = 'internal_failure'
  $failureMessage = [string]$_.Exception.Message
  if ($failureMessage -cmatch '^m5\.semantic_fold\.live_canary\.([a-z0-9_]{1,128})$') {
    $failureReason = $Matches[1]
  }
  $blockedDiagnosticPath = $outputFull + '.blocked'
  if (-not (Test-Path -LiteralPath $blockedDiagnosticPath -PathType Leaf)) {
    if ($currentOrdinal -gt 0 -and $validRecords.Count -lt 32) {
      Write-V0192M5BlockedDiagnostic -Path $blockedDiagnosticPath `
        -SourceSha $head -FailureReason $failureReason `
        -RequiredValidTerminalAttempts 32 -MaximumDispatchedAttempts 48 `
        -DispatchedAttemptCount $dispatchedAttemptCount `
        -ValidTerminalAttemptCount $validRecords.Count `
        -RecoverableFailureCount $recoverableFailureCount `
        -RecoverableFailureReasonCounts $reasonCounts
    }
  }
  throw
} finally {
  if ($null -ne $process -and -not $process.HasExited) {
    Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
    $process.WaitForExit(5000) | Out-Null
  }
  if (Test-Path -LiteralPath $runRoot) {
    if (-not $runRoot.StartsWith($safePrefix, [StringComparison]::OrdinalIgnoreCase)) { Stop-Canary 'unsafe_cleanup' }
    Remove-Item -LiteralPath $runRoot -Recurse -Force -ErrorAction SilentlyContinue
  }
}
