# v0.19.2 M5-T14 Low-Latency Route Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unblock T14 by qualifying semantic fold on an exact SiliconFlow route under the explicitly re-baselined policy v2 latency and unchanged usage/cost gates.

**Architecture:** Revise only the runtime timeout and qualification P50/P95 values after the original unbaselined 3-second gate failed on two exact routes. Use three discarded, public-data-only provider probes to gate an ignored canary profile, then execute the existing source-bound 32-sample runner and publish only its sanitized evidence.

**Tech Stack:** PowerShell 7, SiliconFlow OpenAI-compatible API, Rust release binaries, SQLite-backed runtime evidence, Git.

> **Superseded for new evidence:** This document preserves the historical policy-v2/v3 route record. Active policy v4 changes only formal P95 from `12000 ms` to `15000 ms`; timeout remains `30000 ms`, formal P50 remains `8000 ms`, and the preflight per-request gate remains `12000 ms`. Execute new observations only through `docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-p95-rebaseline.md`.

## Global Constraints

- Execute sequentially on `master` without subagents or a worktree.
- Qualification policy v4 supersedes v3 for new evidence: timeout is `30000 ms`, P50 remains `8000 ms`, formal P95 is `15000 ms`, the separate preflight per-request gate remains `12000 ms`, and the per-attempt `5000` microdollars, total `160000` microdollars and exactly-32-attempt gates remain unchanged.
- Use only public synthetic semantic content; never print or persist credentials, prompts or provider responses.
- The failed `Qwen/Qwen2.5-7B-Instruct` probe is closed and must not be retried. The revised route receives a fresh preflight of at most three paid calls; any failure leaves T14 BLOCKED and prevents the formal run.
- Full workspace regression remains deferred to the final M6 milestone task.

---

### Task 1: Commit the approved route decision

**Files:**
- Create: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Create: `docs/superpowers/plans/2026-09-03-v0192-m5-t14-low-latency-route.md`

**Interfaces:**
- Consumes: the T14 timeout diagnosis and explicit Provider-cost approval.
- Produces: the immutable route-selection and execution rules used by Tasks 2-4.

- [ ] **Step 1: Check formatting and secrets**

Run:

```powershell
git diff --check
rg -n "(?i)(bearer |api[_-]?key\s*[:=]|client_secret|private_key)" docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md
```

Expected: diff check exits 0; secret scan exits 1 with no matches.

- [ ] **Step 2: Commit the decision**

```powershell
git add -- docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/superpowers/plans/2026-09-03-v0192-m5-t14-low-latency-route.md
git commit -m "docs(v0.19.2): record t14 route qualification"
git status --short
```

Expected: commit succeeds and the worktree is clean.

---

### Task 2: Implement qualification policy v2 with TDD

**Files:**
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs`
- Modify: `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json`
- Modify: `crates/zen-agent-domain/src/semantic_fold.rs`

**Interfaces:**
- Consumes: approved v2 values `15000/8000/12000` milliseconds.
- Produces: one runtime timeout and one characterization fixture whose cross-field bound remains `P50 <= P95 <= timeout`.

- [ ] **Step 1: Write and observe the RED characterization assertion**

Change the exact timeout assertion to `15000`, and add exact assertions for canary P50 `8000` and P95 `12000` before changing the fixture or production constant.

Run:

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke
```

Expected: FAIL because the committed fixture still returns `3000/1500/3000`.

- [ ] **Step 2: Make the fixture and runtime constant GREEN**

Set the fixture values to `15000/8000/12000` and `SemanticFoldPolicy::v0192_canary().timeout_ms` to `15000`.

Run:

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_runtime_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_fault_safety_smoke
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: all focused tests pass.

- [ ] **Step 3: Commit qualification policy v2**

Commit the test, fixture, runtime constant and all policy-v2 design/plan amendments before any new paid observation.

- [ ] **Step 4: Preserve usage on the production Taiyi bridge path with TDD**

