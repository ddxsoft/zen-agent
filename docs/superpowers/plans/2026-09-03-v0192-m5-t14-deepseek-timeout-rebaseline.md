# v0.19.2 M5-T14 DeepSeek Timeout Rebaseline Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Qualify `deepseek-ai/DeepSeek-V4-Flash` with a 30-second semantic runtime timeout while preserving the 32-sample, latency-SLO, usage, cost, safety and rollback gates.

**Architecture:** Rebaseline only the semantic coordinator deadline from `15000 ms` to `30000 ms`; the canary remains exactly 32 terminal attempts with P50 `8000 ms` and P95 `12000 ms`. Freeze the change in the domain policy and characterization fixture, then discard a 3-call preflight and execute a source-bound 32-call formal run whose sanitized evidence is committed only after exact-source validation.

**Tech Stack:** Rust, PowerShell 7, SiliconFlow OpenAI-compatible API, SQLite runtime evidence, Git.

> **Superseded for new evidence:** This document preserves the historical policy-v3 execution record. Policy v4 changes only formal P95 from `12000 ms` to `15000 ms`; timeout remains `30000 ms`, formal P50 remains `8000 ms`, and the preflight per-request gate remains `12000 ms`. Execute all new observations only through `docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-rebaseline.md`; no policy-v3 sample is reusable.

## Global Constraints

- Execute sequentially on `master` without subagents or a worktree, as explicitly required by the operator.
- Use the exact route `openai-compatible / deepseek-ai/DeepSeek-V4-Flash` at USD input `130000` and output `280000` microdollars per million tokens.
- Set semantic runtime timeout to exactly `30000 ms`; keep P50 `8000 ms`, P95 `12000 ms`, and exactly 32 terminal attempts.
- Keep the provider request timeout at `120 s`, one semantic attempt per invocation/candidate, the breaker threshold at 3, and release default disabled.
- Do not change the per-attempt `5000` or total `160000` microdollar limits, usage completeness, retention, safety, leakage, source-binding or rollback requirements.
- Every policy/source change invalidates all earlier preflight and formal observations. Start at 0/3 and then 0/32.
- Use only public synthetic content. Never print or persist credentials, prompts or raw provider responses.
- Stop at the first failed preflight or formal ordinal. Do not resume, replace a failed sample or collect a 33rd attempt.
- Run only changed-core tests here. Full workspace regression remains deferred to the final M6 milestone task.

---

### Task 1: Rebaseline the frozen semantic timeout with TDD

**Files:**
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`
- Modify: `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json`
- Modify: `crates/zen-agent-domain/src/semantic_fold.rs`
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_runtime_smoke.rs`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Modify: `docs/superpowers/plans/2026-09-03-v0192-m5-t14-low-latency-route.md`

**Interfaces:**
- Consumes: `SemanticFoldPolicy::v0192_canary()`, the frozen JSON qualification policy, and the existing negative runner contract.
- Produces: one source-bound policy v3 tuple `30000/8000/12000` with 32 terminal attempts.

- [ ] **Step 1: Write the failing Rust policy assertions**

Add the import and exact production-policy assertion:

```rust
use zen_agent_domain::SemanticFoldPolicy;
```

In `semantic_policy_contract_is_frozen`, change and extend the timeout assertions to:

```rust
assert_eq!(policy.timeout_ms, 30_000);
assert_eq!(SemanticFoldPolicy::v0192_canary().timeout_ms, 30_000);
assert_eq!(policy.canary.required_terminal_attempts, 32);
assert_eq!(policy.canary.maximum_p50_latency_ms, 8_000);
assert_eq!(policy.canary.maximum_p95_latency_ms, 12_000);
assert!(policy.canary.maximum_p50_latency_ms <= policy.canary.maximum_p95_latency_ms);
assert!(policy.canary.maximum_p95_latency_ms <= policy.timeout_ms);
```

- [ ] **Step 2: Freeze the same tuple in the negative qualification gate**

Immediately after `$caseIds` is loaded, add:

```powershell
$frozenPolicy = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json') | ConvertFrom-Json
if ([uint64]$frozenPolicy.timeout_ms -ne 30000 -or
    [uint64]$frozenPolicy.canary.required_terminal_attempts -ne 32 -or
    [uint64]$frozenPolicy.canary.maximum_p50_latency_ms -ne 8000 -or
    [uint64]$frozenPolicy.canary.maximum_p95_latency_ms -ne 12000) {
  throw 'qualification policy v3 drift'
}
```

