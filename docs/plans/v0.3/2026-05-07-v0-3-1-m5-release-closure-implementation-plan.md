# V0.3.1-M5 Release Closure Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Freeze the `v0.3.1` stability-hardening release boundary, operator evidence, residual limitations, and release smoke after M1-M4 have landed.

**Architecture:** M5 is a release-closure milestone, not a runtime expansion milestone. Keep all session, task, memory, recovery, approval, tool, and diagnostics truth service-owned; use docs and smoke tests to prove that the already-implemented M1-M4 contracts are stable and visible through existing diagnostics, CLI, TUI, and release documentation.

**Tech Stack:** Rust workspace, existing `zen-agent-service` release/documentation smoke tests, `cargo test`, Markdown architecture and operations docs, existing `v0.3.1` M1-M4 implementation plans, service-owned diagnostics, CLI/TUI thin clients.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m1-compression-policy-recovery-projection-lifecycle-implementation-plan.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m2-memory-explainability-long-session-degradation-implementation-plan.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m3-approval-tool-assistant-outcome-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m4-high-risk-tool-failure-state-consistency-implementation-plan.md`

## Implemented Baseline To Preserve

The current code already shows the M1-M4 contracts that M5 must freeze:

- M1 compression/recovery vocabulary and lifecycle: `CompressionTriggerReason`, `ProjectionLifecycleSource`, rebuilt/persisted/degraded recovery tests, SQLite latest-projection metadata tests.
- M2 memory explainability: `MemoryRuntimeState`, `MemoryFailureCategory`, memory recall/write diagnostics, long-session memory degradation priority tests.
- M3 tool outcome contract: `ToolRuntimeOutcome`, `ToolRuntimeContractKind`, denial/rejection/failure transcript-visible and assistant-visible behavior.
- M4 failure-state consistency: `ToolRuntimeMatrixRow`, `latest_tool_*` diagnostics, gRPC fields `21-25`, CLI/TUI rendering, denial/rejection/timeout/executor failure/post-approval failure/partial-output tests.

M5 must not add provider surface, tool families, client-owned runtime truth, new database tables, MCP/browser/voice/plugin runtime, or a full release automation system.

## M5 Scope

In scope:

- Add a `v0.3.1` release closure document that records closed contracts, evidence commands, residual limitations, and rollback boundary.
- Update `v0.3` design and roadmap docs so `v0.3.1` is represented as frozen stability hardening, not open-ended scope.
- Update operator guide and known limitations with final `v0.3.1` evidence and explicit residual limitations.
- Add a small docs contract smoke test so release closure docs cannot drift silently.
- Run focused M1-M4 evidence and one full workspace release smoke.

Out of scope:

- No runtime API additions.
- No protobuf changes.
- No new CLI/TUI commands.
- No new provider/router/fallback behavior.
- No new tool execution backend.
- No attempt to complete `v0.3.2` or `v0.3.3`.

## Task 1: Add v0.3.1 Release Closure Document

**Files:**

- Create: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`
- Test: no code test yet

**Step 1: Create the release closure document**

Create `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`:

