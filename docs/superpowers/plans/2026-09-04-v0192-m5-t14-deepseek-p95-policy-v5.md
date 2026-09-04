# v0.19.2 M5-T14 DeepSeek P95 Policy-v5 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Qualify `deepseek-ai/DeepSeek-V4-Flash` under policy v5 by changing only the formal-canary P95 maximum from `15000 ms` to `18000 ms`, then close T15 if and only if a completely fresh canonical batch passes.

**Architecture:** The frozen JSON policy remains the validator's single latency source. Rust characterization and the PowerShell negative gate lock the exact `30000/8000/18000` tuple, while preflight remains independently capped at `12000 ms`. The source commit, ignored live output, published LF evidence, committed-byte validation and focused T15 closure form a fail-closed chain.

**Tech Stack:** Rust 1.91.1, Cargo, PowerShell 7, Node.js fetch/OpenSSL TLS, JSON/JSONL, Git.

## Global Constraints

- Work sequentially on `master`; do not use subagents or a feature worktree.
- Change only formal `maximum_p95_latency_ms`: `15000` -> `18000`.
- Keep runtime timeout `30000 ms`, P50 `8000 ms`, preflight `3 x <=12000 ms`, and exactly `32` formal terminals.
- Keep per-attempt/total cost limits `5000/160000` microdollars and rates `130000/280000` microdollars per million input/output tokens.
- Keep usage completeness, `10000/10000 bps` retention, zero leakage/invalid-output/range drift, rollback binding, canonical LF and release default `false` unchanged.
- The operator authorized one new paid 0/3 and, only if it passes, one new 0/32. Never resume, replace, trim, combine, append or automatically rerun samples.
- Run only changed-core and exact T15 focused tests in M5. Defer full/package/workspace regression, workspace Clippy, serialized recertification and release decision to M6.

## File Map

- `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json`: frozen qualification values consumed by validator and tests.
- `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs`: Rust characterization of the exact policy tuple.
- `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`: policy guard, EOL contract and fail-closed mutation matrix.
- `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1`: unchanged formal runner that emits canonical LF evidence.
- `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1`: unchanged exact/committed evidence validator.
- `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`: active route/SLO decision history.
- `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`: M5 execution state.
- `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-{summary.json,events.jsonl}`: replace only after exact-source PASS.
- `docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md`: T14/T15 result and M6 deferral.
- `docs/quality/test-coverage-matrix.md`: milestone coverage/status row.

---

### Task 1: Lock Policy-v5 With RED/GREEN Tests

**Files:**
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs:89`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1:14-20,223`
- Modify: `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json:23`

**Interfaces:**
- Consumes: policy-v5 design commit `482e242b`.
- Produces: exact `30000/8000/18000` contract and a mutation that exceeds the new P95 boundary.

- [x] **Step 1: Change only the test expectations**

In Rust, replace the P95 assertion with:

```rust
assert_eq!(policy.canary.maximum_p95_latency_ms, 18_000);
```

In the negative gate, replace the frozen tuple guard and P95 mutation with:

```powershell
if ([uint64]$frozenPolicy.timeout_ms -ne 30000 -or
    [uint64]$frozenPolicy.canary.required_terminal_attempts -ne 32 -or
    [uint64]$frozenPolicy.canary.maximum_p50_latency_ms -ne 8000 -or
    [uint64]$frozenPolicy.canary.maximum_p95_latency_ms -ne 18000) {
  throw 'qualification policy v5 drift'
}
```

```powershell
Expect-Blocked 'p95 overflow' { param($e,$s) 0..30 | ForEach-Object { $e[$_].latency_ms = 18001 } }
```

- [x] **Step 2: Run both tests and verify RED**

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: Rust reports actual `15000` versus expected `18000`; PowerShell stops with `qualification policy v5 drift`.

- [x] **Step 3: Make the minimal fixture change**

```json
"maximum_p95_latency_ms": 18000,
```

- [x] **Step 4: Verify GREEN and unchanged invariants**

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
```

Expected: one Rust test passes; scripts print `M5_SEMANTIC_FOLD_CANARY_NEGATIVE_PASS` and `M5_SEMANTIC_FOLD_ROLLBACK_PASS`; diff check exits 0.

---

### Task 2: Record Policy v5 And Freeze Its Source

**Files:**
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`
- Modify: `docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md`