- [ ] **Step 3: Run the RED gates**

Run:

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: the Rust test fails because fixture timeout is `15000`; the PowerShell gate stops with `qualification policy v3 drift`.

- [ ] **Step 4: Implement the minimal policy change**

In `v0192_m5_semantic_fold_policy.json`, change only:

```json
"timeout_ms": 30000
```

In `SemanticFoldPolicy::v0192_canary()`, change only:

```rust
timeout_ms: 30_000,
```

- [ ] **Step 5: Record policy v3 in the qualification documents**

Append a `Qualification policy v3` section to the route design stating:

```text
Policy v3 changes only the semantic runtime timeout from 15000 ms to 30000 ms.
It keeps required_terminal_attempts=32, P50=8000 ms, P95=12000 ms,
per-attempt/total cost limits, usage completeness, safety, retention, rollback,
source binding and release-default=false unchanged. All earlier samples are invalid.
```

Append a completed decision step to the earlier low-latency plan that links to:

```text
docs/superpowers/specs/2026-09-03-v0192-m5-t14-deepseek-timeout-rebaseline-design.md
```

and identifies this implementation plan as the sole execution procedure for policy v3.

- [ ] **Step 6: Run the changed-core GREEN tests**

Run:

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_runtime_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_renderer_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_assembler_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_fault_safety_smoke
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
```

Expected: all focused Rust tests pass, both PowerShell gates print their `PASS` marker, and `git diff --check` exits 0.

If the runtime smoke tests expose the pre-existing marker-contract drift from `05246ed0`, use those failing success-path assertions as RED. Update only `RecordingRenderer`: deserialize the final request message as `SemanticRenderInput`, collect every goal/fact/reference `stable_key` in input order, and prefix its synthetic summary with every exact `[fact:<stable_key>]` marker. Do not weaken the production assembler or hard-code a single fixture key. Rerun `v0192_m5_semantic_runtime_smoke` and require all five tests to pass.

- [ ] **Step 7: Commit policy v3 before any paid request**

```powershell
git add -- crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1 crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json crates/zen-agent-domain/src/semantic_fold.rs crates/zen-agent-app/tests/v0192_m5_semantic_runtime_smoke.rs docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/superpowers/plans/2026-09-03-v0192-m5-t14-low-latency-route.md docs/superpowers/plans/2026-09-03-v0192-m5-t14-deepseek-timeout-rebaseline.md
git commit -m "fix(v0.19.2): rebaseline semantic timeout"
git status --short
```

Expected: commit succeeds and the worktree is clean.

---

### Task 2: Rebuild, verify the exact route and run a fresh 0/3 preflight

**Files:**
- Read: `target/v0.19.2-m5/profile/service.json` (ignored)
- Read: `target/v0.19.2-m5/profile/semantic-fold-cost-rate.json` (ignored)
- Create then delete: `target/v0.19.2-m5/preflight-deepseek-v3.mjs` (ignored)

**Interfaces:**
- Consumes: clean committed policy-v3 HEAD, `SILICONFLOW_API_KEY`, exact DeepSeek profile identity and approved rates.
- Produces: three non-persisted public-data-only verdicts; no repository evidence.

- [ ] **Step 1: Rebuild release binaries and rerun qualification-input gates**

```powershell
cargo build --release -p zen-agent-service -p zen-agent-cli
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
git status --short
```

Expected: build succeeds, both gates pass, diff check passes and the worktree is clean.

- [ ] **Step 2: Verify ignored profile identity without printing credentials**

```powershell
$service = Get-Content -Raw target/v0.19.2-m5/profile/service.json | ConvertFrom-Json
$rate = Get-Content -Raw target/v0.19.2-m5/profile/semantic-fold-cost-rate.json | ConvertFrom-Json
if ([string]$service.chat_model.provider -cne 'openai-compatible' -or
    [string]$service.chat_model.model -cne 'deepseek-ai/DeepSeek-V4-Flash' -or
    [string]$service.semantic_fold.routes[0].provider -cne 'openai-compatible' -or
    [string]$service.semantic_fold.routes[0].model -cne 'deepseek-ai/DeepSeek-V4-Flash' -or
    @($service.semantic_fold.workspace_allowlist).Count -ne 1 -or
    [string]$service.semantic_fold.workspace_allowlist[0] -cne 'default' -or
    [string]$rate.provider_id -cne 'openai-compatible' -or
    [string]$rate.model_id -cne 'deepseek-ai/DeepSeek-V4-Flash' -or
    [uint64]$rate.input_cost_micros_per_million_tokens -ne 130000 -or
    [uint64]$rate.output_cost_micros_per_million_tokens -ne 280000) {
  throw 'm5.semantic_fold.deepseek_v3.profile_mismatch'
}
```

Expected: exits 0 with no credential or raw profile output.

- [ ] **Step 3: Create the bounded ignored preflight script**

2026-09-04 transport amendment: the original PowerShell `HttpClient` cannot acquire a local Schannel credential (`SEC_E_NO_CREDENTIALS`) even though DNS/TCP and OpenSSL certificate verification succeed. Use Node built-in `fetch` (OpenSSL) for this temporary preflight only. Preserve the exact endpoints, request bodies, credential source and every validation/budget below; do not use a TLS verification bypass. The production runner remains the Reqwest/Rustls binary path.

The historical PowerShell body below defines the normative request and validation semantics. Implement the amended temporary `.mjs` with byte-equivalent JSON values and equivalent checked arithmetic; it may emit only the same catalog count, ordinal elapsed/usage/cost fields and terminal PASS label.

```powershell
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$model = 'deepseek-ai/DeepSeek-V4-Flash'
$inputRate = [uint64]130000
$outputRate = [uint64]280000
$credential = [Environment]::GetEnvironmentVariable('SILICONFLOW_API_KEY', 'Process')
if ([string]::IsNullOrWhiteSpace($credential)) {
  $credential = [Environment]::GetEnvironmentVariable('SILICONFLOW_API_KEY', 'User')
}
if ([string]::IsNullOrWhiteSpace($credential)) { throw 'preflight.credential_unresolved' }
function U64($Value) {
  if ($null -eq $Value -or [string]$Value -notmatch '^(0|[1-9][0-9]*)$') { throw 'preflight.invalid_usage' }
  $big = [Numerics.BigInteger]::Parse([string]$Value, [Globalization.CultureInfo]::InvariantCulture)
  if ($big -gt [Numerics.BigInteger][uint64]::MaxValue) { throw 'preflight.usage_overflow' }
  [uint64]$big
}
$systemContract = 'Output only one outer JSON object with exactly schema_revision and summary. The summary value MUST be one plain-text JSON string. For every stable_key in the input, preserve its corresponding fact or reference and include the exact marker [fact:<stable_key>] in summary. Start summary with the first input marker and include every remaining marker in the same string. Never put { or } inside summary and never make summary an object or array. Correct: {"schema_revision":1,"summary":"[fact:example.key] plain-text fact or reference"}. Wrong: {"schema_revision":1,"summary":{"example.key":"fact"}}. Replace example.key with every input stable_key. Do not call tools.'
$renderInput = [ordered]@{
  schema_revision = 1
  source_range = [ordered]@{ start = 12; end = 12 }
  goal = $null
  constraints = @()
  decisions = @()
  completed_work = @()
  remaining_work = @()
  material_outcomes = @()
  errors_and_risks = @()
  durable_references = @([ordered]@{ stable_key = 'runtime_history'; reference = 'events:12..12' })
}
$userContent = $renderInput | ConvertTo-Json -Compress -Depth 10
$client = [Net.Http.HttpClient]::new()
$client.Timeout = [TimeSpan]::FromSeconds(30)
$client.DefaultRequestHeaders.Authorization = [Net.Http.Headers.AuthenticationHeaderValue]::new('Bearer', $credential)
try {
  $catalogResponse = $client.GetAsync('https://api.siliconflow.cn/v1/models').GetAwaiter().GetResult()
  if (-not $catalogResponse.IsSuccessStatusCode) { throw ('preflight.catalog_http_' + [int]$catalogResponse.StatusCode) }
  $catalog = $catalogResponse.Content.ReadAsStringAsync().GetAwaiter().GetResult() | ConvertFrom-Json
  $exact = @($catalog.data | Where-Object { [string]$_.id -ceq $model })
  if ($exact.Count -ne 1) { throw 'preflight.model_catalog_mismatch' }
  Write-Output "exact_model_count=$($exact.Count)"
  foreach ($ordinal in 1..3) {
    $body = [ordered]@{
      model = $model
      messages = @(
        [ordered]@{ role = 'system'; content = $systemContract },
        [ordered]@{ role = 'user'; content = $userContent }
      )
    } | ConvertTo-Json -Compress -Depth 10
    $content = [Net.Http.StringContent]::new($body, [Text.Encoding]::UTF8, 'application/json')
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $response = $client.PostAsync('https://api.siliconflow.cn/v1/chat/completions', $content).GetAwaiter().GetResult()
    $responseText = $response.Content.ReadAsStringAsync().GetAwaiter().GetResult()
    $watch.Stop()
    if (-not $response.IsSuccessStatusCode) { throw ('preflight.provider_http_' + [int]$response.StatusCode) }
    $envelope = $responseText | ConvertFrom-Json
    if (@($envelope.choices).Count -ne 1) { throw 'preflight.choice_count' }
    $candidate = [string]$envelope.choices[0].message.content | ConvertFrom-Json
    $fields = @($candidate.PSObject.Properties.Name | Sort-Object)
    if (($fields -join '|') -cne 'schema_revision|summary' -or [int]$candidate.schema_revision -ne 1 -or
        $candidate.summary -isnot [string] -or [string]::IsNullOrWhiteSpace($candidate.summary)) {
      throw 'preflight.invalid_schema'
    }
    $summary = [string]$candidate.summary
    if (-not $summary.StartsWith('[fact:runtime_history]', [StringComparison]::Ordinal) -or
        $summary.Contains('{', [StringComparison]::Ordinal) -or
        $summary.Contains('}', [StringComparison]::Ordinal)) {
      throw 'preflight.invalid_summary_shape'
    }
    $inputTokens = U64 $envelope.usage.prompt_tokens
    $outputTokens = U64 $envelope.usage.completion_tokens
    $totalTokens = U64 $envelope.usage.total_tokens
    if (([Numerics.BigInteger]$inputTokens + $outputTokens) -ne $totalTokens) { throw 'preflight.usage_total_mismatch' }
    $cost = [Numerics.BigInteger]::Divide(
      ([Numerics.BigInteger]$inputTokens * $inputRate) + ([Numerics.BigInteger]$outputTokens * $outputRate) + 999999,
      1000000
    )
    if ($cost -gt 5000) { throw 'preflight.cost_limit' }
    if ($watch.ElapsedMilliseconds -gt 12000) { throw 'preflight.latency_limit' }
    Write-Output "ordinal=$ordinal elapsed_ms=$($watch.ElapsedMilliseconds) input=$inputTokens output=$outputTokens total=$totalTokens cost_micros=$cost"
  }
  Write-Output 'M5_DEEPSEEK_V3_PREFLIGHT_PASS'
} finally {
  $client.Dispose()
}
```

- [ ] **Step 4: Execute exactly 0/3 and delete the temporary script**

```powershell
node target/v0.19.2-m5/preflight-deepseek-v3.mjs
```

Expected: exact catalog count is 1, three ordinals report complete consistent usage, each latency is at most `12000 ms`, each cost is at most `5000` microdollars, and the final line is `M5_DEEPSEEK_V3_PREFLIGHT_PASS`.

Delete `target/v0.19.2-m5/preflight-deepseek-v3.mjs` immediately after success or failure. Do not retain its in-memory response data. On any failure, stop the plan and do not execute Task 3.

---

### Task 3: Execute the source-bound 0/32 formal canary

**Files:**
- Read: `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1`
- Read: `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1`
- Create, ignored: `target/v0.19.2-m5/deepseek-v3-<source-sha>/summary.json`
- Create, ignored: `target/v0.19.2-m5/deepseek-v3-<source-sha>/events.jsonl`

**Interfaces:**
- Consumes: the same clean policy-v3 HEAD and the successful Task 2 preflight.
- Produces: exactly 32 source-bound sanitized terminal observations or one fail-closed diagnostic.

- [ ] **Step 1: Freeze and verify source identity**

```powershell
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
$sourceSha
```

Expected: one 40-character lowercase SHA and no dirty-tree error. Use this exact SHA in every remaining command.

- [ ] **Step 2: Run a completely new 0/32 batch**

```powershell
$env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
$runRoot = "target/v0.19.2-m5/deepseek-v3-$sourceSha"
pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 `
  -ProfileDir target/v0.19.2-m5/profile `
  -WorkspaceId default `
  -ExpectedSourceSha $sourceSha `
  -OutputPath "$runRoot/summary.json" `
  -EventsPath "$runRoot/events.jsonl"
```