```markdown
# Zen Agent v0.3.1 Release Closure

## Purpose

冻结 `zen-agent v0.3.1` 的稳定性深化合同、operator evidence、已知限制和回滚边界。`v0.3.1` 不扩大产品 surface，只把 `v0.3` 已有 memory/recovery 与 approval/tool runtime contract 做成更稳定、更可解释、更少返工的长期运行基线。

## Closed Release Contract

`v0.3.1` 发布前必须满足：

- compression trigger reason、projection lifecycle source 和 recovery rebuild/degraded semantics 使用稳定命名
- recovery diagnostics 能区分 persisted、rebuilt、degraded projection，并保留 source range、through sequence、event count 和 reason
- memory recall/write success、skipped、degraded、failed 路径在 diagnostics 与 context signal note 中可解释
- 长会话优先保持 compression/recovery continuity，再对 memory recall/write failure 做非终止退化
- approval denied、policy rejected、sandbox rejected、tool failed、tool succeeded 的 outcome vocabulary 稳定
- denial、policy rejection、timeout、executor failure、post-approval failure 和 partial output 都有基础一致性测试
- `latest_tool_*` diagnostics 由 service 从 persisted runtime events 投影，gRPC/CLI/TUI 只传递和展示这些字段
- residual limitations 明确记录，尤其是当前 `sandbox_rejected` 仍是 future pre-execution sandbox gate 的合同位
- `cargo test -q` 全 workspace 通过

## Milestone Evidence

| Milestone | Closed Contract | Required Evidence |
|------|------|------|
| `V0.3.1-M1` | compression policy and recovery projection lifecycle | `cargo test -p zen-agent-app --test compression_recovery_smoke -q`; `cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q` |
| `V0.3.1-M2` | memory explainability and long-session degradation | `cargo test -p zen-agent-app --test memory_context_smoke -q`; `cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q` |
| `V0.3.1-M3` | approval/tool/assistant outcome contract | `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke -q` |
| `V0.3.1-M4` | high-risk tool failure-state consistency | `cargo test -p zen-agent-app --test tool_turn_loop_smoke -q`; `cargo test -p zen-agent-cli --test cli_smoke -q`; `cargo test -p zen-agent-tui --test tui_smoke -q` |
| `V0.3.1-M5` | release docs, evidence, and limitations closure | docs contract smoke; `cargo test -q` |

## Operator Evidence

Operators should be able to verify `v0.3.1` through existing `v0.3` entry points:

- `zen-agent-cli inspect-session <session-id>` shows `context:`, `memory recall:`, `memory write:`, `compression:`, `recovery:`, and `latest tool:`
- non-success tool outcomes show `contract=<approval_denied|policy_rejected|sandbox_rejected|tool_failed>` and `not_executed=<true|false>`
- partial output remains a successful tool outcome while native tool output exposes `truncated`, `stdout_truncated`, or `stderr_truncated`
- TUI session diagnostics and live chat activity render service-owned tool outcome diagnostics without reading SQLite directly

## Residual Limitations

- `v0.3.1` does not add MCP, ACP, browser, voice, plugin marketplace, persistent shell, SSH, Docker, Modal, Daytona, Singularity, or provider fallback routing.
- `sandbox_rejected` is frozen as an outcome contract kind for future pre-execution sandbox gates; current executor-discovered sandbox/capability failures still surface as `tool_failed`.
- Memory remains a local substrate; no external memory provider, semantic vector recall, multi-user namespace, or team governance is included.
- CLI/TUI remain thin clients and must not become owners of runtime truth.

## Rollback Boundary

- Rolling back release docs must not remove runtime event fields, memory/recovery diagnostics, tool outcome vocabulary, or `latest_tool_*` gRPC fields that M1-M4 already introduced.
- If `v0.3.1` release smoke fails, fall back to the `v0.3` operator path while preserving persisted runtime events and diagnostics schema.
- Do not bypass a failed release gate by making CLI/TUI read SQLite, tool executors, provider adapters, or projection stores directly.

## Verification Status

Fill this section only after M5 verification runs:

- focused M1-M4 release evidence: pending
- docs contract smoke: pending
- `cargo test -q`: pending
```

**Step 2: Review the closure document for scope creep**

Run:

```bash
rg "MCP|browser|voice|provider fallback|SQLite directly|pending" docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md
```

Expected: only residual limitation, rollback, and verification-status references appear.

**Step 3: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md
git commit -m "docs: add v0.3.1 release closure"
```

## Task 2: Update v0.3 Design And Roadmap Status

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- Test: no code test yet

**Step 1: Add release closure link to v0.3.1 roadmap**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`, under `V0.3.1-M5`, add:

```markdown
**实施计划：**

- [2026-05-07-v0-3-1-m5-release-closure-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-07-v0-3-1-m5-release-closure-implementation-plan.md)
```

After the M5 acceptance evidence, add:

```markdown
**Release closure：**

- [2026-05-07-zen-agent-v0.3.1-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md)
```

