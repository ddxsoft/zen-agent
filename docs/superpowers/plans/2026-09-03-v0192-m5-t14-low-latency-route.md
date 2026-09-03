# v0.19.2 M5-T14 Low-Latency Route Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unblock T14 by qualifying semantic fold on an exact SiliconFlow route that satisfies the already-frozen 3-second and usage/cost gates.

**Architecture:** Keep every committed M5 policy and validator threshold unchanged. Use three discarded, public-data-only provider probes to gate an ignored canary profile, then execute the existing source-bound 32-sample runner and publish only its sanitized evidence.

**Tech Stack:** PowerShell 7, SiliconFlow OpenAI-compatible API, Rust release binaries, SQLite-backed runtime evidence, Git.

## Global Constraints

- Execute sequentially on `master` without subagents or a worktree.
- Do not change the frozen `3000 ms`, P50 `1500 ms`, P95 `3000 ms`, per-attempt `5000` microdollars, total `160000` microdollars or exactly-32-attempt gates.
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

### Task 2: Run the bounded paid preflight

**Files:**
- Modify, ignored: `target/v0.19.2-m5/profile/service.json`
- Modify, ignored: `target/v0.19.2-m5/profile/semantic-fold-cost-rate.json`

**Interfaces:**
- Consumes: `SILICONFLOW_API_KEY`, `https://api.siliconflow.cn/v1`, the exact model `Qwen/Qwen3-30B-A3B-Instruct-2507`, and USD rates `90000/300000` microdollars per million tokens.
- Produces: three non-persisted preflight verdicts; it produces no repository evidence.

- [ ] **Step 1: Verify the exact model remains in the provider catalog**

Issue authenticated `GET /v1/models` without printing the credential. Require exactly one returned ID equal to `Qwen/Qwen3-30B-A3B-Instruct-2507`; otherwise stop with `BLOCKED model_catalog_mismatch`.

- [ ] **Step 2: Execute exactly three representative requests**

For ordinals 1 through 3, issue an OpenAI-compatible chat completion with the existing semantic system contract, a public synthetic render input under 8192 UTF-8 bytes, and no tools. Measure elapsed time around the complete HTTP call; parse the response only in memory.

Expected per ordinal: status success, exact two-field semantic JSON, complete consistent usage, elapsed `<=3000`, and checked estimated cost `<=5000` microdollars. Stop at the first failure; do not execute extra probes.

- [ ] **Step 3: Configure the ignored qualification profile**

Set both `chat_model.model` and `semantic_fold.route_allowlist[0].model_id` to `Qwen/Qwen3-30B-A3B-Instruct-2507`. Set the rate manifest model to that exact ID, currency to `USD`, and input/output rates to `90000`/`300000`. Read back and assert the three model identities agree and the semantic workspace remains exactly `default`.

---

### Task 3: Freeze source and execute the formal canary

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

- [ ] **Step 2: Run from 0/32 with the exact frozen HEAD**

```powershell
$env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
$sourceSha = git rev-parse HEAD
$runId = Get-Date -Format 'yyyyMMdd-HHmmss'
pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 -ProfileDir target/v0.19.2-m5/profile -WorkspaceId default -ExpectedSourceSha $sourceSha -OutputPath "target/v0.19.2-m5/$runId/summary.json" -EventsPath "target/v0.19.2-m5/$runId/events.jsonl"
```

Expected: progress reaches `terminal=32/32` and ends with `M5_SEMANTIC_FOLD_LIVE_CANARY_PASS`. Any other result is BLOCKED; do not collect replacement attempts.

---

### Task 4: Rehearse rollback and publish sanitized evidence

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
