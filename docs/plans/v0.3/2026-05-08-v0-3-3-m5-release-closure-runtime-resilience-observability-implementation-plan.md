# V0.3.3-M5 Release Closure Runtime Resilience Observability Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Freeze `v0.3.3` runtime resilience, reconnect/resume consistency, diagnostics explainability, degradation semantics, operator evidence, and residual limitations into release-closure docs and smoke tests.

**Architecture:** Treat `V0.3.3-M1` through `V0.3.3-M4` as already implemented service-owned runtime contracts. M5 should not add new product surface; it records the closed contract, verifies the already implemented Rust smoke coverage, and prevents docs/clients from drifting into client-owned runtime truth.

**Tech Stack:** Rust workspace, `cargo test`, `zen-agent-service` release smoke tests, docs contract smoke tests, existing app/adapters/service/CLI/TUI smoke tests, Markdown release docs under `docs/architecture/v0.3/` and operator docs under `docs/operations/`.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m1-watch-session-events-reconnect-replay-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m2-interrupt-resume-task-observation-consistency-implementation-plan.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m3-operator-diagnostics-explainability-implementation-plan.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m4-task-tool-degradation-projection-store-resilience-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`
- `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

## Current Implemented Baseline

- `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs` includes `reopened_session_preserves_failed_tool_diagnostics_and_transcript`.
- `crates/zen-agent-app/tests/resume_interrupt_smoke.rs` includes `resume_after_terminal_tool_failure_preserves_failed_task_and_diagnostics`.
- `crates/zen-agent-app/tests/compression_recovery_smoke.rs` includes `projection_rebuild_preserves_failed_and_partial_tool_semantics` and `latest_projection_reuse_replays_tail_tool_failure_after_reopen`.
- `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs` includes `sqlite_runtime_event_store_round_trips_tool_outcome_payload_after_reopen`.
- `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs` includes `sqlite_projection_boundaries_survive_reopen_for_tail_replay`.
- `bins/zen-agent-service/tests/grpc_smoke.rs` includes `grpc_reconnect_replays_failed_tool_degradation_and_diagnostics`.
- `bins/zen-agent-tui/tests/tui_smoke.rs` includes `tui_chat_workflow_renders_failed_tool_degradation_after_snapshot_refresh`.
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md` already documents M3 diagnostics vocabulary.
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md` already records the current `sandbox_rejected` boundary.

## M5 Scope

In scope:

- Add and link the `v0.3.3` release closure artifact.
- Mark `V0.3.3-M1` through `V0.3.3-M4` as implemented only after focused evidence is captured.
- Add doc-contract tests so release closure, roadmap, operator guide, and known limitations keep the same runtime vocabulary.
- Add one release-validation smoke that exercises the user-visible M3/M4 facts through the service and CLI path.
- Run focused M1-M4 evidence and full workspace release smoke.

Out of scope:

- No new tool family, provider surface, plugin runtime, MCP, browser, voice, or multi-channel ingress.
- No schema changes unless a release smoke exposes a real persistence mismatch.
- No client-side inference for reconnect, task, tool, diagnostics, provider, or projection truth.
- No new sandbox subsystem; `sandbox_rejected` remains the reserved pre-execution sandbox-gate contract kind.

## Contract Vocabulary To Freeze

- `WatchSessionEvents` reconnect/replay remains cursor-based and service-owned.
- `resume_session` may return a session to `IDLE`, but must not rewrite terminal task truth or pending approval truth.
- `latest_failure_chain`, `latest_stuck_reason`, `latest_recovery_path`, and `latest_replay_rebuild_source` are service-owned diagnostics summaries.
- `latest tool: <tool> <OUTCOME> contract=<kind> not_executed=<bool>` is the operator-facing tool outcome line.
- `projection=persisted`, `projection=rebuilt`, and degraded projection wording must stay consistent between diagnostics, prompt context, CLI, and TUI.
- Partial output remains `SUCCEEDED` with `truncated`, `stdout_truncated`, or `stderr_truncated`; it must not be documented as a failed tool.

## Task 1: Link M5 Plan And Freeze Milestone Status

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`

**Step 1: Add the M5 implementation-plan link**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`, under `### V0.3.3-M5`, add:

```markdown
**实施计划：**

- [2026-05-08-v0-3-3-m5-release-closure-runtime-resilience-observability-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-08-v0-3-3-m5-release-closure-runtime-resilience-observability-implementation-plan.md)
```

**Step 2: Add implementation-status summaries**

In the same milestone document, add status paragraphs:

```markdown
**实施状态：** 已落地。Watch reconnect/replay、cursor replay、empty replay、duplicate replay 和 bounded replay 已通过 service-owned runtime events 验证；CLI/TUI 只消费 service event lane，不持有 reconnect truth。
```

Use that form for M1, M2, M4, and M5. Keep M5 status as `待发布冻结` until all tests in this plan pass.

**Step 3: Add the release closure artifact link**

Under the M5 section, add:

```markdown
**Release closure：**

- [2026-05-08-zen-agent-v0.3.3-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md)
```

It is acceptable for this link to point at the document created in Task 2 before Task 2 is implemented.

**Step 4: Update parent v0.3 planning docs**

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`, update the `v0.3.3` status block to mention:

```markdown
**状态：** `v0.3.3` 已进入 M5 release closure；M1-M4 runtime resilience evidence 已落地，M5 负责冻结 release closure、operator evidence 和 residual limitations。
```

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`, add a short closure sentence near the `v0.3.3 Runtime Resilience And Observability Hardening` section:

```markdown
`v0.3.3` closure freezes reconnect/replay, interrupt/resume, operator diagnostics, and task/tool degradation resilience as stability contracts; it does not expand the runtime surface.
```

**Step 5: Run a focused docs vocabulary check**

Run:

```bash
rg -n "V0.3.3-M5|v0.3.3.*release closure|runtime resilience|latest_failure_chain|latest_replay_rebuild_source|sandbox_rejected" docs/architecture/v0.3 docs/operations
```

Expected: M5 plan and status wording are linked from roadmap docs; runtime vocabulary appears without conflicting ownership wording.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md docs/plans/v0.3/2026-05-08-v0-3-3-m5-release-closure-runtime-resilience-observability-implementation-plan.md
git commit -m "docs: define v0.3.3 m5 release closure plan"
```

## Task 2: Create V0.3.3 Release Closure Document

**Files:**

- Create: `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md`
- Inspect: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`
- Inspect: `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`

**Step 1: Create the release closure doc**

Create `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md`:

```markdown
# Zen Agent v0.3.3 Release Closure

## Purpose

冻结 `zen-agent v0.3.3` 的 runtime resilience、reconnect/resume consistency、operator diagnostics、task/tool degradation resilience、operator evidence、残余限制和回滚边界。`v0.3.3` 不扩大产品 surface，只把 `v0.3`、`v0.3.1` 和 `v0.3.2` 已有合同在长时间运行、断线重连、异常恢复和 operator 判因路径上做成发布冻结基线。

## Closed Release Contract

`v0.3.3` 发布前必须满足：

- `WatchSessionEvents` reconnect/replay/cursor semantics 由 service-owned runtime events 和 cursor 模型决定
- interrupt/resume 后 session、latest task、latest approval、transcript 和 watch replay 收敛到同一 service truth
- diagnostics 暴露 `latest_failure_chain`、`latest_stuck_reason`、`latest_recovery_path` 和 `latest_replay_rebuild_source`
- provider failure、tool failure、approval pending、projection recovery 和 memory recall/write 通过同一 inspect-session surface 可解释
- task/tool degradation 沿用 `v0.3.1` outcome matrix，并在 reconnect/resume/projection rebuild/SQLite reopen 后保持稳定
- failed tool、terminal task failure、partial output、latest projection reuse tail replay 和 SQLite projection boundaries 均有回归测试
- gRPC、CLI 和 TUI 只转发或渲染 service-owned facts，不拥有 reconnect、task、tool、provider、diagnostics 或 projection truth
- residual limitations 明确记录，尤其是 `sandbox_rejected` 仍是 future pre-execution sandbox gate 的合同位
- `cargo test -q` 全 workspace 通过

## Milestone Evidence

| Milestone | Closed Contract | Required Evidence |
|------|------|------|
| `V0.3.3-M1` | WatchSessionEvents reconnect/replay contract | `cargo test -p zen-agent-service --test grpc_smoke streaming_watch_smoke -q`; `cargo test -p zen-agent-cli --test cli_smoke -q`; `cargo test -p zen-agent-tui --test tui_smoke -q` |
| `V0.3.3-M2` | interrupt/resume/task observation consistency | `cargo test -p zen-agent-app --test resume_interrupt_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke -q`; `cargo test -p zen-agent-cli --test cli_smoke -q`; `cargo test -p zen-agent-tui --test tui_smoke -q` |
| `V0.3.3-M3` | operator diagnostics explainability | `cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q`; `cargo test -p zen-agent-proto --test proto_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke -q`; `cargo test -p zen-agent-cli --test cli_smoke -q`; `cargo test -p zen-agent-tui --test tui_smoke -q` |
| `V0.3.3-M4` | task/tool degradation projection/store resilience | `cargo test -p zen-agent-app --test tool_turn_loop_smoke -q`; `cargo test -p zen-agent-app --test compression_recovery_smoke -q`; `cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q`; `cargo test -p zen-agent-app --test resume_interrupt_smoke -q`; `cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q`; `cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke -q`; `cargo test -p zen-agent-cli --test cli_smoke -q`; `cargo test -p zen-agent-tui --test tui_smoke -q` |
| `V0.3.3-M5` | release docs, evidence, limitations, and final smoke closure | `cargo test -p zen-agent-service --test release_closure_smoke -q`; `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q`; `cargo test -q` |

## Operator Evidence

Operators should be able to verify `v0.3.3` through existing `v0.3` entry points:

- `zen-agent-cli watch-events <session-id>` replays persisted runtime events after reconnect from a cursor
- `zen-agent-cli interrupt-session <session-id>` and `zen-agent-cli resume-session <session-id>` preserve latest task, approval, transcript, and diagnostics truth
- `zen-agent-cli inspect-session <session-id>` shows `latest_failure_chain`, `latest_stuck_reason`, `latest_recovery_path`, and `latest_replay_rebuild_source`
- non-success tool outcomes show `latest tool: <tool> FAILED contract=tool_failed not_executed=false` or the matching approval/policy contract
- partial output remains successful while exposing `truncated`, `stdout_truncated`, or `stderr_truncated`
- TUI session/chat views render the same service-owned diagnostics and tool degradation facts after snapshot refresh

## Residual Limitations

- `v0.3.3` does not add MCP, ACP, browser, voice, plugin marketplace, persistent shell, SSH, Docker, Modal, Daytona, Singularity, provider fallback routing, or multi-channel ingress.
- `sandbox_rejected` remains an outcome contract kind for future pre-execution sandbox gates; current executor-discovered sandbox/capability failures still surface as `tool_failed`.
- `latest_failure_chain`, `latest_stuck_reason`, `latest_recovery_path`, and `latest_replay_rebuild_source` are compact operator summaries, not a full provenance graph or new scheduler.
- CLI/TUI remain thin clients and must not become owners of runtime truth.

## Rollback Boundary

- Rolling back release docs must not remove runtime event cursor semantics, diagnostics summary fields, tool outcome vocabulary, provider diagnostics vocabulary, or projection boundary evidence.
- If `v0.3.3` release smoke fails, fall back to the `v0.3.2` provider-contract path and `v0.3.1` tool/memory contract path while preserving persisted runtime events and diagnostics schema.
- Do not bypass a failed release gate by making CLI/TUI read SQLite, provider adapters, tool executors, or projection stores directly.

## Verification Status

- pending until focused M1-M4 evidence, docs contract smoke, release closure smoke, and `cargo test -q` pass
```

**Step 2: Run markdown vocabulary check**

Run:

```bash
rg -n "Closed Release Contract|Milestone Evidence|Operator Evidence|Residual Limitations|Rollback Boundary|Verification Status|latest_failure_chain|sandbox_rejected" docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md
```

Expected: all release closure sections and frozen vocabulary are present.

**Step 3: Commit**

```bash
git add docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md
git commit -m "docs: add v0.3.3 release closure"
```

## Task 3: Update Operator Guide And Known Limitations For V0.3.3

**Files:**

- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

**Step 1: Add v0.3.3 operator validation guidance**

In `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, after the M3 diagnostics explanation, add:

```markdown
### v0.3.3 Runtime Resilience Evidence

For `v0.3.3` release validation, use the same service-owned entry points before and after reconnect/resume:

- `watch-events` should replay persisted runtime events from the requested cursor without CLI/TUI local reconstruction.
- `inspect-session` should keep `latest_failure_chain`, `latest_stuck_reason`, `latest_recovery_path`, and `latest_replay_rebuild_source` stable after reconnect or SQLite reopen.
- Failed tool outcomes should still render as `latest tool: <tool> FAILED contract=tool_failed not_executed=false`.
- Partial output remains `SUCCEEDED`; inspect `truncated`, `stdout_truncated`, or `stderr_truncated` in the tool output instead of treating it as a failed tool.
- Projection recovery should explain whether the prompt context came from persisted, rebuilt, or degraded projection state.
```

**Step 2: Add v0.3.3 release validation commands**

Extend the release validation command block with:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```

**Step 3: Update known limitations**

In `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`, add:

```markdown
- `v0.3.3` freezes reconnect/resume, diagnostics, projection rebuild/reuse, and task/tool degradation resilience as stability contracts. It does not add a new scheduler, replay protocol, projection store, or client-side recovery owner.
```

Keep the existing `sandbox_rejected` limitation. Do not rewrite it into a completed sandbox feature.

**Step 4: Run docs vocabulary check**

Run:

```bash
rg -n "v0.3.3 Runtime Resilience Evidence|latest tool:|partial output|sandbox_rejected|client-side recovery owner" docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
```

Expected: the guide documents operator validation and the limitations document preserves non-goals.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "docs: document v0.3.3 runtime resilience closure"
```

## Task 4: Add Docs Contract Smoke For V0.3.3 Closure

**Files:**

- Modify: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`
- Test: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

**Step 1: Write the failing docs contract test**

Add this test:

```rust
#[test]
fn v0_3_3_release_closure_links_resilience_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md");
    let roadmap = read_workspace_file(
        "docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.3.3-M1"));
    assert!(closure.contains("V0.3.3-M4"));
    assert!(closure.contains("latest_failure_chain"));
    assert!(closure.contains("latest_replay_rebuild_source"));
    assert!(closure.contains("sandbox_rejected"));
    assert!(roadmap.contains(
        "2026-05-08-v0-3-3-m5-release-closure-runtime-resilience-observability-implementation-plan.md"
    ));
    assert!(roadmap.contains("2026-05-08-zen-agent-v0.3.3-release-closure.md"));
    assert!(design.contains("v0.3.3` closure freezes"));
    assert!(operator.contains("v0.3.3 Runtime Resilience Evidence"));
    assert!(operator.contains("latest tool:"));
    assert!(limitations.contains("v0.3.3"));
    assert!(limitations.contains("client-side recovery owner"));
}
```

**Step 2: Run the test to verify it fails before docs are complete**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke v0_3_3_release_closure_links_resilience_evidence_limitations_and_contracts -- --exact
```

Expected: FAIL until Tasks 1-3 have landed.

**Step 3: Complete any missing docs linkage**

If the test fails, update only the docs named in the assertion. Do not weaken the test unless the vocabulary is factually wrong.

**Step 4: Re-run the focused docs contract test**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke v0_3_3_release_closure_links_resilience_evidence_limitations_and_contracts -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase5_release_contract_smoke.rs docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "test: freeze v0.3.3 release closure docs"
```

## Task 5: Add Release Closure Smoke For Runtime Resilience Evidence

**Files:**

- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs` only if service mapping drops already-owned fields
- Modify: `bins/zen-agent-cli/src/lib.rs` only if CLI rendering drops already-owned fields
- Test: `bins/zen-agent-service/tests/release_closure_smoke.rs`

**Step 1: Write the failing release validation smoke**

In `bins/zen-agent-service/tests/release_closure_smoke.rs`, add:

```rust
#[tokio::test]
async fn v0_3_3_release_validation_covers_resilience_diagnostics_and_degradation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_v0_3_profile(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let _ = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "please call a failing tool".to_owned(),
    )
    .await
    .expect_err("failing tool should fail during release validation");

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 64)
            .await?;
    assert!(diagnostics.contains("latest_failure_chain"));
    assert!(diagnostics.contains("latest tool:"));
    assert!(diagnostics.contains("FAILED"));
    assert!(diagnostics.contains("contract=tool_failed"));
    assert!(diagnostics.contains("not_executed=false"));

    let watch =
        zen_agent_cli::run_watch_events_command(endpoint.clone(), session_id.clone(), 0, 64, 64)
            .await?;
    assert!(watch.contains("ToolCallCompleted"));
    assert!(watch.contains("tool_failed"));

    let resumed = zen_agent_cli::run_resume_session_command(endpoint, session_id).await?;
    assert!(resumed.contains("lifecycle_state: IDLE"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

If `run_watch_events_command` or `run_resume_session_command` has a different helper signature, inspect existing CLI smoke tests and adapt to the existing helper instead of introducing a new command path.

**Step 2: Run the focused release smoke**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke v0_3_3_release_validation_covers_resilience_diagnostics_and_degradation -- --exact
```

Expected: FAIL only if the smoke reveals missing helper wiring or dropped fields.

**Step 3: Implement minimal wiring fix if needed**

If fields are missing, fix only the mapping/rendering path:

- `bins/zen-agent-service/src/grpc.rs` for gRPC response mapping
- `bins/zen-agent-cli/src/lib.rs` for CLI rendering

Do not move diagnostics derivation into the client.

**Step 4: Re-run the focused release smoke**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke v0_3_3_release_validation_covers_resilience_diagnostics_and_degradation -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/release_closure_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-cli/src/lib.rs
git commit -m "test: add v0.3.3 runtime resilience release smoke"
```

## Task 6: Run Focused M1-M4 Release Evidence

**Files:**

- No source changes expected
- Inspect failures in the affected test/source files only if a command fails

**Step 1: Run M1 evidence**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke streaming_watch_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 2: Run M2 evidence**

Run:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 3: Run M3 evidence**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 4: Run M4 evidence**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 5: Record evidence in release closure**

After all focused evidence passes, update `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md`:

```markdown
## Verification Status

2026-05-08 release verification passed:

- focused v0.3.3 resilience tests passed: `grpc_smoke`, `resume_interrupt_smoke`, `diagnostics_runtime_smoke`, `compression_recovery_smoke`, `tool_turn_loop_smoke`, SQLite runtime/projection smoke, CLI smoke, TUI smoke, and proto smoke
- docs contract smoke passed: `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q`
- release closure smoke passed: `cargo test -p zen-agent-service --test release_closure_smoke -q`
- full workspace smoke passed: `cargo test -q`
- residual limitations remain documented in `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
```

Do not add this passed status until Task 7 has also passed.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md
git commit -m "docs: record v0.3.3 focused release evidence"
```

## Task 7: Run Final Release Gate

**Files:**

- Modify docs only if verification status needs final adjustment

**Step 1: Run docs and release smoke**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
cargo test -p zen-agent-service --test release_closure_smoke -q
```

Expected: PASS.

**Step 2: Run full workspace smoke**

Run:

```bash
cargo test -q
```

Expected: PASS.

**Step 3: Mark M5 complete**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`, update M5 status:

```markdown
**实施状态：** 已落地。`v0.3.3` release closure 已冻结 reconnect/replay、interrupt/resume、operator diagnostics 和 task/tool degradation resilience；operator guide、known limitations、docs contract smoke、release closure smoke 和 full workspace smoke 已形成发布证据。
```

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`, update the `v0.3.3` status from in-closure to completed.

**Step 4: Commit final closure**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md
git commit -m "docs: close v0.3.3 release"
```

## Final M5 Verification

Run the final release gate once more after the final docs commit:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -q
```

Expected: all PASS.

## M5 Completion Criteria

`V0.3.3-M5` is complete when all of the following are true:

- `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md` exists and freezes contract, evidence, limitations, rollback boundary, and verification status.
- `V0.3.3-M5` links to this implementation plan from the v0.3.3 roadmap.
- Parent v0.3 design and milestones identify `v0.3.3` as closed runtime resilience and observability hardening, not a new surface expansion.
- Operator guide documents how to validate reconnect/resume, diagnostics, projection recovery, failed tool, and partial output behavior.
- Known limitations keep `sandbox_rejected`, no-new-surface, and thin-client ownership boundaries explicit.
- Docs contract smoke protects the v0.3.3 closure vocabulary.
- Release closure smoke proves the user-visible CLI/service path exposes degradation diagnostics and replay evidence.
- Focused M1-M4 evidence and final `cargo test -q` pass.