**Interfaces:**
- Consumes: Task 1's green policy tuple.
- Produces: one clean source SHA to which all new Provider observations bind.

- [x] **Step 1: Add the active decision without rewriting history**

Record these exact facts in each applicable status document:

```text
policy v5 changes only formal maximum_p95_latency_ms from 15000 to 18000
preflight remains exactly 3 requests with each request <= 12000 ms
formal canary remains exactly 32 terminal observations
policy-v4 batch remains invalid at P95 15047 ms > 15000 ms
no earlier observation is reusable
```

- [x] **Step 2: Scan the active contract**

```powershell
rg -n "policy v5|18000|preflight.*12000|maximum_p95_latency_ms|15047" crates/zen-agent-app/tests scripts docs/plans/v0.19.2 docs/superpowers
rg -n "[T]BD|[T]ODO|[F]IXME|[P]LACEHOLDER" docs/plans/v0.19.2 docs/superpowers/specs/2026-09-04-v0192-m5-t14-deepseek-p95-policy-v5-design.md
git diff --check
```

Expected: active v5 statements agree; the placeholder scan has no new match; historical v3/v4 observations remain explicitly historical.

- [x] **Step 3: Commit and freeze the source**

```powershell
git add -- crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1 docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md
git commit -m "test(v0.19.2): rebaseline deepseek p95 policy v5"
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
```

Expected: clean `master` and a 40-character source SHA.

---

### Task 3: Run No-cost Gates And One Authorized Live Batch

**Files:**
- Read: `target/v0.19.2-m5/profile/service.json` (ignored)
- Read: `target/v0.19.2-m5/profile/semantic-fold-cost-rate.json` (ignored)
- Create then delete: `target/v0.19.2-m5/preflight-deepseek-v5.mjs` (ignored)
- Create on formal success: `target/v0.19.2-m5/deepseek-v5-<source-sha>/summary.json` (ignored)
- Create on formal success: `target/v0.19.2-m5/deepseek-v5-<source-sha>/events.jsonl` (ignored)

**Interfaces:**
- Consumes: Task 2 clean source SHA and the one-batch Provider authorization.
- Produces: either an exact-source validated canonical pair or one fail-closed diagnostic batch.

- [x] **Step 1: Build and run all no-cost prerequisites**

```powershell
cargo build --release -p zen-agent-service -p zen-agent-cli
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
```

Expected: build and both gates pass on the exact clean source.

- [x] **Step 2: Validate profile and credential without printing either**

```powershell
$service = Get-Content -Raw target/v0.19.2-m5/profile/service.json | ConvertFrom-Json
$rate = Get-Content -Raw target/v0.19.2-m5/profile/semantic-fold-cost-rate.json | ConvertFrom-Json
if ([string]$service.chat_model.provider -cne 'openai-compatible' -or
    [string]$service.chat_model.model -cne 'deepseek-ai/DeepSeek-V4-Flash' -or
    [string]$service.semantic_fold.routes[0].provider -cne 'openai-compatible' -or
    [string]$service.semantic_fold.routes[0].model -cne 'deepseek-ai/DeepSeek-V4-Flash' -or
    [string]$service.semantic_fold.workspace_allowlist[0] -cne 'default' -or
    [string]$rate.provider_id -cne 'openai-compatible' -or
    [string]$rate.model_id -cne 'deepseek-ai/DeepSeek-V4-Flash' -or
    [uint64]$rate.input_cost_micros_per_million_tokens -ne 130000 -or
    [uint64]$rate.output_cost_micros_per_million_tokens -ne 280000) {
  throw 'm5.semantic_fold.deepseek_v5.profile_mismatch'
}
if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable('SILICONFLOW_API_KEY','Process'))) {
  throw 'm5.semantic_fold.deepseek_v5.credential_missing'
}
```

Expected: exit 0 without emitting profile or credential contents.

- [x] **Step 3: Create and execute the exact preflight from Appendix A**

Write Appendix A verbatim to `target/v0.19.2-m5/preflight-deepseek-v5.mjs`, then run:

```powershell
try {
  node target/v0.19.2-m5/preflight-deepseek-v5.mjs
} finally {
  Remove-Item -LiteralPath target/v0.19.2-m5/preflight-deepseek-v5.mjs -Force -ErrorAction SilentlyContinue
}
```

