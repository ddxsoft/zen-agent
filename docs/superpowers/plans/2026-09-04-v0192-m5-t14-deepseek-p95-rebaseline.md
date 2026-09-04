# v0.19.2 M5-T14 DeepSeek P95 Rebaseline Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Qualify `deepseek-ai/DeepSeek-V4-Flash` under policy v4 by changing only the formal-canary P95 maximum from `12000 ms` to `15000 ms`, then close T15 with committed live evidence if and only if the new batch passes.

**Architecture:** The frozen JSON fixture remains the single validator source for formal latency gates. Rust characterization and the PowerShell negative gate lock the exact `30000/8000/15000` timeout/P50/P95 tuple, while the Node/OpenSSL preflight retains its independent `12000 ms` per-request gate. Every policy or source change invalidates prior observations and requires a clean 0/3 followed by 0/32.

**Tech Stack:** Rust, PowerShell 7, Node.js built-in `fetch`, SiliconFlow OpenAI-compatible API, SQLite runtime evidence, Git.

## Global Constraints

- Execute sequentially on `master` without subagents or a worktree.
- Use route `openai-compatible / deepseek-ai/DeepSeek-V4-Flash`, workspace `default`, policy `shareable-v1@1`, and USD rates `130000/280000` microdollars per million input/output tokens.
- Change formal P95 only: `12000` → `15000 ms`. Keep timeout `30000 ms`, P50 `8000 ms`, exactly 32 formal terminals, and exactly three preflight requests.
- Keep the preflight per-request maximum at `12000 ms`; policy v4 does not relax it.
- Keep per-attempt/total cost limits `5000/160000` microdollars, complete usage, 100% retention, zero leakage/invalid acceptance/range drift, rollback/source binding and release default false.
- Never reuse, trim, replace or combine samples. Stop at the first failed preflight or formal ordinal.
- Never print or persist credentials, prompts or raw Provider responses. Only public synthetic input is permitted.
- Run only changed-core tests during policy implementation. Full workspace regression and workspace Clippy remain deferred to M6.
- A new paid batch requires explicit Provider-cost confirmation after the policy-v4 source is committed and frozen.

---

### Task 1: Freeze The Policy-v4 Contract With RED/GREEN Tests

**Files:**
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`
- Modify: `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json`

**Interfaces:**
- Consumes: existing policy-v3 tuple `30000/8000/12000`.
- Produces: exact policy-v4 tuple `30000/8000/15000` consumed by the runner validator.

- [x] **Step 1: Write the failing Rust and PowerShell assertions**

Change only these expectations while leaving the fixture at `12000`:

```rust
assert_eq!(policy.canary.maximum_p50_latency_ms, 8_000);
assert_eq!(policy.canary.maximum_p95_latency_ms, 15_000);
assert!(policy.canary.maximum_p50_latency_ms <= policy.canary.maximum_p95_latency_ms);
assert!(policy.canary.maximum_p95_latency_ms <= policy.timeout_ms);
```

```powershell
if ([uint64]$frozenPolicy.timeout_ms -ne 30000 -or
    [uint64]$frozenPolicy.canary.required_terminal_attempts -ne 32 -or
    [uint64]$frozenPolicy.canary.maximum_p50_latency_ms -ne 8000 -or
    [uint64]$frozenPolicy.canary.maximum_p95_latency_ms -ne 15000) {
  throw 'qualification policy v4 drift'
}
```

- [x] **Step 2: Verify RED**

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: Rust reports `left: 12000, right: 15000`; PowerShell stops with `qualification policy v4 drift`.

- [x] **Step 3: Apply the minimal fixture change**

```json
"maximum_p50_latency_ms": 8000,
"maximum_p95_latency_ms": 15000,
```

Do not change any other JSON field.

- [x] **Step 4: Verify GREEN and changed-core stability**

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_runtime_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_fact_projection_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_assembler_smoke
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
cargo fmt -p zen-agent-app --check
git diff --check
```

Expected: every command passes; no test changes any production timeout, P50, sample count or release default.

---

### Task 2: Record Policy v4 And Commit The Qualification Source