Modify `crates/zen-agent-llm-bridge/tests/taiyi_chat_model_smoke.rs` first with a usage-bearing `LlmDriver` and assert `complete_attempt_with_usage` returns exactly `11/7/18`. Observe `None` under the trait default, then override the method in `crates/zen-agent-llm-bridge/src/model.rs` to project `LlmResponse.usage` without estimating absent fields.

Run:

```powershell
cargo test -p zen-agent-llm-bridge --test taiyi_chat_model_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_renderer_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_evidence_smoke
```

Expected: bridge 8/8, renderer 4/4 and evidence 2/2 pass. Commit this fix before rebuilding release binaries; the previous formal attempt is invalid and contributes zero samples.

- [ ] **Step 5: Isolate semantic qualification from main-agent tool behavior**

Add a RED assertion to `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1` requiring the exact public instruction `Do not call tools. Reply exactly OK.` in the runner. Also update its policy-v2 overflow samples to `8001` and `12001` milliseconds. Observe the prompt assertion fail, then change only the runner's public main prompt and rerun the negative gate.

- [ ] **Step 6: Preserve usage through service wrappers with TDD**

Add a local OpenAI-compatible usage response to `bins/zen-agent-service/tests/model_generation_smoke.rs`, pass it through `SwitchableChatModel -> ConfiguredChatModel -> OpenAiCompatibleChatModel`, and assert exact `11/7/18` usage. Observe `None`, then implement usage delegation in both wrappers while preserving `model_for_attempt` and `attempt.request_timeout` behavior.

Run:

```powershell
cargo test -p zen-agent-service --test model_generation_smoke
cargo test -p zen-agent-llm-bridge --test taiyi_chat_model_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_renderer_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_evidence_smoke
```

Expected: 3/3, 8/8, 4/4 and 2/2 pass. Commit and rebuild release binaries before any further live attempt; all earlier observations contribute zero samples.

- [ ] **Step 7: Preserve sanitized diagnostics when final validation blocks**

Add a RED runner-source contract to the negative gate requiring `.blocked` summary/events copies. On validator failure, copy only the already-sanitized temp pair to the requested ignored paths with `.blocked` suffixes, then retain the original `validation_failed` exception. Passing evidence behavior is unchanged.

- [ ] **Step 8: Enforce semantic fact markers at the trusted assembler boundary with TDD**

Add a failing assembler smoke test proving that an otherwise valid semantic JSON response missing any exact `[fact:<stable_key>]` marker falls back with `CandidateInvalid` and leaves the deterministic draft unchanged. Pass the sanitized `SemanticRenderInput` into the assembler, require markers for every fact and durable reference stable key, and strengthen the semantic system contract with the same exact requirement. Keep schema, safety, size, range and benefit checks unchanged.

Run:

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_assembler_smoke
cargo test -p zen-agent-app --test v0192_m5_semantic_renderer_smoke
```

- [ ] **Step 9: Bind fault fallback qualification to the rollback gate with TDD**

First extend the negative harness with a valid all-success 32-event fixture that must PASS when its rollback proof is valid, plus source, state and rollback-script-digest mismatch cases that must BLOCK. Then update runner and validator so the runner executes the rollback gate before any paid request and writes `fault_matrix_source_sha`, `fault_matrix_gate_digest` and `fault_matrix_gate_state`; the validator binds all three to the frozen source and current rollback script. Set `fault_matrix_fallback_success_bps=10000` only from that passing proof, never from `fallback / fallback`.

Run:

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
```

- [ ] **Step 10: Commit the qualification correction and invalidate old observations**

Commit Steps 8–9 and require a clean worktree. The changed production prompt, assembler, validator and candidate-tree inputs invalidate every earlier preflight and formal observation; rebuild release binaries, then restart Task 3 at 0/3 and Task 4 at 0/32.

- [ ] **Step 11: Align the prompt with the existing payload-shape safety gate**

After a diagnostic live batch reports three consecutive `payload_shaped_output` fallbacks followed by breaker-open `digest_missing`, add a RED preflight contract assertion for `summary must be plain text, not a JSON object or array`. Strengthen only the semantic system contract; do not relax `PayloadShapedOutput`. Re-run the semantic preflight and assembler focused tests, commit, rebuild, and restart paid preflight at 0/3 using the formal `runtime_history` input shape. Each preflight summary must contain `[fact:runtime_history]` and must not be enclosed as an object or array.

