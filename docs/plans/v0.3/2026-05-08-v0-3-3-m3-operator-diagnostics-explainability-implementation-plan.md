# V0.3.3-M3 Operator Diagnostics Explainability Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make session and task diagnostics easier to explain by composing the existing recovery, provider, memory, approval, task, and tool facts into stable operator-facing summaries across app, gRPC, CLI, and TUI.

**Architecture:** Keep diagnostics truth service-owned in `zen-agent-app`. Derive explainability summaries from existing runtime events, task state, approval state, provider errors, memory/recovery projections, and tool outcome contracts; expose them through the existing diagnostics snapshots and gRPC replies; let CLI and TUI render those service-owned summaries without inventing local state. Prefer additive snapshot fields and mapping updates over new RPCs.

**Tech Stack:** Rust workspace, `tokio`, existing `SessionDiagnosticsSnapshot` / `TaskDiagnosticsSnapshot`, `tonic` gRPC tests, CLI smoke tests, TUI smoke tests, and the current diagnostics renderers in `zen-agent-cli` and `zen-agent-tui`.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m1-watch-session-events-reconnect-replay-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m2-interrupt-resume-task-observation-consistency-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`

## Current Code Baseline

- `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs` already proves the service exposes context pressure, memory recall/write, recovery projection, latest tool outcome, and provider error facts.
- `crates/zen-agent-app/src/session_runtime.rs` already computes `latest_context_pressure_state`, `memory_recall_state`, `memory_write_state`, `recovery_projection_state`, `latest_provider_error_*`, `latest_tool_*`, `latest_approval`, and `latest_background_job`.
- `bins/zen-agent-service/src/grpc.rs` already maps `GetSessionDiagnostics` and `GetTaskDiagnostics` from the app snapshots into gRPC replies.
- `bins/zen-agent-cli/src/lib.rs` already formats diagnostics and task/session inspection output from service-owned snapshots.
- `bins/zen-agent-tui/src/ui.rs` already renders session diagnostics, task diagnostics, and chat diagnostics from backend snapshots.
- Existing smoke tests already cover M3-adjacent facts such as `memory_recall_state`, `memory_write_state`, `recovery_projection_state`, `latest_tool_outcome`, and provider error notes.

## M3 Scope

In scope:

- Derive operator-facing explainability summaries from existing diagnostics facts.
- Keep session diagnostics and task diagnostics consistent on naming, ordering, and precedence across app, service, CLI, and TUI.
- Surface a stable explanation for degraded, stalled, rebuilding, or recovered states without moving runtime truth into clients.
- Keep resume / reconnect state unchanged; M3 only improves explanation of what the runtime is already doing.

Out of scope:

- No new RPC families, no new task or approval states, no provider/router expansion, no MCP/browser/voice, and no scheduler redesign.
- No client-owned inference of truth beyond rendering service-owned summaries.
- No rewrite of the underlying memory, compression, recovery, or tool execution subsystems.

## Contract Vocabulary

Use these values consistently:

- `latest_failure_chain` means the ordered service-owned explanation of the most recent failure path.
- `latest_stuck_reason` means the immediate reason a session or task is not progressing.
- `latest_recovery_path` means the service-owned recovery mode or projection path currently in effect.
- `latest_replay_rebuild_source` means whether a view was reconstructed from replay, snapshot, or a fresh live observation.
- `provider_error:` keeps the normalized category / provider / model / note shape already frozen in `v0.3.2`.
- `latest tool:` keeps the service-owned tool outcome contract already frozen in `v0.3.1`.

## Task 1: Lock App Diagnostics Explainability Summaries

**Files:**

- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Inspect: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Inspect: `crates/zen-agent-app/tests/session_runtime_smoke.rs` if it exists in this branch

**Step 1: Write the failing app diagnostics tests**

Add focused tests that assert the app exposes the new operator summaries when the existing runtime facts already indicate a failure, stall, or recovery path. Keep the assertions concrete and user-facing, for example:

- provider timeout plus tool failure should yield a stable `latest_failure_chain`
- a waiting-approval task should yield a stable `latest_stuck_reason`
- a recovered compression or memory state should yield a stable `latest_recovery_path`

Prefer the current `diagnostics_runtime_smoke.rs` fixture style and reuse the service builders already in that file.

**Step 2: Run the tests to verify they fail**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: at least one focused failure showing the explainability summary is missing or inconsistent.

**Step 3: Implement minimal app-side derivation**

Update only `crates/zen-agent-app/src/session_runtime.rs` so the new summaries are derived from existing runtime facts and stored in the existing diagnostics snapshots. Do not add duplicate sources of truth. Derive from:

- latest provider error classification
- latest task / approval state
- latest memory and recovery projection state
- latest tool outcome and tool contract kind
- latest background job state when it is the reason a task is stalled or completed

**Step 4: Run the app tests again**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: add app diagnostics explainability summaries"
```

