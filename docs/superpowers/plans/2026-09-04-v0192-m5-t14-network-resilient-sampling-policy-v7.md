# v0.19.2 M5-T14 Network-resilient Sampling Policy-v7 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Qualify the fixed DeepSeek semantic-fold route from 32 valid records while allowing at most 16 bounded network/provider replacements in one 48-dispatch policy-v7 batch.

**Architecture:** Keep production semantic behavior and its one-attempt-per-invocation invariant unchanged. Extend only the qualification fixture, runner, validator and sanitized diagnostic contract: the runner collects valid records sequentially, discards recoverable failed dispatches, and either emits an exact 32-event PASS pair or one no-partial-events BLOCKED document. Validator recomputes every counter, histogram, cost and latency value from canonical evidence.

**Tech Stack:** Rust policy contract and fixture characterization; PowerShell 7 runner/validator/negative gates; JSON/JSONL UTF-8 no-BOM LF artifacts; Cargo focused tests; Git attributes and clean-checkout validation.

## Global Constraints

- `required_valid_terminal_attempts=32`, `maximum_dispatched_attempts=48`, `maximum_recoverable_failures=16`.
- Runtime timeout remains `45000 ms`; preflight remains exactly three sequential requests, each `<=12000 ms`; formal P50/P95 remain `8000/18000 ms`.
- A semantic invocation has exactly one attempt. A replacement is a new isolated canary session, never an invocation retry.
- Only `provider_call_<bounded-code>`, `invalid_usage_timeout`, and fallback-only `invalid_usage_unknown` are recoverable. Every other failure stops immediately.
- Each dispatched attempt has at most `5000` microdollars exposure. The fixed batch billing-exposure cap is `240000` microdollars; 32 valid-record evidence cost is at most `160000` microdollars.
- PASS artifacts contain exactly 32 valid records and no failed-dispatch record. BLOCKED artifacts contain no partial events, raw Provider material, prompt, response, header, credential, runtime event or arbitrary exception text.
- Every qualification input change invalidates previous samples. Build a clean source and obtain fresh explicit Provider-cost authorization before any new 0/3 plus at-most-48 live batch.
- Do not run full package suites, `cargo test --workspace`, workspace Clippy or serialized workspace regression; those remain M6 work.

## File Structure

- `crates/zen-agent-domain/src/semantic_fold.rs` remains unchanged: it continues to own the production `45000 ms` timeout and one-attempt-per-invocation invariant, but does not own qualification-batch sampling policy.
- `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json` is the policy-v7 fixture bound into every qualification digest.
- `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs` locks Rust and fixture policy parity.
- `scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1` owns fixed-field, canonical blocked-diagnostic serialization.
- `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1` owns sequential dispatch, strict reason classification, replacement accounting and artifact production.
- `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1` owns PASS artifact verification; it rejects v6 and mixed artifact shapes.
- `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1` creates only synthetic safe fixtures and proves rejection/invariants without credentials or Provider calls.
- `.gitattributes`, `docs/plans/v0.19.2/*M5*`, `docs/quality/test-coverage-matrix.md`, and this plan freeze bytes, policy and handoff state.

---

### Task 1: Freeze the policy-v7 tuple with a RED/GREEN contract