If the negative-only instruction still yields a payload-shaped preflight response, stop that batch immediately and use one bounded diagnostic with a valid outer JSON/plain-text summary example. On success, add a generic `example.key` shape example to the production contract under a new RED assertion; require the model to replace it with every actual input stable key. Commit and restart again rather than relaxing the assembler.

If that generic positive example is not stable for 3/3, stop at the first failure. Test one final bounded strict prompt with Correct/Wrong shapes, a single-string requirement, marker-first ordering, and a ban on `{}` inside summary. Only if that diagnostic passes may the production contract adopt it under RED/GREEN tests and restart 0/3. A subsequent preflight failure rejects this exact route.

- [ ] **Step 12: Reject the unstable Qwen route and request one replacement decision**

If the final strict-contract preflight still returns `payload_shaped`, stop on that first call and permanently reject `Qwen/Qwen3-30B-A3B-Instruct-2507` for T14. Do not add JSON Schema to the bridge in this milestone, parse nested payloads, relax the assembler, or retry the route. Record the rejection and recommend exactly one replacement: `deepseek-ai/DeepSeek-V4-Flash` at USD `130000/280000` microdollars per million input/output tokens. Require explicit route confirmation before editing the ignored profile or issuing its paid preflight; after confirmation, restart at 0/3 with the strict production contract.

- [ ] **Step 13: Reject the incomplete-usage DeepSeek batch and preserve a safe terminal reason**

If the confirmed `deepseek-ai/DeepSeek-V4-Flash` route passes 3/3 preflight but any formal terminal observation has missing or non-integer usage, stop immediately and invalidate the whole batch. Do not resume after the last successful ordinal and do not estimate usage. Add a RED runner-source contract requiring `Safe-Terminal-Reason $record` and `Stop-Canary ('invalid_usage_' + $safeUsageReason)`, then whitelist only the canonical `SemanticFoldFallbackReason` values. For any success, unknown state or non-canonical reason, emit only `invalid_usage_unknown`.

Record the observed 21 successful terminals followed by the invalid-usage attempt at ordinal 22 against source `44275de6b8da6f99265a5740e9bcf327b6518f15`; no evidence from that batch is publishable. Permanently reject that exact route for T14 and recommend exactly one replacement: `Qwen/Qwen3-8B` at USD `60000/60000` microdollars per million input/output tokens. Require explicit confirmation before editing the ignored profile or issuing paid calls, then restart at 0/3 with the strict production contract.

- [x] **Step 14: Execute the explicitly authorized DeepSeek requalification once**

Treat the operator's explicit rerun request as a one-batch override of Step 13, without changing any threshold or inheriting prior samples. On frozen HEAD `9bb6035f690ebe26d543d632d21d649a1028a89a`, rebuild release, pass the negative and rollback gates, and execute a fresh 0/3 preflight followed by a fresh 0/32 formal batch only if preflight passes.

Observed result: preflight passed 3/3 at `4074/2260/1710 ms`, with complete usage and estimated costs `188/76/65` microdollars. The formal batch produced 10 consecutive `succeeded` terminals; ordinal 11 stopped as `invalid_usage_timeout`. Invalidate the whole batch, publish no evidence, issue no replacement request, and keep the exact DeepSeek route rejected for T14.

- [x] **Step 15: Approve policy v3 as the sole new-evidence procedure**

The operator superseded the prior route rejection and approved the design in `docs/superpowers/specs/2026-09-03-v0192-m5-t14-deepseek-timeout-rebaseline-design.md`. For every observation after this decision, use only `docs/superpowers/plans/2026-09-03-v0192-m5-t14-deepseek-timeout-rebaseline.md`: semantic timeout `30000 ms`, exactly 32 formal terminals, P50 `8000 ms`, P95 `12000 ms`, and unchanged usage, cost, safety, rollback, source-binding and release-default gates. All policy-v2 observations remain invalid.

---

### Task 3: Run the bounded paid preflight