**Files:**
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`
- Modify: `docs/superpowers/plans/2026-09-03-v0192-m5-t14-deepseek-timeout-rebaseline.md`
- Modify: `docs/superpowers/plans/2026-09-03-v0192-m5-t14-low-latency-route.md`
- Modify: this plan

**Interfaces:**
- Consumes: Task 1's green tuple.
- Produces: one clean commit that is the only valid source for new policy-v4 observations.

- [x] **Step 1: Add the active policy-v4 decision**

Record verbatim:

```text
Policy v4 changes only formal maximum_p95_latency_ms from 12000 to 15000.
Runtime timeout remains 30000 ms, formal P50 remains 8000 ms, the preflight
per-request gate remains 12000 ms, and exactly 32 formal terminals remain
required. All usage, cost, retention, safety, rollback, source-binding and
release-default gates are unchanged. Every policy-v3 observation is invalid
for policy-v4 qualification.
```

Update current-policy summaries to point new evidence to this plan. Preserve historical policy-v2/v3 values inside their execution records.

- [x] **Step 2: Self-review and verify the candidate diff**

```powershell
rg -n "policy v4|15000|preflight.*12000|maximum_p95_latency_ms" crates/zen-agent-app/tests scripts docs/plans/v0.19.2 docs/superpowers
rg -n "T[B]D|TO[D]O|FIXM[E]" docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-rebaseline.md
git diff --check
git status --short
```

Expected: active policy-v4 statements are consistent; historical results are not rewritten; no placeholders exist.

- [x] **Step 3: Commit and freeze**

```powershell
git add -- crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1 docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/superpowers/plans/2026-09-03-v0192-m5-t14-deepseek-timeout-rebaseline.md docs/superpowers/plans/2026-09-03-v0192-m5-t14-low-latency-route.md docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-rebaseline.md
git commit -m "test(v0.19.2): rebaseline deepseek p95 qualification"
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
$sourceSha
```

Expected: a clean 40-character source SHA on `master`.

---

### Task 3: Rebuild And Run No-cost Qualification Gates

**Files:**
- Read: `target/v0.19.2-m5/profile/service.json` (ignored)
- Read: `target/v0.19.2-m5/profile/semantic-fold-cost-rate.json` (ignored)

**Interfaces:**
- Consumes: Task 2's clean source SHA.
- Produces: release binaries and no-cost proof that exact route/profile/policy inputs are ready.

- [x] **Step 1: Build and rerun gates**

```powershell
cargo build --release -p zen-agent-service -p zen-agent-cli
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
```

- [x] **Step 2: Validate exact ignored profile without printing it**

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
  throw 'm5.semantic_fold.deepseek_v4.profile_mismatch'
}
if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable('SILICONFLOW_API_KEY','Process'))) {
  throw 'm5.semantic_fold.deepseek_v4.credential_missing'
}
```

Expected: exit 0 without printing credentials or raw profile data.

---

### Task 4: Execute A Fresh 0/3 And 0/32

**Files:**
- Create then delete: `target/v0.19.2-m5/preflight-deepseek-v4.mjs` (ignored)
- Create on success: `target/v0.19.2-m5/deepseek-v4-<source-sha>/summary.json` (ignored)
- Create on success: `target/v0.19.2-m5/deepseek-v4-<source-sha>/events.jsonl` (ignored)

**Interfaces:**
- Consumes: explicit Provider-cost confirmation, Task 3 gates, clean source SHA.
- Produces: either a complete validated ignored pair or one fail-closed diagnostic.

- [x] **Step 1: Obtain explicit Provider-cost confirmation**

Expected: the operator explicitly accepts a new three-request preflight and, only after it passes, a new 32-terminal formal batch.

- [x] **Step 2: Execute the exact Node/OpenSSL preflight**

Create the ignored `.mjs` using the complete Appendix A source. It uses the production system contract and `runtime_history` render input, `process.env.SILICONFLOW_API_KEY`, `AbortSignal.timeout(30000)`, exact catalog matching, exactly three sequential POSTs, strict two-field JSON validation, checked ceiling-cost arithmetic, cost `<=5000`, and elapsed `<=12000`. Its only output is exact model count, ordinal elapsed/usage/cost, and `M5_DEEPSEEK_V4_PREFLIGHT_PASS`.