Expected: exact model count 1, three ordinals each `<=12000 ms`, complete usage/cost, and `M5_DEEPSEEK_V5_PREFLIGHT_PASS`. Stop if any request fails.

- [x] **Step 4: Run exactly one fresh source-bound 0/32 — fail-closed at terminal 18**

```powershell
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
$env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
$runRoot = "target/v0.19.2-m5/deepseek-v5-$sourceSha"
pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 `
  -ProfileDir target/v0.19.2-m5/profile `
  -WorkspaceId default `
  -ExpectedSourceSha $sourceSha `
  -OutputPath "$runRoot/summary.json" `
  -EventsPath "$runRoot/events.jsonl"
```

Expected: exactly 32 terminal observations and `M5_SEMANTIC_FOLD_LIVE_CANARY_PASS`. On any failure, preserve only ignored diagnostics, document the actual result, and stop without rerun.

Actual: terminals 1-17 were `succeeded`; terminal 18 timed out at the unchanged
`30000 ms` deadline and had no usage, so the runner stopped with
`m5.semantic_fold.live_canary.invalid_usage_timeout`. No automatic rerun occurred.
Because the failure was mid-loop, the runner's current cleanup removed temporary
state before a `.blocked` pair could be materialized.

- [ ] **Step 5: Revalidate exact source, canonical bytes and rollback**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode Exact -ExpectedSourceSha $sourceSha -SummaryPath "$runRoot/summary.json" -EventsPath "$runRoot/events.jsonl"
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
$summaryBytes = [IO.File]::ReadAllBytes((Resolve-Path "$runRoot/summary.json"))
$eventsBytes = [IO.File]::ReadAllBytes((Resolve-Path "$runRoot/events.jsonl"))
if ($summaryBytes -contains 13 -or $eventsBytes -contains 13) { throw 'noncanonical_cr' }
```

Expected: validator `PASS`, rollback PASS, and no CR bytes.

---

### Task 4: Publish And Prove Committed Evidence

**Files:**
- Modify: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json`
- Modify: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl`

**Interfaces:**
- Consumes: Task 3 exact-source PASS pair only.
- Produces: one evidence-only commit reproducible from committed LF bytes.

- [ ] **Step 1: Replace only the allowlisted pair**

```powershell
Copy-Item -LiteralPath "$runRoot/summary.json" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json
Copy-Item -LiteralPath "$runRoot/events.jsonl" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
```

- [ ] **Step 2: Validate and scan before commit**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
rg -n "(?i)(authorization\s*:|bearer\s+|api[_-]?key\s*[:=]|cookie\s*:|set-cookie\s*:|begin private key|prompt_text|raw_prompt|raw_summary|raw_response)" docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git diff --check
git status --short
```

Expected: validator `PASS`; `rg` exits 1 with no match; only the two evidence files are modified.

- [ ] **Step 3: Commit the evidence**

```powershell
git add -- docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git commit -m "test(v0.19.2): qualify deepseek policy v5"
```

- [ ] **Step 4: Validate committed bytes and a clean local clone**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
$clonePath = [IO.Path]::GetFullPath('target/v0.19.2-m5/policy-v5-clean-clone')
if (-not $clonePath.StartsWith([IO.Path]::GetFullPath('target/v0.19.2-m5') + [IO.Path]::DirectorySeparatorChar)) { throw 'unsafe_clone_path' }
git clone --no-local . $clonePath
try {
  pwsh -NoProfile -File "$clonePath/scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1" -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha -SummaryPath "$clonePath/docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json" -EventsPath "$clonePath/docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl"
} finally {
  Remove-Item -LiteralPath $clonePath -Recurse -Force
}
```

Expected: both validators print `PASS`; the temporary target-scoped clone is removed.

---

### Task 5: Run Exact T15 Focused Closure And Record M5