**Files:**
- Modify, ignored: `target/v0.19.2-m5/profile/service.json`
- Modify, ignored: `target/v0.19.2-m5/profile/semantic-fold-cost-rate.json`

**Interfaces:**
- Consumes: `SILICONFLOW_API_KEY`, `https://api.siliconflow.cn/v1`, the explicitly confirmed exact replacement model and its documented USD rates.
- Produces: three non-persisted preflight verdicts; it produces no repository evidence.

- [ ] **Step 1: Verify the exact model remains in the provider catalog**

Issue authenticated `GET /v1/models` without printing the credential. Require exactly one returned ID equal to the confirmed replacement model; otherwise stop with `BLOCKED model_catalog_mismatch`.

- [ ] **Step 2: Execute exactly three representative requests**

For ordinals 1 through 3, issue an OpenAI-compatible chat completion with the existing semantic system contract, a public synthetic render input under 8192 UTF-8 bytes, and no tools. Measure elapsed time around the complete HTTP call; parse the response only in memory.

Expected per ordinal: status success, exact two-field semantic JSON, complete consistent usage, elapsed `<=12000`, and checked estimated cost `<=5000` microdollars. Stop at the first failure; do not execute extra probes.

- [ ] **Step 3: Configure the ignored qualification profile**

Set both `chat_model.model` and `semantic_fold.route_allowlist[0].model_id` to the confirmed replacement model. Set the rate manifest to the same exact model ID, `USD`, and its approved input/output rates. Read back and assert the three model identities agree and the semantic workspace remains exactly `default`.

---

### Task 4: Freeze source and execute the formal canary

**Files:**
- Read: `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1`
- Read: `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1`
- Create, ignored: `target/v0.19.2-m5/<run-id>/summary.json`
- Create, ignored: `target/v0.19.2-m5/<run-id>/events.jsonl`

**Interfaces:**
- Consumes: clean committed HEAD and the preflight-approved ignored profile.
- Produces: exactly 32 source-bound sanitized observations in ignored storage.

- [ ] **Step 1: Build and rerun the focused qualification-input gates**

```powershell
cargo build --release -p zen-agent-service -p zen-agent-cli
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
git status --short
```

Expected: release build and both scripts pass; diff check passes; worktree is clean.

The runner itself also executes the rollback gate before its first paid request and binds the PASS result, frozen source SHA and rollback-script digest into the sanitized summary.

- [ ] **Step 2: Run from 0/32 with the exact frozen HEAD**

```powershell
$env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
$sourceSha = git rev-parse HEAD
$runId = Get-Date -Format 'yyyyMMdd-HHmmss'
pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 -ProfileDir target/v0.19.2-m5/profile -WorkspaceId default -ExpectedSourceSha $sourceSha -OutputPath "target/v0.19.2-m5/$runId/summary.json" -EventsPath "target/v0.19.2-m5/$runId/events.jsonl"
```

Expected: progress reaches `terminal=32/32` and ends with `M5_SEMANTIC_FOLD_LIVE_CANARY_PASS`. Any other result is BLOCKED; do not collect replacement attempts.

---

### Task 5: Rehearse rollback and publish sanitized evidence

**Files:**
- Create: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json`
- Create: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl`

**Interfaces:**
- Consumes: the passing ignored pair and its `canary_source_sha`.
- Produces: committed T14 qualification evidence without enabling the release default.

- [ ] **Step 1: Rehearse rollback against the frozen source**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
```

Expected: `PASS` and no source changes.

- [ ] **Step 2: Copy only the sanitized pair and validate committed-evidence mode**

Copy the passing ignored summary/events to the two exact evidence paths, then run:

```powershell
$sourceSha = (Get-Content -Raw docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json | ConvertFrom-Json).canary_source_sha
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git diff --check
```

Expected: validator prints only `PASS`; only the two evidence paths are new.

- [ ] **Step 3: Commit T14 evidence**

```powershell
git add -- docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git commit -m "test(v0.19.2): qualify semantic fold canary"
git status --short
```

Expected: commit succeeds and the worktree is clean. T14 is complete; release default remains false.