```powershell
node target/v0.19.2-m5/preflight-deepseek-v4.mjs
```

Expected: exact model count 1, three passing ordinals, terminal PASS. Delete the temporary script immediately on success or failure. If any ordinal fails, stop without running formal canary.

- [x] **Step 3: Run a completely new source-bound 0/32**

```powershell
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
$env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
$runRoot = "target/v0.19.2-m5/deepseek-v4-$sourceSha"
pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 `
  -ProfileDir target/v0.19.2-m5/profile `
  -WorkspaceId default `
  -ExpectedSourceSha $sourceSha `
  -OutputPath "$runRoot/summary.json" `
  -EventsPath "$runRoot/events.jsonl"
```

Expected: exactly 32 terminal observations and `M5_SEMANTIC_FOLD_LIVE_CANARY_PASS`. Any failure invalidates the full batch; do not rerun automatically.

- [x] **Step 4: Revalidate exact source and rollback**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode Exact -ExpectedSourceSha $sourceSha -SummaryPath "$runRoot/summary.json" -EventsPath "$runRoot/events.jsonl"
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
```

Expected: `PASS` and `M5_SEMANTIC_FOLD_ROLLBACK_PASS`.

---

### Task 5: Publish Sanitized T14 Evidence

**Files:**
- Create: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json`
- Create: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl`

**Interfaces:**
- Consumes: Task 4's exact-source validated ignored pair.
- Produces: committed, sanitized T14 evidence.

- [x] **Step 1: Copy only the allowlisted pair**

```powershell
Copy-Item -LiteralPath "$runRoot/summary.json" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json
Copy-Item -LiteralPath "$runRoot/events.jsonl" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
```