Expected: progress reaches `terminal=32/32`, every ordinal has complete usage, and the final line is `M5_SEMANTIC_FOLD_LIVE_CANARY_PASS`.

If the runner reports `invalid_usage_timeout`, `invalid_usage_provider_failure`, `invalid_usage_unknown`, another failure reason, or fails final validation, stop immediately. Do not resume from the last success and do not issue another paid batch under this plan.

- [ ] **Step 3: Validate the ignored pair again in exact-source mode**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 `
  -SourceMode Exact `
  -ExpectedSourceSha $sourceSha `
  -SummaryPath "$runRoot/summary.json" `
  -EventsPath "$runRoot/events.jsonl"
```

Expected: output is exactly `PASS`.

---

### Task 4: Publish and commit only sanitized qualification evidence

**Files:**
- Create: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json`
- Create: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl`

**Interfaces:**
- Consumes: Task 3's passing ignored pair and its immutable `canary_source_sha`.
- Produces: committed T14 evidence that keeps release default disabled.

- [ ] **Step 1: Rehearse rollback once more against the frozen source**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
```

Expected: exactly `M5_SEMANTIC_FOLD_ROLLBACK_PASS`, with no source changes.

- [ ] **Step 2: Copy only the sanitized pair**

```powershell
Copy-Item -LiteralPath "$runRoot/summary.json" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json
Copy-Item -LiteralPath "$runRoot/events.jsonl" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
```