## Task 2: Map Explainability Through gRPC Diagnostics Replies

**Files:**

- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Inspect: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`

**Step 1: Write the failing service diagnostics tests**

Add gRPC smoke tests that confirm `GetSessionDiagnostics` and `GetTaskDiagnostics` return the new summaries with the same values the app computed. Cover at least:

- a provider timeout / unknown provider error path
- a waiting-approval or canceled task path
- a recovery / rebuild path

Reuse the existing `DiagnosticsControlClient` and `TaskControlClient` fixtures.

**Step 2: Run the service diagnostics tests to verify failure**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_m3_recovery_state -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_returns_latest_tool_outcome_contract -q
```

Expected: the new explainability assertions fail until the mapping is added.

**Step 3: Implement minimal gRPC mapping**

Update `bins/zen-agent-service/src/grpc.rs` so the new diagnostics snapshot fields are forwarded unchanged from the app layer. Only touch `control_plane.proto` if the current diagnostics replies cannot carry the summaries without it.

**Step 4: Re-run the gRPC tests**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_m3_recovery_state -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_returns_latest_tool_outcome_contract -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-service/src/grpc.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto
git commit -m "test: map diagnostics explainability through grpc"
```

## Task 3: Render Explainability in CLI and TUI

**Files:**

- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Inspect: `bins/zen-agent-cli/src/client.rs`
- Inspect: `bins/zen-agent-tui/src/client.rs`

**Step 1: Write the failing CLI diagnostics formatter test**

Add a CLI smoke test that asserts `format_diagnostics` or `inspect-session` includes the new explainability summaries alongside the existing provider error, memory, recovery, and tool contract lines.

**Step 2: Write the failing TUI diagnostics renderer test**

Add a TUI smoke test that asserts the session diagnostics screen and task diagnostics screen both expose the same summaries, and that the panels still fit the fixed viewport sizes used by the smoke tests.

**Step 3: Run the CLI and TUI tests to verify failure**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_status_formats_m3_context_memory_recovery_diagnostics -q
cargo test -p zen-agent-cli --test cli_smoke inspect_session_command_renders_latest_tool_outcome_contract -q
cargo test -p zen-agent-tui --test tui_smoke tui_session_diagnostics_renders_latest_tool_outcome_contract -q
cargo test -p zen-agent-tui --test tui_smoke chat_screen_renders_m3_context_memory_and_recovery_diagnostics -q
```

Expected: the new explainability assertions fail until the renderers are updated.

**Step 4: Implement only rendering changes**

Update `bins/zen-agent-cli/src/lib.rs` and `bins/zen-agent-tui/src/ui.rs` so the summaries render in a stable order and remain thin client output. Do not add client-side inference beyond string formatting.

**Step 5: Re-run the CLI and TUI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-tui/tests/tui_smoke.rs bins/zen-agent-tui/src/ui.rs
git commit -m "feat: render diagnostics explainability across cli and tui"
```

## Task 4: Document M3 Contract And Residual Limits

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

**Step 1: Update the milestone and operator docs**

Record the M3 implementation plan in the milestone document and add a short operator note that explains:

- what `latest_failure_chain` means
- what `latest_stuck_reason` means
- how to read the existing `provider_error:` and `latest tool:` lines alongside the new summaries

**Step 2: Update known limitations only if any remain**

If the implementation leaves any residual gap, capture it explicitly in `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`. Do not invent a limitation if the summaries are fully covered.

**Step 3: Run a vocabulary check**

Run:

```bash
rg -n "latest_failure_chain|latest_stuck_reason|latest_recovery_path|latest_replay_rebuild_source|provider_error:|latest tool:" docs bins crates
```

Expected: the new vocabulary appears consistently in the plan, docs, and tests.

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md docs/plans/v0.3/2026-05-08-v0-3-3-m3-operator-diagnostics-explainability-implementation-plan.md
git commit -m "docs: define v0.3.3 m3 diagnostics explainability plan"
```

## Final Verification

Run focused tests:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Then run the M3 exit gate:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: all commands pass.

## M3 Exit Criteria

- Session diagnostics can explain degraded, stalled, rebuilding, or recovered state using stable service-owned summaries.
- Task diagnostics expose the same explanation vocabulary when the task is the unit that is stuck or failed.
- gRPC, CLI, and TUI preserve those summaries without inventing local truth.
- Existing provider, tool, memory, and recovery facts remain the source of truth; M3 only composes them into a better operator explanation.
- No new client-owned inference path is introduced.