**Files:**
- Modify: `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json`
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs`

**Interfaces:**
- Consumes: existing `SemanticFoldPolicy::v0192_canary()` for production timeout/one-attempt assertions and the qualification fixture's `canary` member.
- Produces: fixture-only fields `required_valid_terminal_attempts`, `maximum_dispatched_attempts`, `maximum_recoverable_failures`, `maximum_billing_exposure_micros`, and `maximum_valid_evidence_cost_micros`, all serialized as unsigned integers.

- [x] **Step 1: Add failing fixture and Rust parity expectations**

  Add these fields to the characterization fixture mirror and exact assertions:

  ```rust
  assert_eq!(policy.canary.required_valid_terminal_attempts, 32);
  assert_eq!(policy.canary.maximum_dispatched_attempts, 48);
  assert_eq!(policy.canary.maximum_recoverable_failures, 16);
  assert_eq!(policy.canary.maximum_billing_exposure_micros, 240_000);
  assert_eq!(policy.canary.maximum_valid_evidence_cost_micros, 160_000);
  assert_eq!(
      policy.canary.maximum_billing_exposure_micros,
      u64::from(policy.canary.maximum_dispatched_attempts)
          * policy.canary.maximum_estimated_cost_micros_per_attempt,
  );
  ```

- [x] **Step 2: Run the RED contract**

  Run:

  ```powershell
  cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
  ```

  Expected: compile failure or assertion failure because policy-v7 fields do not exist or do not match.

- [x] **Step 3: Add the minimal policy and fixture fields**

  In the JSON fixture, retain `required_terminal_attempts: 32` only as the
  compatibility alias for the number of valid event records, and add the five
  new fields under `canary` with the same values. Keep `timeout_ms=45000`, P50,
  P95, per-attempt cost and release default unchanged.

- [x] **Step 4: Run GREEN and compatibility gates**

  Run:

  ```powershell
  cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
  cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke one_hundred_alternating_faults_open_breaker_without_retry_amplification -- --exact
  ```

  Expected: both pass; the endurance test continues to prove one attempt per semantic invocation.

- [x] **Step 5: Commit the frozen policy surface**

  ```powershell
  git add -- crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs
  git commit -m "test(v0.19.2): freeze resilient canary policy"
  ```

### Task 2: Upgrade the blocked diagnostic to bounded batch accounting

**Files:**
- Modify: `scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`
- Modify: `.gitattributes`

**Interfaces:**
- Consumes: source SHA, safe final reason, `DispatchedAttemptCount`, `ValidTerminalAttemptCount`, `RecoverableFailureCount`, fixed reason histogram, and policy limits.
- Produces: `Write-V0192M5BlockedDiagnostic` with schema revision `2`, exact fixed fields and LF/no-BOM bytes.

- [x] **Step 1: Add RED diagnostic-contract cases to the negative script**

  Replace the v6 helper call with a v7 fixture that expects exactly:

  ```powershell
  @(
    'canary_source_sha','dispatched_attempt_count','failure_reason',
    'maximum_dispatched_attempts','partial_events_persisted',
    'recoverable_failure_count','recoverable_failure_reason_counts',
    'required_valid_terminal_attempts','schema_revision','status',
    'valid_terminal_attempt_count'
  ) | Sort-Object
  ```

  Assert `schema_revision=2`, `status='BLOCKED'`, `32/48/16` reconciliation,
  empty-or-enumerated safe histogram, no CR, no BOM, and that unsafe text such
  as `Bearer secret` cannot be supplied as a reason or histogram key.

- [x] **Step 2: Run RED**

  ```powershell
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  ```

  Expected: failure stating that the v7 blocked diagnostic contract is absent.

- [x] **Step 3: Implement strict schema-revision-2 writer**

  Give the helper this shape:

  ```powershell
  function Write-V0192M5BlockedDiagnostic {
    param(
      [string]$Path, [string]$SourceSha, [string]$FailureReason,
      [uint32]$RequiredValidTerminalAttempts, [uint32]$MaximumDispatchedAttempts,
      [uint32]$DispatchedAttemptCount, [uint32]$ValidTerminalAttemptCount,
      [uint32]$RecoverableFailureCount, [hashtable]$RecoverableFailureReasonCounts
    )
    # Reject unless 32/48 bounds and dispatched=valid+recoverable reconcile.
    # Reject histogram keys outside the exact recoverable-code set and count-sum mismatch.
    # Write only the eleven ordered fields listed in Step 1 with UTF-8 no-BOM/LF.
  }
  ```

  Define the only helper-level histogram keys as `provider_call_transient`,
  `invalid_usage_timeout`, and `invalid_usage_unknown`; runner-specific bounded
  provider codes map to `provider_call_transient` before this boundary.

- [x] **Step 4: Run GREEN and byte/attribute checks**

  ```powershell
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  git check-attr eol -- scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1
  ```

  Expected: negative script prints `M5_SEMANTIC_FOLD_CANARY_NEGATIVE_PASS`; attribute ends in `eol: lf`.

- [x] **Step 5: Commit the diagnostic boundary**

  ```powershell
  git add -- scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1 scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1 .gitattributes
  git commit -m "test(v0.19.2): bound resilient canary diagnostics"
  ```

### Task 3: Collect valid records with bounded replacement dispatches

**Files:**
- Modify: `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`

**Interfaces:**
- Consumes: v7 fixture limits and `Write-V0192M5BlockedDiagnostic` from Task 2.
- Produces: exactly 32 sanitized valid records or one v7 blocked diagnostic; no production code change.

- [x] **Step 1: Add RED source-contract assertions**

  In the negative script, require all of these runner fragments before invoking
  synthetic validator cases:

  ```powershell
  '$validRecords = [Collections.Generic.List[object]]::new()'
  'while ($dispatchedAttemptCount -lt [uint32]$policy.canary.maximum_dispatched_attempts'
  '$validRecords.Count -lt [int]$policy.canary.required_valid_terminal_attempts'
  'Resolve-RecoverableFailure'
  "Stop-Canary 'retry_budget_exhausted'"
  '-DispatchedAttemptCount $dispatchedAttemptCount'
  '-ValidTerminalAttemptCount $validRecords.Count'
  ```

  Also assert the old `for ($ordinal = 1; $ordinal -le ...required_terminal_attempts` loop and old `records.Count -ne 32` terminal gate are absent.

- [x] **Step 2: Run RED**

  ```powershell
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  ```

  Expected: failure identifying missing bounded-replacement runner integration.

- [x] **Step 3: Implement reason classification and sequential collection**

  Add this bounded classifier before the main loop:

  ```powershell
  function Resolve-RecoverableFailure([string]$Reason, $Record) {
    $transientProviderCodes = @(
      'failed','timeout','provider_failure','rate_limited',
      'http_408','http_429','http_500','http_502','http_503','http_504'
    )
    if ($Reason -match '^provider_call_([a-z0-9_]{1,128})$' -and
        $transientProviderCodes -ccontains $Matches[1]) { return 'provider_call_transient' }
    if ($Reason -ceq 'invalid_usage_timeout') { return 'invalid_usage_timeout' }
    if ($Reason -ceq 'invalid_usage_unknown' -and [string]$Record.terminal_state -ceq 'fell_back') {
      return 'invalid_usage_unknown'
    }
    return $null
  }
  ```

  Replace the ordinal `for` loop with a `while` loop bounded by both valid count
  and dispatch count. Increment `dispatchedAttemptCount` before creating each
  isolated session. On a recoverable failure, increment only its fixed histogram
  and continue. On any other failure, call `Stop-Canary` immediately. Never add
  a failed record to `$validRecords`. After the loop, stop with
  `retry_budget_exhausted` if valid count is not 32. Preserve the existing
  session creation, typed seed, no-tools prompt, observation and record-level
  checks for every dispatch.

- [x] **Step 4: Emit v7 PASS summary only from valid records**

  Build events from `$validRecords`; all existing success/fallback, retention,
  range, per-record cost, P50/P95 and event digest calculations iterate only
  that list. Add ordered summary fields:

  ```powershell
  required_valid_terminal_attempts=32
  maximum_dispatched_attempts=48
  dispatched_attempt_count=$dispatchedAttemptCount
  valid_terminal_attempt_count=$validRecords.Count
  recoverable_failure_count=$recoverableFailureCount
  remaining_replacement_budget=(16 - $recoverableFailureCount)
  recoverable_failure_reason_counts=[ordered]@{
    provider_call_transient=$reasonCounts.provider_call_transient
    invalid_usage_timeout=$reasonCounts.invalid_usage_timeout
    invalid_usage_unknown=$reasonCounts.invalid_usage_unknown
  }
  maximum_billing_exposure_micros=240000
  valid_evidence_cost_micros=$totalCost
  ```

  Keep `terminal_attempt_count=32` as the event count compatibility field, and
  set `total_cost_micros` to `$totalCost`; neither may include failed dispatches.

- [x] **Step 5: Run no-cost runner boundary gates**

  ```powershell
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
  ```

  Expected: both pass. The rollback gate still proves semantic calls are disabled offline and does not make Provider calls.

- [x] **Step 6: Commit runner behavior**

  ```powershell
  git add -- scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  git commit -m "feat(v0.19.2): bound resilient canary replacements"
  ```

### Task 4: Validate v7 PASS artifacts and reject mixed or over-budget evidence

**Files:**
- Modify: `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`

**Interfaces:**
- Consumes: Task 1 policy fixture and Task 3 summary/event fields.
- Produces: `PASS` only for exact v7 artifacts; otherwise `BLOCKED` with no raw content.

- [x] **Step 1: Add RED synthetic cases**

  Extend `New-Summary` to produce the v7 field set and add these cases to
  `Expect-Blocked`:

  ```powershell
  @{ Label='v6_shape'; Mutation={ param($e,$s) $s.PSObject.Properties.Remove('valid_terminal_attempt_count') } }
  @{ Label='counter_mismatch'; Mutation={ param($e,$s) $s.dispatched_attempt_count=33; $s.recoverable_failure_count=0 } }
  @{ Label='histogram_mismatch'; Mutation={ param($e,$s) $s.recoverable_failure_reason_counts.invalid_usage_timeout=2 } }
  @{ Label='exposure_over'; Mutation={ param($e,$s) $s.maximum_billing_exposure_micros=240001 } }
  @{ Label='partial_event'; Mutation={ param($e,$s) $e.Add((New-Event 33)) } }
  ```

  Also add one positive synthetic fixture with 32 events, 33 dispatched attempts
  and exactly one `invalid_usage_timeout` histogram count; its computed P50/P95
  and cost must remain those of 32 events.

- [x] **Step 2: Run RED**

  ```powershell
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  ```

  Expected: the positive replacement fixture is blocked or at least one tampered fixture passes because validator still accepts v6 structure.

- [x] **Step 3: Implement exact v7 validation**

  Change `$summaryFields` to include the Task 3 fields and reject any other
  field. Read policy values through `U64`, then enforce:

  ```powershell
  if ((U64 $summary.valid_terminal_attempt_count) -ne 32 -or
      (U64 $summary.dispatched_attempt_count) -gt 48 -or
      (U64 $summary.recoverable_failure_count) -gt 16 -or
      (U64 $summary.dispatched_attempt_count) -ne
        ((U64 $summary.valid_terminal_attempt_count) + (U64 $summary.recoverable_failure_count))) {
    throw 'replacement counters'
  }
  ```

  Validate exactly the three histogram keys, checked decimal values and their
  sum. Require `remaining_replacement_budget = 16 - recoverable`,
  `maximum_billing_exposure_micros=240000`,
  `valid_evidence_cost_micros=total_cost_micros`, and the latter at most
  `160000`. Continue requiring exactly 32 event lines; calculate quality and
  latency only from those lines.

- [x] **Step 4: Run GREEN, byte and clean-checkout synthetic gates**

  ```powershell
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
  git diff --check
  ```

  Expected: negative and rollback scripts print their PASS sentinels; diff check is silent.

- [x] **Step 5: Commit validator closure**

  ```powershell
  git add -- scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  git commit -m "test(v0.19.2): validate resilient canary evidence"
  ```

### Task 5: Bind v7 source, documentation and no-cost qualification gates

**Files:**
- Modify: `.gitattributes`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Modify: `docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`
- Modify: `docs/quality/test-coverage-matrix.md`
- Modify: `docs/superpowers/plans/2026-09-04-v0192-m5-t14-network-resilient-sampling-policy-v7.md`

**Interfaces:**
- Consumes: source commits from Tasks 1–4 and their candidate-digest list.
- Produces: one clean, no-cost-qualified v7 source SHA and an exact authorization request for 0/3 plus at-most-48 dispatches.

- [x] **Step 1: Add v7 source-binding expectations to the negative script**

  Require candidate digest inclusion and LF attributes for fixture, runner,
  validator, diagnostic helper and rollback script. Require literal v7 tuple
  fragments (`32`, `48`, `16`, `240000`, `160000`) in policy checks and require
  no production/config `release_default_enabled=true` match.

- [x] **Step 2: Run the focused no-cost matrix**

  ```powershell
  cargo build --release -p zen-agent-service -p zen-agent-cli
  cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
  cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke one_hundred_alternating_faults_open_breaker_without_retry_amplification -- --exact
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
  pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
  git diff --check
  ```

  Expected: build and every focused gate pass; this step makes no Provider request.

- [x] **Step 3: Record policy v7 in all M5 documents**

  Add an active-policy-v7 section stating exactly: v6’s 15/16 result remains
  historical and invalid; v7 collects 32 valid records from at most 48 sequential
  dispatches; all failures outside the enumerated recoverable set stop directly;
  failed dispatches do not enter evidence/statistics; exposure is 240000
  microdollars; T15 remains conditional on a clean publishable v7 pair.

- [x] **Step 4: Commit and freeze the authorization source**

  ```powershell
  git add -- .gitattributes docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/quality/test-coverage-matrix.md docs/superpowers/plans/2026-09-04-v0192-m5-t14-network-resilient-sampling-policy-v7.md
  git commit -m "docs(v0.19.2): freeze resilient t14 policy v7"
  git status --short
  ```

  Expected: clean worktree. Report the exact 40-character SHA and request one
  explicit authorization for a fresh 0/3 plus one at-most-48-dispatch batch;
  do not run either before authorization.

  Result: source `7ba6c3d4572a9dd3e632c805b18c653a606833ec` was frozen,
  all no-cost gates passed, and the user explicitly authorized exactly one
  fresh 0/3 plus one conditional at-most-48-dispatch batch.

### Task 6: Conditional authorized v7 live execution and T15 handoff

**Files:**
- Create then delete: `target/v0.19.2-m5/preflight-deepseek-v7.mjs`
- Create on PASS: `target/v0.19.2-m5/deepseek-v7-$sourceSha/{summary.json,events.jsonl}`
- Create on BLOCKED only: `target/v0.19.2-m5/deepseek-v7-$sourceSha/summary.json.blocked`
- Replace only after exact-source PASS: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-{summary.json,events.jsonl}`

**Interfaces:**
- Consumes: Task 5 frozen SHA and a new explicit Provider-cost authorization.
- Produces: exactly one v7 batch outcome; then either publishable evidence/T15 or documented BLOCKED state.

- [x] **Step 1: Run exactly one fresh public-only 0/3 preflight after authorization**

  Create the temporary Node/OpenSSL script from the prior v6 public synthetic
  contract, changing only its PASS sentinel to `M5_DEEPSEEK_V7_PREFLIGHT_PASS`.
  Preserve exact model/catalog check, `30s` transport timeout, strict schema,
  marker/plain-text shape, complete usage arithmetic, `5000` per-request cost
  and `12000 ms` latency. Execute it once and delete it in `finally`.

  Expected: exactly three passing requests. Any failure terminates Task 6 with
  no formal batch and no retry of preflight.

  Result: PASS at `2001/2393/4149 ms`, with complete usage totals
  `412/517/690`, estimated costs `82/111/160` microdollars and exact-model
  count `1`. The temporary script was deleted in `finally`.

- [x] **Step 2: Run one sequential at-most-48-dispatch batch**

  ```powershell
  $sourceSha = (git rev-parse HEAD).Trim()
  if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
  $env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
  $runRoot = "target/v0.19.2-m5/deepseek-v7-$sourceSha"
  pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 `
    -ProfileDir target/v0.19.2-m5/profile -WorkspaceId default `
    -ExpectedSourceSha $sourceSha -OutputPath "$runRoot/summary.json" `
    -EventsPath "$runRoot/events.jsonl"
  ```

  Expected PASS: 32 valid events, dispatch count 32–48 and all v7 summary
  counters reconcile. Expected BLOCKED: no normal artifacts and only v7 blocked
  diagnostic. Do not start another batch in either case.

  Result: the sole formal batch passed after exactly 32 dispatches with 32 valid
  successes and zero recoverable failures. P50/P95 were `4550/10097 ms` and
  valid/total cost was `5431/5431` microdollars. No second batch was started.

- [x] **Step 3: Publish only an exact-source v7 PASS pair**

  ```powershell
  pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode Exact -ExpectedSourceSha $sourceSha -SummaryPath "$runRoot/summary.json" -EventsPath "$runRoot/events.jsonl"
  Copy-Item -LiteralPath "$runRoot/summary.json" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json
  Copy-Item -LiteralPath "$runRoot/events.jsonl" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
  ```

  Then validate committed evidence in the main checkout and a safe temporary
  clean local clone before running the existing exact 36-command T15 focused
  matrix. Do not run full/package/workspace/Clippy/serialized gates.

  Result: the canonical pair was committed by
  `2a43abf1e7701c0d60bfdfdf02aa0b04f21dbaa2`; committed-evidence validation
  passed in the main checkout and a clean local clone. T15 then passed all 36
  Cargo targets (`177` tests), four scripts and nine package format checks.

- [x] **Step 4: Record the proven terminal state and commit**

  On PASS after T15, record `M5 = PASS (M5 development milestone only)` while
  retaining technical qualification BLOCKED, NOT_RECERTIFIED and
  `release_ready=false`. On BLOCKED, record only safe reason/counters and state
  that no evidence/T15 occurred. In either case, commit only the observed docs
  and verify `git status --short` is empty.

## Plan Self-review

- Spec coverage: Tasks 1–5 implement every fixed tuple, bounded classification,
  diagnostic, event/summary, validator, cost and no-cost-gate requirement; Task
  6 is explicitly authorization-gated and handles only one policy-v7 batch.
- Placeholder scan: no TBD/TODO or implicit implementation steps remain; every
  behavioral change names its file, interface, test command and expected result.
- Type consistency: all tasks use the same 32/48/16 counters and the exact
  `Write-V0192M5BlockedDiagnostic`, `Resolve-RecoverableFailure`, summary and
  histogram names defined above.