Expected: only the two evidence files become untracked. Do not copy service logs, databases, profiles, prompts or provider responses.

- [ ] **Step 3: Validate committed-evidence mode and scan for leakage**

```powershell
$evidenceSummary = Get-Content -Raw docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json | ConvertFrom-Json
$evidenceSha = [string]$evidenceSummary.canary_source_sha
if ($evidenceSha -cne $sourceSha) { throw 'evidence_source_sha_mismatch' }
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 `
  -SourceMode CommittedEvidence `
  -ExpectedSourceSha $evidenceSha `
  -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json `
  -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
rg -n "(?i)(authorization\s*:|bearer\s+|api[_-]?key\s*[:=]|cookie\s*:|set-cookie\s*:|begin private key|prompt_text|raw_prompt|raw_summary|raw_response)" docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git diff --check
git status --short
```

Expected: validator prints exactly `PASS`; `rg` exits 1 with no match; diff check exits 0; status shows only the two evidence files.

- [ ] **Step 4: Commit the evidence**

```powershell
git add -- docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git commit -m "test(v0.19.2): qualify deepseek semantic fold"
git status --short
```

Expected: commit succeeds and the worktree is clean. T14 is complete, and `release_default_enabled` remains false.

## Execution Result

- Task 1 completed and was committed as `939ffea4`: policy timeout is `30000 ms`; exactly 32 terminals and P50/P95 `8000/12000 ms` remain unchanged. The changed-core Rust tests, negative canary gate and rollback gate passed.
- Task 2 completed: release binaries built, exact DeepSeek profile validation passed, and the fresh 0/3 preflight passed at `4604/6262/1750 ms` with complete usage and `197/182/77` microdollar estimated costs.
- Task 3 stopped fail-closed: ordinals 1 through 5 were `succeeded`; ordinal 6 returned `invalid_usage_timeout` under the 30-second semantic deadline.
- The entire formal batch is invalid. Task 4 was not started, no evidence was published, no failed ordinal was replaced, and no further Provider request is authorized by this plan.
- The operator explicitly authorized one final, pre-declared 0/32 batch without changing source, profile or the passing preflight. On frozen HEAD `a471b6cf756daea0404859aa0153069fe9f4b01a`, ordinals 1 through 3 succeeded and ordinal 4 stopped as `invalid_usage_timeout`. This final batch is also invalid; it produced no evidence and was neither resumed nor replaced. No additional repeated batch is authorized.
- On 2026-09-04 the operator confirmed network recovery and authorized a new batch. After documenting a Schannel-only preflight failure and switching the temporary preflight to Node/OpenSSL, frozen HEAD `0da1ff94553b7755d64ca924a571331b444bcc66` passed 0/3 at `1097/1347/1108 ms`. Its formal run produced 32/32 `succeeded`, P50/P95 `1698/3004 ms`, and maximum/total cost `186/3263` microdollars, but final validation blocked on `critical_fact_retention_bps=0`.
- Root cause: the runner scored fixture key/value text embedded only in raw prompt/assistant events, while the production safety projector intentionally excludes those free-text payloads and supplied only `runtime_history`. The runner is being corrected under TDD to seed allowlisted typed events and score only sequence-bound facts that actually enter semantic input. This qualification-input change invalidates the complete `0da1ff94` run. A further paid 0/32 run requires a new clean source freeze and explicit confirmation; no sample from the blocked batch may be reused.
- Frozen source `9b750e13e81e434b7075bebdb88c643a12f33e6e` passed its new 0/3 at `1497/1290/2321 ms`, but the first formal observation stopped as `sanitized_observation_critical_cases_missing`: typed seeds placed only before the foldable message loop were outside the selected source range. A second RED/GREEN correction interleaves one typed critical event with every foldable message pair and adds a source-order contract to the negative gate. The `9b750e13` preflight and one paid formal call are invalid and cannot be reused; another batch requires a new freeze and explicit approval.
- Frozen source `2879f163a87e2707d503af44af667f6dd5acec68` passed its fresh 0/3 at `1116/2011/1813 ms` with complete usage and `73/111/99` microdollar estimated costs. Its first formal provider request then stopped as `sanitized_observation_semantic_evidence_count`: the observer did not find exactly one evaluated semantic `ModelCallStarted`, so there is no terminal or publishable evidence. The batch is invalid and cannot be resumed, replaced or combined with later samples.
- Offline tracing established that the 14 interleaved typed facts were the new input difference: they guaranteed source-range inclusion but also changed candidate input/control-fact distribution. Sanitized events do not prove a single internal cause for the missing semantic evaluation, so this remains a minimal-variable correction rather than a provider conclusion. The third RED/GREEN correction now seeds exactly one `TaskStateChanged` at `turn == 1`, after the first raw message pair and inside the foldable region, and derives retention only when that fact lies in the selected range. The negative gate locks this bounded ordering. This runner change invalidates all `2879f163` observations; a new clean source freeze and explicit paid-run confirmation are required before restarting at 0/3 and 0/32.
- Frozen source `1054fdf0ed2c68c332076bdaa844f3edbf6b6cea` passed its fresh 0/3 at `2197/1667/2538 ms` with complete usage and `156/83/126` microdollar estimated costs. Its first formal request stopped as `sanitized_observation_critical_cases_missing`; no terminal evidence was published and the batch cannot be resumed or reused.
- A credential-free local OpenAI-compatible mock proved that the real semantic input range was `1..30` and included `shareable.completed_work.taskstatechanged.4`. The defect was stale evidence wiring: the following main-call `frontier.source_sequence_start/end` still came from the pre-frontier `trace.checkpoint_source_range`, because the selected candidate range was never written back. A RED/GREEN product-path test reproduced `None` and now requires exact range `1..29`; the implementation updates trace only for a non-`PreFrontier` selected candidate. This source change invalidates all `1054fdf0` observations. Rebuild and local-mock verification must pass before requesting explicit approval for another fresh 0/3 and 0/32.
- Frozen source `8580612b29cb8083b3823dafeaacbf4f71e06bc9` passed its new 0/3 at `1297/1138/1779 ms` with complete usage and `69/69/88` microdollar estimated costs. The formal batch then completed 32/32 `succeeded`, critical/protected retention `10000/10000 bps`, P50 `2492 ms`, maximum/total cost `692/6771` microdollars, zero invalid-output/raw-secret/range-change observations, and passing rollback/source gates.
- Final validation blocked only on nearest-rank P95 `13226 ms > 12000 ms`; ordinals 7, 14 and 21 measured `14555/13226/12658 ms`. The whole batch is invalid, remains only as ignored `.blocked` diagnostics, and cannot be trimmed, resumed, replaced or published. T14 remains blocked and T15 live-evidence closure was not started. No further paid batch is authorized without a new route/SLO decision and explicit confirmation.