**Step 2: Add implementation status after verification**

Only after all M5 verification commands pass, add this under `V0.3.1-M5`:

```markdown
**Implementation status:** Completed after M1-M4 focused evidence, docs contract smoke, operator limitations review, and full `cargo test -q` passed.
```

Do not add this line before the verification pass.

**Step 3: Update v0.3 design post-release section**

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`, update the `v0.3.1 Stability Hardening` section with:

```markdown
`v0.3.1` closure freezes the memory/recovery lifecycle vocabulary, memory recall/write explainability, approval/tool/assistant outcome contract, and high-risk tool failure-state matrix. Later `v0.3.2` and `v0.3.3` work must treat those contracts as baselines rather than reopening their ownership model.
```

Keep this as a status paragraph, not a new capability list.

**Step 4: Update v0.3 milestone post-release roadmap**

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`, under `### v0.3.1：稳定性深化版`, add:

```markdown
**Release closure：**

- [2026-05-07-zen-agent-v0.3.1-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md)
```

After verification passes, add a short status line:

```markdown
**状态：** `v0.3.1` 已完成 release closure；后续 `v0.3.2`/`v0.3.3` 复用其 memory/recovery 和 tool outcome contract。
```

**Step 5: Run docs consistency search**

Run:

```bash
rg "v0.3.1-release-closure|v0-3-1-m5-release-closure|v0.3.1` closure|状态：" docs/architecture/v0.3
```

Expected: the new closure document, M5 implementation plan link, and v0.3 post-release roadmap references appear.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md
git commit -m "docs: freeze v0.3.1 roadmap status"
```

## Task 3: Finalize Operator Evidence And Residual Limitations

**Files:**

- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Test: no code test yet

**Step 1: Add v0.3.1 operator evidence subsection**

In `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, after the existing `Approval Safety` failure-state inspection bullets, add:

```markdown
### v0.3.1 Stability Evidence

For `v0.3.1` release validation, use the existing `v0.3` commands and verify these additional facts:

- `inspect-session` reports stable memory recall/write states: `OK`, `SKIPPED`, `DEGRADED`, or `FAILED`
- `inspect-session` reports recovery projection state: `PERSISTED`, `REBUILT`, `DEGRADED`, or `NONE`
- `inspect-session` reports latest tool outcome through service-owned fields, for example `latest tool: native.fs.write FAILED contract=tool_failed not_executed=false`
- TUI diagnostics and chat activity render the same service-owned tool outcome contract instead of inferring it locally
```

**Step 2: Add v0.3.1 release validation commands**

In the `Release Validation Commands` block, include the focused M1-M4 evidence before full workspace smoke:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -q
```

Keep existing `v0.3` release validation commands if they are still useful; do not delete them unless they are exact duplicates.

**Step 3: Tighten known limitations for v0.3.1**

In `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`, ensure these bullets exist:

```markdown
- `v0.3.1` freezes memory/recovery and tool outcome contracts; it does not add semantic/vector memory recall, external memory providers, or model-generated memory summarization.
- `latest_tool_*` diagnostics are service-owned projections from runtime events; CLI/TUI must not read SQLite or infer task/tool truth locally.
- `sandbox_rejected` is part of the outcome matrix for future pre-execution sandbox gates. Current executor-discovered sandbox/capability failures still surface as `tool_failed`.
```

Do not remove existing v0.3 limitations.

**Step 4: Run operations docs search**

Run:

```bash
rg "v0.3.1|latest tool|latest_tool|sandbox_rejected|semantic/vector|SQLite" docs/operations
```

Expected: operator guide contains evidence commands and latest-tool examples; known limitations contain residual limitations.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "docs: finalize v0.3.1 operator evidence"
```

## Task 4: Add Release Documentation Contract Smoke

**Files:**

- Modify: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`
- Test: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

**Step 1: Write the failing docs contract test**

Add this test to `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`:

```rust
#[test]
fn v0_3_1_release_closure_links_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md");
    let roadmap = read_workspace_file(
        "docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.3.1-M1"));
    assert!(closure.contains("V0.3.1-M4"));
    assert!(closure.contains("latest_tool_*"));
    assert!(closure.contains("sandbox_rejected"));
    assert!(roadmap.contains("2026-05-07-v0-3-1-m5-release-closure-implementation-plan.md"));
    assert!(roadmap.contains("2026-05-07-zen-agent-v0.3.1-release-closure.md"));
    assert!(design.contains("v0.3.1` closure freezes"));
    assert!(operator.contains("v0.3.1 Stability Evidence"));
    assert!(operator.contains("latest tool:"));
    assert!(limitations.contains("latest_tool_*"));
    assert!(limitations.contains("semantic/vector memory recall"));
}
```

**Step 2: Run the test to verify it fails until docs are complete**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke v0_3_1_release_closure_links_evidence_limitations_and_contracts -- --exact
```

Expected: FAIL until Tasks 1-3 docs are complete.

**Step 3: Fix docs only**

If the test fails, fix the referenced docs. Do not weaken the assertions unless the wording is wrong and another stable phrase better captures the same contract.

**Step 4: Run phase5 docs smoke**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase5_release_contract_smoke.rs
git commit -m "test: lock v0.3.1 release docs contract"
```

## Task 5: Run Focused M1-M4 Release Evidence

**Files:**

- Test only; no source edits expected

**Step 1: Run M1 evidence**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```

Expected: PASS.

**Step 2: Run M2 evidence**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 3: Run M3 evidence**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 4: Run M4 evidence**

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: PASS.

**Step 5: Record any failures before fixing**

If a test fails, record:

```markdown
- command:
- failing test:
- observed error:
- likely owner:
- whether this blocks M5:
```

Fix only regressions in the already-frozen M1-M4 scope. Do not use M5 to add new runtime behavior.

**Step 6: Commit only if fixes were required**

```bash
git add <fixed-files>
git commit -m "fix: restore v0.3.1 release evidence"
```

Skip this commit if no fixes were required.

## Task 6: Run Full Workspace Smoke And Mark Release Closure Complete

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`
- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Test: full workspace

**Step 1: Run full workspace release smoke**

Run:

```bash
cargo test -q
```

Expected: PASS.

If this times out, rerun with a longer command timeout before declaring release confidence.

**Step 2: Update closure verification status**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`, replace:

```markdown
- focused M1-M4 release evidence: pending
- docs contract smoke: pending
- `cargo test -q`: pending
```

with:

```markdown
- focused M1-M4 release evidence passed: compression/recovery, SQLite projection, memory context, diagnostics, tool approval, tool turn loop, gRPC, CLI, TUI, proto, and domain outcome smoke
- docs contract smoke passed: `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q`
- full workspace smoke passed: `cargo test -q`
- residual limitations remain documented in `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
```

**Step 3: Add final M5 implementation status**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`, add:

```markdown
**Implementation status:** Completed after M1-M4 focused evidence, docs contract smoke, operator limitations review, and full `cargo test -q` passed.
```

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`, add or finalize:

```markdown
**状态：** `v0.3.1` 已完成 release closure；后续 `v0.3.2`/`v0.3.3` 复用其 memory/recovery 和 tool outcome contract。
```

**Step 4: Run docs smoke again**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md
git commit -m "docs: close v0.3.1 release"
```

## Final M5 Verification

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -q
```

Expected: all PASS.

## Completion Criteria

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md` exists and freezes closed release contract, milestone evidence, operator evidence, residual limitations, rollback boundary, and verification status.
- `v0.3` design and milestone docs link to `v0.3.1` release closure and describe `v0.3.1` as frozen stability hardening.
- `v0.3.1` roadmap links this M5 implementation plan and the release closure document.
- Operator guide documents `v0.3.1` memory/recovery and latest-tool evidence.
- Known limitations explicitly state what `v0.3.1` does not include and preserve the `sandbox_rejected` boundary.
- Docs contract smoke passes.
- Focused M1-M4 evidence passes.
- `cargo test -q` passes.