- [x] **Step 2: Validate committed-evidence mode and leakage scan**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
rg -n "(?i)(authorization\s*:|bearer\s+|api[_-]?key\s*[:=]|cookie\s*:|set-cookie\s*:|begin private key|prompt_text|raw_prompt|raw_summary|raw_response)" docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git diff --check
```

Expected: validator `PASS`; `rg` exits 1 with no match; only two evidence files are untracked.

- [x] **Step 3: Commit evidence**

```powershell
git add -- docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git commit -m "test(v0.19.2): qualify deepseek policy v4"
```

---

### Task 6: Complete T15 Live-evidence Closure

**Files:**
- Modify: `docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`
- Modify: `docs/quality/test-coverage-matrix.md`

**Interfaces:**
- Consumes: committed T14 evidence and its source/evidence commit chain.
- Produces: M5 development-milestone closure without claiming M6 recertification or release readiness.

- [x] **Step 1: Rerun the exact focused T15 matrix**

Run the complete matrix below and record fresh exit codes and test counts; inherit no earlier PASS.

```powershell
cargo test -p zen-agent-domain --test v0192_m5_semantic_fold_contract
cargo test -p zen-agent-domain --test v0192_m5_semantic_breaker_contract
cargo test -p zen-agent-domain --test context_frontier_domain_smoke
cargo test -p zen-agent-ports --test semantic_renderer_port_smoke
cargo test -p zen-agent-adapters --test sqlite_semantic_fold_breaker_smoke
cargo test -p zen-agent-adapters --test sqlite_frontier_breaker_smoke
cargo test -p zen-agent-core --test v0192_m5_semantic_fold_profile_smoke
cargo test -p zen-agent-core --test local_profile_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_fact_projection_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_preflight_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_renderer_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_breaker_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_assembler_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_runtime_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_evidence_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_fault_safety_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke
cargo test -p zen-agent-app --test provider_attempt_preparation_smoke
cargo test -p zen-agent-app --test final_context_guard_smoke
cargo test -p zen-agent-app --test frontier_commit_coordinator_smoke
cargo test -p zen-agent-app --test frontier_fold_smoke
cargo test -p zen-agent-app --test frontier_planner_smoke
cargo test -p zen-agent-app --test frontier_candidate_validation_smoke
cargo test -p zen-agent-app --test frontier_materialization_smoke
cargo test -p zen-agent-app --test bounded_frontier_workflow_smoke
cargo test -p zen-agent-app --test v0191_m5_product_rollout_e2e
cargo test -p zen-agent-app --test v0192_m4_context_evidence_characterization_smoke
cargo test -p zen-agent-app --test v0192_m4_context_evidence_snapshot_smoke
cargo test -p zen-agent-proto --test proto_smoke context_evidence_v2
cargo test -p zen-agent-service --test v0192_m5_semantic_fold_config_smoke
cargo test -p zen-agent-service --test service_config_smoke
cargo test -p zen-agent-service --test openai_compatible_service_smoke
cargo test -p zen-agent-service --test v0192_m4_context_evidence_grpc_smoke
cargo test -p zen-agent-client --test v0192_m4_context_evidence_client_smoke
cargo test -p zen-agent-cli --test v0192_m4_context_evidence_cli_smoke
pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
$m5SourceSha = (Get-Content -Raw docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json | ConvertFrom-Json).canary_source_sha
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $m5SourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
```

Expected: every command passes. Do not run `cargo test --workspace`, changed-package full suites, workspace Clippy or serialized workspace regression.

- [x] **Step 2: Run package-scoped format and static evidence checks**

```powershell
cargo fmt -p zen-agent-domain --check
cargo fmt -p zen-agent-ports --check
cargo fmt -p zen-agent-adapters --check
cargo fmt -p zen-agent-core --check
cargo fmt -p zen-agent-app --check
cargo fmt -p zen-agent-proto --check
cargo fmt -p zen-agent-service --check
cargo fmt -p zen-agent-client --check
cargo fmt -p zen-agent-cli --check
git diff --check
```

Expected: all pass. Perform inline review for source/evidence SHA consistency, credential leakage, stale policy-v3 active wording, release-default drift and accidental M6 claims.

- [x] **Step 3: Record the bounded completion state**

```text
v0.19.2 M5 = PASS (M5 development milestone only)
focused_verification = PASS
semantic_fold_release_default = false
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = NOT_RECERTIFIED
release_ready = false
```

List every M6-only command as `NOT_RUN (deferred to M6)`.

- [x] **Step 4: Commit closure and verify clean handoff**

```powershell
git add -- docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/quality/test-coverage-matrix.md docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-rebaseline.md
git commit -m "docs(v0.19.2): close m5 semantic fold milestone"
git status --short
```

Expected: clean `master`; T14 and T15 are complete; M6 remains the only place for full serialized regression and release decision.

---

### Task 7: Repair Clean-checkout Evidence Reproducibility

- [x] Reproduce the post-commit `BLOCKED` result from a clean checkout and isolate Git EOL normalization as the byte-digest boundary.
- [x] Add a failing CRLF acceptance case, then make the runner emit canonical LF and the validator reject CR bytes.
- [x] Add a failing Git-attribute contract, then freeze all candidate-digest inputs and both evidence paths to `eol=lf`.
- [x] Commit/freeze repair `7ae02cde...`, pass no-cost/clean-checkout gates, and obtain new explicit Provider-cost authorization.
- [x] Execute a completely fresh 0/3 and 0/32; the batch completed 32/32 but P95 `15047 ms > 15000 ms`, so it is invalid and no evidence is replaced.
- [ ] Validate the committed pair from a clean checkout, rerun T15, and record M5 PASS only if every gate succeeds.

The earlier checked Tasks 4–6 record the invalidated working-tree attempt. Task 7 repaired byte reproducibility, but its newly authorized canonical batch failed formal P95 by `47 ms`. M5 remains BLOCKED; no earlier sample is reusable and no automatic rerun is authorized.

---

## Appendix A: Complete Temporary Node/OpenSSL Preflight

Write this exact public-data-only source to `target/v0.19.2-m5/preflight-deepseek-v4.mjs` and delete it immediately after execution:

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
console.log('M5_DEEPSEEK_V4_PREFLIGHT_PASS');
```