**Files:**
- Modify: `docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Modify: `docs/quality/test-coverage-matrix.md`
- Modify: `docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-policy-v5.md`

**Interfaces:**
- Consumes: Task 4 committed and clean-checkout-valid evidence.
- Produces: bounded M5 development closure; never M6 recertification or release readiness.

- [ ] **Step 1: Run the 36 focused Cargo targets**

```powershell
$focused = @(
  'zen-agent-domain|v0192_m5_semantic_fold_contract','zen-agent-domain|v0192_m5_semantic_breaker_contract','zen-agent-domain|context_frontier_domain_smoke',
  'zen-agent-ports|semantic_renderer_port_smoke','zen-agent-adapters|sqlite_semantic_fold_breaker_smoke','zen-agent-adapters|sqlite_frontier_breaker_smoke',
  'zen-agent-core|v0192_m5_semantic_fold_profile_smoke','zen-agent-core|local_profile_smoke','zen-agent-app|v0192_m5_semantic_fold_characterization_smoke',
  'zen-agent-app|v0192_m5_semantic_fact_projection_smoke','zen-agent-app|v0192_m5_semantic_preflight_smoke','zen-agent-app|v0192_m5_semantic_renderer_smoke',
  'zen-agent-app|v0192_m5_semantic_breaker_smoke','zen-agent-app|v0192_m5_semantic_assembler_smoke','zen-agent-app|v0192_m5_semantic_runtime_smoke',
  'zen-agent-app|v0192_m5_semantic_evidence_smoke','zen-agent-app|v0192_m5_semantic_fault_safety_smoke','zen-agent-app|v0192_m5_semantic_endurance_smoke',
  'zen-agent-app|provider_attempt_preparation_smoke','zen-agent-app|final_context_guard_smoke','zen-agent-app|frontier_commit_coordinator_smoke',
  'zen-agent-app|frontier_fold_smoke','zen-agent-app|frontier_planner_smoke','zen-agent-app|frontier_candidate_validation_smoke',
  'zen-agent-app|frontier_materialization_smoke','zen-agent-app|bounded_frontier_workflow_smoke','zen-agent-app|v0191_m5_product_rollout_e2e',
  'zen-agent-app|v0192_m4_context_evidence_characterization_smoke','zen-agent-app|v0192_m4_context_evidence_snapshot_smoke','zen-agent-proto|proto_smoke|context_evidence_v2',
  'zen-agent-service|v0192_m5_semantic_fold_config_smoke','zen-agent-service|service_config_smoke','zen-agent-service|openai_compatible_service_smoke',
  'zen-agent-service|v0192_m4_context_evidence_grpc_smoke','zen-agent-client|v0192_m4_context_evidence_client_smoke','zen-agent-cli|v0192_m4_context_evidence_cli_smoke'
)
foreach ($entry in $focused) {
  $parts = $entry -split '\|'
  $args = @('test','-p',$parts[0],'--test',$parts[1])
  if ($parts.Count -eq 3) { $args += $parts[2] }
  & cargo @args
  if ($LASTEXITCODE -ne 0) { throw "focused_gate_failed:$entry" }
}
```

Expected: all 36 commands pass. Record exact aggregate test count from output; do not inherit the earlier 177-test count.

- [ ] **Step 2: Run script, evidence, format and static gates**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
$m5SourceSha = (Get-Content -Raw docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json | ConvertFrom-Json).canary_source_sha
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $m5SourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
foreach ($package in @('zen-agent-domain','zen-agent-ports','zen-agent-adapters','zen-agent-core','zen-agent-app','zen-agent-proto','zen-agent-service','zen-agent-client','zen-agent-cli')) {
  cargo fmt -p $package --check
  if ($LASTEXITCODE -ne 0) { throw "fmt_failed:$package" }
}
git diff --check
```

Expected: every gate passes. Do not run workspace/full-package tests or Clippy.

- [ ] **Step 3: Record the bounded completion state**

Only after Steps 1-2 pass, record:

```text
v0.19.2 M5 = PASS (M5 development milestone only)
focused_verification = PASS
semantic_fold_release_default = false
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = NOT_RECERTIFIED
release_ready = false
```

List every full/package/workspace/Clippy/serialized gate as `NOT_RUN (deferred to M6)`.

- [ ] **Step 4: Commit closure and verify clean handoff**

```powershell
git add -- docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/quality/test-coverage-matrix.md docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-policy-v5.md
git commit -m "docs(v0.19.2): close m5 under deepseek policy v5"
git status --short
```

Expected: clean `master`; M5 is development-closed; only M6 may perform full serialized recertification and a release decision.

---

## Appendix A: Complete Temporary Node/OpenSSL Preflight

```javascript
const model = 'deepseek-ai/DeepSeek-V4-Flash';
const inputRate = 130000n;
const outputRate = 280000n;
const credential = process.env.SILICONFLOW_API_KEY;
if (!credential || credential.trim() === '') throw new Error('preflight.credential_unresolved');

function u64(value) {
  const text = typeof value === 'number' && Number.isSafeInteger(value)
    ? String(value) : typeof value === 'string' ? value : '';
  if (!/^(0|[1-9][0-9]*)$/.test(text)) throw new Error('preflight.invalid_usage');
  const parsed = BigInt(text);
  if (parsed > 18446744073709551615n) throw new Error('preflight.usage_overflow');
  return parsed;
}

async function request(url, init = {}) {
  const response = await fetch(url, {
    ...init,
    headers: { Authorization: `Bearer ${credential}`, ...(init.headers ?? {}) },
    signal: AbortSignal.timeout(30000),
  });
  if (!response.ok) {
    const prefix = init.method === 'POST' ? 'preflight.provider_http_' : 'preflight.catalog_http_';
    throw new Error(`${prefix}${response.status}`);
  }
  return response.json();
}

const systemContract = 'Output only one outer JSON object with exactly schema_revision and summary. The summary value MUST be one plain-text JSON string. For every stable_key in the input, preserve its corresponding fact or reference and include the exact marker [fact:<stable_key>] in summary. Start summary with the first input marker and include every remaining marker in the same string. Never put { or } inside summary and never make summary an object or array. Correct: {"schema_revision":1,"summary":"[fact:example.key] plain-text fact or reference"}. Wrong: {"schema_revision":1,"summary":{"example.key":"fact"}}. Replace example.key with every input stable_key. Do not call tools.';
const renderInput = {
  schema_revision: 1,
  source_range: { start: 12, end: 12 },
  goal: null,
  constraints: [], decisions: [], completed_work: [], remaining_work: [],
  material_outcomes: [], errors_and_risks: [],
  durable_references: [{ stable_key: 'runtime_history', reference: 'events:12..12' }],
};

const catalog = await request('https://api.siliconflow.cn/v1/models');
const exact = Array.isArray(catalog.data) ? catalog.data.filter((entry) => entry?.id === model) : [];
if (exact.length !== 1) throw new Error('preflight.model_catalog_mismatch');
console.log(`exact_model_count=${exact.length}`);

for (let ordinal = 1; ordinal <= 3; ordinal += 1) {
  const startedAt = performance.now();
  const envelope = await request('https://api.siliconflow.cn/v1/chat/completions', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ model, messages: [
      { role: 'system', content: systemContract },
      { role: 'user', content: JSON.stringify(renderInput) },
    ] }),
  });
  const elapsedMs = Math.round(performance.now() - startedAt);
  if (!Array.isArray(envelope.choices) || envelope.choices.length !== 1) throw new Error('preflight.choice_count');
  let candidate;
  try { candidate = JSON.parse(envelope.choices[0]?.message?.content); }
  catch { throw new Error('preflight.invalid_schema'); }
  const fields = candidate && typeof candidate === 'object' && !Array.isArray(candidate)
    ? Object.keys(candidate).sort() : [];
  if (fields.join('|') !== 'schema_revision|summary' || candidate.schema_revision !== 1 ||
      typeof candidate.summary !== 'string' || candidate.summary.trim() === '') {
    throw new Error('preflight.invalid_schema');
  }
  if (!candidate.summary.startsWith('[fact:runtime_history]') ||
      candidate.summary.includes('{') || candidate.summary.includes('}')) {
    throw new Error('preflight.invalid_summary_shape');
  }
  const inputTokens = u64(envelope.usage?.prompt_tokens);
  const outputTokens = u64(envelope.usage?.completion_tokens);
  const totalTokens = u64(envelope.usage?.total_tokens);
  if (inputTokens + outputTokens !== totalTokens) throw new Error('preflight.usage_total_mismatch');
  const cost = (inputTokens * inputRate + outputTokens * outputRate + 999999n) / 1000000n;
  if (cost > 5000n) throw new Error('preflight.cost_limit');
  if (elapsedMs > 12000) throw new Error('preflight.latency_limit');
  console.log(`ordinal=${ordinal} elapsed_ms=${elapsedMs} input=${inputTokens} output=${outputTokens} total=${totalTokens} cost_micros=${cost}`);
}
console.log('M5_DEEPSEEK_V5_PREFLIGHT_PASS');
```
