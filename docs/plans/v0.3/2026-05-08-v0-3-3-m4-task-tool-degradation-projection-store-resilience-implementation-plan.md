# V0.3.3-M4 Task Tool Degradation Projection Store Resilience Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Prove that the existing `v0.3.1` tool outcome matrix and `v0.3.3-M3` diagnostics summaries remain stable after reconnect/resume, projection rebuild/reuse, and SQLite reopen.

**Architecture:** Keep task, tool, projection, and diagnostics truth service-owned in `zen-agent-app` and persisted through existing SQLite stores. M4 should add focused resilience tests first, then make only minimal fixes in `session_runtime`, `context_recovery`, and SQLite adapters if those tests expose drift. CLI/TUI/service changes are only needed if an already service-owned field is lost during reconnect or reopen.

**Tech Stack:** Rust workspace, `tokio`, `serde_json`, SQLite-backed `SessionRuntimeAppService`, `RuntimeEventStorePort`, `ContextProjectionStorePort`, `ToolRuntimeMatrixRow`, existing diagnostics snapshots, service gRPC smoke tests, CLI/TUI smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m3-operator-diagnostics-explainability-implementation-plan.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m4-high-risk-tool-failure-state-consistency-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

## Current Code Baseline

- `crates/zen-agent-domain/src/tool_call.rs` already exposes `ToolRuntimeMatrixRow`, `ToolRuntimeOutcome`, and `ToolRuntimeContractKind`.
- `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs` already covers model-requested tool failure and partial file read output.
- `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs` already covers `latest_tool_*`, `latest_failure_chain`, `latest_stuck_reason`, `latest_recovery_path`, and provider error summaries.
- `crates/zen-agent-app/tests/resume_interrupt_smoke.rs` already covers interrupt/resume around pending approval and persisted projection reuse after reopen.
- `crates/zen-agent-app/tests/compression_recovery_smoke.rs` already covers persisted projection reuse, rebuilt projection, degraded projection reads, and tool turns in projection recovery.
- `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs` already covers latest projection persistence and replacement across reopen.
- `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs` already covers ordered runtime replay, empty replay at latest cursor, and empty replay beyond latest cursor.

## M4 Scope

In scope:

- Add resilience tests proving tool failure and partial-output semantics survive service reopen, resume, reconnect replay, projection rebuild, and latest projection reuse.
- Verify diagnostics and transcript projections are derived from persisted runtime events after reopen rather than in-memory state.
- Tighten projection/store behavior only where a focused test exposes inconsistent replay or stale projection reuse.
- Document M4 completion status and residual limitations without expanding runtime surface.

Out of scope:

- No new tool family, provider surface, plugin runtime, browser, voice, MCP, or multi-channel ingress.
- No client-owned tool/task/diagnostics inference.
- No new debug channel outside existing runtime events, diagnostics snapshots, gRPC, CLI, and TUI.
- No attempt to implement a new sandbox subsystem; `sandbox_rejected` remains the matrix row for a future pre-execution sandbox gate.

## Contract Vocabulary To Preserve

- `latest tool: <tool> <OUTCOME> contract=<kind> not_executed=<bool>` remains the operator-facing tool outcome summary.
- `latest_failure_chain` explains terminal provider/tool failure using service-owned facts.
- `latest_stuck_reason` explains waiting approval or otherwise blocked task state.
- `latest_recovery_path` explains projection and memory recall state.
- `latest_replay_rebuild_source` explains whether prompt context came from persisted, rebuilt, or degraded projection state.
- `partial output` remains `SUCCEEDED` with visible `truncated`, `stdout_truncated`, or `stderr_truncated` flags.

## Task 1: Reopen Preserves Failed Tool Diagnostics And Transcript

**Files:**

- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs` only if the test fails
- Inspect: `crates/zen-agent-app/src/transcript_projection.rs`
- Inspect: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`

**Step 1: Write the failing reopen diagnostics test**

Add a test that creates a failed tool call, drops the service, reopens with the same database URL, and asserts diagnostics plus transcript still expose the same tool outcome contract.

```rust
#[tokio::test]
async fn reopened_session_preserves_failed_tool_diagnostics_and_transcript() -> Result<()> {
    let db_url = temp_db_url("m4-reopen-failed-tool");
    let service = zen_agent_app::build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    let _ = service
        .submit_prompt(started.session_id.clone(), "please call a failing tool".to_owned())
        .await
        .expect_err("failing tool should fail");
    drop(service);

    let reopened =
        zen_agent_app::build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    let diagnostics = reopened.inspect_session(started.session_id.clone(), 0, 64).await?;
    let transcript = reopened
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    assert_eq!(
        diagnostics.latest_tool_contract_kind.as_deref(),
        Some("tool_failed")
    );
    assert_eq!(diagnostics.latest_tool_not_executed, Some(false));
    assert!(diagnostics
        .latest_failure_chain
        .as_deref()
        .unwrap_or_default()
        .contains("contract=tool_failed"));
    assert!(transcript.items.iter().any(|item| {
        item.role.as_str() == "tool"
            && item.text.contains("tool_failed")
            && item.text.contains("not_executed")
    }));

    Ok(())
}
```

Use the existing `temp_db_url` helper in `diagnostics_runtime_smoke.rs`.

**Step 2: Run the test to verify failure or prove existing behavior**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke reopened_session_preserves_failed_tool_diagnostics_and_transcript -- --exact
```

Expected: FAIL if diagnostics or transcript projection still depends on in-memory state; PASS if M3 already made it fully persisted.

**Step 3: Implement the minimal fix if needed**

If the test fails, update `crates/zen-agent-app/src/session_runtime.rs` so `inspect_session` derives `latest_tool_*` and `latest_failure_chain` from `list_session_events_after(session_id, 0)` after reopen. If transcript fails, update `crates/zen-agent-app/src/transcript_projection.rs` so non-success `ToolCallCompleted` events remain transcript-visible after rebuild.

Do not add a new persistence table or client-side reconstruction.

**Step 4: Re-run the focused test**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke reopened_session_preserves_failed_tool_diagnostics_and_transcript -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/transcript_projection.rs
git commit -m "test: preserve failed tool diagnostics after reopen"
```

## Task 2: Resume After Terminal Failure Keeps Failure Terminal

**Files:**

- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs` only if the test fails
- Test: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`

**Step 1: Write the failing resume-after-failure test**

Add a test proving that interrupt/resume does not make a terminal failed task look runnable or waiting.

```rust
#[tokio::test]
async fn resume_after_terminal_tool_failure_preserves_failed_task_and_diagnostics() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-resume-after-failure");
    let service = zen_agent_app::build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    let _ = service
        .submit_prompt(started.session_id.clone(), "please call a failing tool".to_owned())
        .await
        .expect_err("failing tool should fail");
    service.interrupt_session(started.session_id.clone()).await?;
    drop(service);

    let reopened =
        zen_agent_app::build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    reopened.resume_session(started.session_id.clone()).await?;
    let session = reopened
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task_id = session.latest_task_id.clone().expect("latest task");
    let task = reopened.get_task(task_id).await?.expect("task");
    let diagnostics = reopened.inspect_session(started.session_id.clone(), 0, 64).await?;

    assert_eq!(session.lifecycle_state, "IDLE");
    assert_eq!(session.latest_task_lifecycle_state.as_deref(), Some("FAILED"));
    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    assert!(diagnostics.latest_stuck_reason.is_none());
    assert!(diagnostics
        .latest_failure_chain
        .as_deref()
        .unwrap_or_default()
        .contains("latest tool"));

    Ok(())
}
```

**Step 2: Run the test**

Run:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke resume_after_terminal_tool_failure_preserves_failed_task_and_diagnostics -- --exact
```

Expected: FAIL if `resume_session` clears latest task state or diagnostics; otherwise PASS.

**Step 3: Implement the minimal fix if needed**

If resume mutates task truth incorrectly, update only `resume_session` / session snapshot refresh logic in `crates/zen-agent-app/src/session_runtime.rs`. Resume may set the session lifecycle back to `IDLE`, but it must not rewrite terminal task state, approval state, tool outcome, or diagnostics history.

**Step 4: Re-run the focused test**

Run:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke resume_after_terminal_tool_failure_preserves_failed_task_and_diagnostics -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/resume_interrupt_smoke.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: preserve terminal tool failure across resume"
```

## Task 3: Projection Rebuild Includes Tool Failure And Partial Output Semantics

**Files:**

- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Modify: `crates/zen-agent-app/src/context_recovery.rs` only if the test fails
- Modify: `crates/zen-agent-app/src/transcript_projection.rs` only if the test fails
- Test: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`

**Step 1: Write the failing projection rebuild test**

Add a test that forces prompt context rebuild from runtime events after a failed tool and a partial-output tool, with an empty projection store. The rebuilt context must keep both semantics visible.

```rust
#[tokio::test]
async fn projection_rebuild_preserves_failed_and_partial_tool_semantics() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-tool-rebuild");
    let workspace = unique_workspace("m4-tool-rebuild-workspace")?;
    std::fs::write(workspace.join("large.txt"), "x".repeat(70_000))?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
            &db_url,
            workspace,
            zen_agent_adapters::StubChatModel,
        )
        .await?;
    let started = service.start_session().await?;

    let _ = service
        .submit_prompt(started.session_id.clone(), "please call a failing tool".to_owned())
        .await
        .expect_err("failing tool should fail");
    let _ = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.read {\"path\":\"large.txt\"}".to_owned(),
        )
        .await?;

    let event_store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let prompt_context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &SessionId(Uuid::parse_str(&started.session_id)?),
        &started.workspace_id,
        &event_store,
        &EmptyProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;

    let rebuilt = prompt_context.compressed_block.as_deref().unwrap_or_default();
    assert_eq!(prompt_context.projection_source, "rebuilt");
    assert!(rebuilt.contains("tool_failed"));
    assert!(rebuilt.contains("not_executed"));
    assert!(rebuilt.contains("truncated"));

    Ok(())
}
```

If imports are missing, add `use zen_agent_adapters::{SqliteRuntimeStateStore, StubChatModel};` and pass `StubChatModel` directly instead of the fully qualified path.

**Step 2: Run the test**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke projection_rebuild_preserves_failed_and_partial_tool_semantics -- --exact
```

Expected: FAIL if rebuild drops non-success tool transcript or partial flags; otherwise PASS.

**Step 3: Implement the minimal fix if needed**

If the rebuilt projection misses tool semantics, update the event-to-transcript path used by `load_or_rebuild_session_prompt_context`. Keep the payload source as persisted `ToolCallCompleted` runtime events. Do not invent a second tool outcome projection.

**Step 4: Re-run the focused test**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke projection_rebuild_preserves_failed_and_partial_tool_semantics -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/compression_recovery_smoke.rs crates/zen-agent-app/src/context_recovery.rs crates/zen-agent-app/src/transcript_projection.rs
git commit -m "test: preserve tool degradation semantics in projection rebuild"
```

## Task 4: Latest Projection Reuse Does Not Hide New Tail Failure

**Files:**

- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Modify: `crates/zen-agent-app/src/context_recovery.rs` only if the test fails
- Test: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`

**Step 1: Write the failing tail replay test**

Add a test that creates a persisted projection, appends a failed tool after the projection, reopens, and verifies the prompt context uses the persisted projection plus tail replay rather than hiding the failure.

```rust
#[tokio::test]
async fn latest_projection_reuse_replays_tail_tool_failure_after_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-tail-tool-failure");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    let _ = service
        .submit_prompt(started.session_id.clone(), "please call a failing tool".to_owned())
        .await
        .expect_err("tail tool failure should fail");
    drop(service);

    let reopened =
        zen_agent_app::build_projection_read_test_service_with_database_url(&db_url).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(captured[0].content.contains("projection=persisted"));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("tool_failed")));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("not_executed")));

    Ok(())
}
```

**Step 2: Run the test**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke latest_projection_reuse_replays_tail_tool_failure_after_reopen -- --exact
```

Expected: FAIL if latest projection reuse skips tail runtime events; otherwise PASS.

**Step 3: Implement the minimal fix if needed**

If tail events are missing, update `load_or_rebuild_session_prompt_context` so persisted projection reuse always loads events after `through_sequence_no`. The tail replay should include tool events, task terminal events, assistant messages, and approval outcomes.

**Step 4: Re-run the focused test**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke latest_projection_reuse_replays_tail_tool_failure_after_reopen -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/compression_recovery_smoke.rs crates/zen-agent-app/src/context_recovery.rs
git commit -m "test: replay tail tool failure after projection reuse"
```

## Task 5: SQLite Stores Round Trip Tool Outcome And Projection Boundaries

**Files:**

- Modify: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs` only if the test fails
- Modify: `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs` only if the test fails
- Test: adapter smoke tests

**Step 1: Add runtime event payload round-trip test**

In `sqlite_runtime_event_store_smoke.rs`, add a test that persists `ToolCallCompleted` payload JSON containing `FAILED`, `tool_failed`, and `not_executed=false`, reopens, and asserts the JSON is byte-for-byte unchanged enough for diagnostics projection.

```rust
#[tokio::test]
async fn sqlite_runtime_event_store_round_trips_tool_outcome_payload_after_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-tool-outcome-event");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            workspace_id: "workspace-1".to_owned(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let output_json = serde_json::json!({
        "contract_kind": "tool_failed",
        "not_executed": false,
        "message": "tool execution failed"
    })
    .to_string();
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::ToolCallCompleted,
            payload_json: serde_json::to_string(&zen_agent_domain::ToolCallCompletedPayload {
                task_id: "task-1".to_owned(),
                tool_call_id: "tool-call-1".to_owned(),
                tool_name: "native.fs.write".to_owned(),
                outcome: "FAILED".to_owned(),
                output_json,
            })?,
            recorded_at: now,
        })
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let events = reopened.list_session_events_after(&session_id, 0).await?;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, RuntimeEventKind::ToolCallCompleted);
    assert!(events[0].payload_json.contains("\"FAILED\""));
    assert!(events[0].payload_json.contains("tool_failed"));
    assert!(events[0].payload_json.contains("not_executed"));

    Ok(())
}
```

**Step 2: Add projection boundary test**

In `sqlite_context_projection_smoke.rs`, add a test that stores a projection with `source_first_sequence_no`, `source_last_sequence_no`, `source_event_count`, and `through_sequence_no`, reopens, and asserts all boundaries are stable.

```rust
#[tokio::test]
async fn sqlite_projection_boundaries_survive_reopen_for_tail_replay() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-projection-boundaries");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let now = OffsetDateTime::now_utc();

    store.create_session(session.clone()).await?;
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            12,
            34,
            23,
            "threshold_exceeded".to_owned(),
            "COMPRESSED CONTEXT".to_owned(),
            now,
        ))
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection = reopened
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection");

    assert_eq!(projection.through_sequence_no, 34);
    assert_eq!(projection.source_first_sequence_no, 12);
    assert_eq!(projection.source_last_sequence_no, 34);
    assert_eq!(projection.source_event_count, 23);

    Ok(())
}
```

**Step 3: Run adapter tests**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke sqlite_runtime_event_store_round_trips_tool_outcome_payload_after_reopen -- --exact
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke sqlite_projection_boundaries_survive_reopen_for_tail_replay -- --exact
```

Expected: PASS unless a store mapping bug exists.

**Step 4: Implement minimal adapter fix if needed**

If payloads or projection boundaries drift, fix only the affected SQLite mapping functions:

- `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs`

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs crates/zen-agent-adapters/src/sqlite/context_projection_store.rs
git commit -m "test: preserve tool and projection store semantics across reopen"
```

## Task 6: Reconnect Surfaces Same Degradation Facts Through Service CLI TUI

**Files:**

- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs` only if the service drops fields
- Modify: `bins/zen-agent-cli/src/lib.rs` only if CLI rendering drops fields
- Modify: `bins/zen-agent-tui/src/ui.rs` only if TUI rendering drops fields

**Step 1: Add focused gRPC reconnect test**

Add a service smoke test that creates a failed tool event, reconnects `WatchSessionEvents` from before the failure, and asserts the replay includes the same `ToolCallCompleted` payload plus diagnostics fields.

Use the existing watch test helpers in `bins/zen-agent-service/tests/grpc_smoke.rs`.

Expected assertions:

```rust
assert!(replayed_events.iter().any(|event| {
    event.event_type == "ToolCallCompleted"
        && event.payload_json.contains("\"FAILED\"")
        && event.payload_json.contains("tool_failed")
}));
assert_eq!(diagnostics.latest_tool_outcome, "FAILED");
assert_eq!(diagnostics.latest_tool_contract_kind, "tool_failed");
assert!(diagnostics.latest_failure_chain.contains("latest tool"));
```

**Step 2: Add CLI inspect-session regression**

Extend `inspect_session_command_renders_latest_tool_outcome_contract` or add a new test that runs `inspect-session` after a failure and service reconnect/reopen path if the helpers make that practical.

Expected CLI text:

```text
latest tool: <tool> FAILED contract=tool_failed not_executed=false
latest_failure_chain: latest tool:
```

**Step 3: Add TUI backend snapshot/render regression**

Add or extend a TUI smoke test so a backend snapshot with failed tool outcome and failure chain renders both facts after reconnect-style snapshot refresh.

Expected TUI text:

```text
latest tool
tool_failed
latest_failure_chain
```

**Step 4: Run focused tests**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS. If a client drops fields, fix rendering or gRPC mapping only; do not move diagnostics derivation into clients.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-tui/src/ui.rs
git commit -m "test: preserve degradation diagnostics through reconnect clients"
```

## Task 7: Document M4 Contract And Update Milestone Status

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Create or Modify: this plan file

**Step 1: Add implementation-plan reference under V0.3.3-M4**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`, under `V0.3.3-M4`, add:

```markdown
**实施计划：**

- [2026-05-08-v0-3-3-m4-task-tool-degradation-projection-store-resilience-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-08-v0-3-3-m4-task-tool-degradation-projection-store-resilience-implementation-plan.md)
```

Do not mark M4 complete until all M4 acceptance evidence passes.

**Step 2: Update operator guide**

Add a short M4 note explaining that tool degradation facts should remain stable after reconnect/resume/reopen:

```markdown
For `v0.3.3-M4`, treat `latest tool`, `latest_failure_chain`, `latest_recovery_path`, and transcript tool items as the same contract before and after reconnect, resume, projection rebuild, or SQLite reopen. A partial output remains successful; inspect `truncated`, `stdout_truncated`, or `stderr_truncated` in the tool output when diagnosing reduced output.
```

**Step 3: Update known limitations if still true**

Keep or add:

```markdown
- `sandbox_rejected` is still a reserved outcome row for a future pre-execution sandbox gate. Current executor-discovered sandbox or capability failures may still surface as `tool_failed`; `v0.3.3-M4` verifies this remains consistent across reconnect/resume/reopen, but does not add a new sandbox subsystem.
```

**Step 4: Run vocabulary check**

Run:

```bash
rg -n "V0.3.3-M4|latest tool|latest_failure_chain|latest_recovery_path|latest_replay_rebuild_source|sandbox_rejected|projection=re" docs crates bins
```

Expected: M4 vocabulary is present in plan, docs, tests, and renderers with no conflicting client-owned wording.

**Step 5: Commit**

```bash
git add docs/plans/v0.3/2026-05-08-v0-3-3-m4-task-tool-degradation-projection-store-resilience-implementation-plan.md docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "docs: define v0.3.3 m4 degradation resilience plan"
```

## Final M4 Verification

Run focused acceptance evidence:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: all PASS.

Then run the milestone exit gate:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
```

Expected: all PASS.

Run full workspace once before handing off to M5:

```bash
cargo test -q
```

Expected: PASS.

## M4 Completion Criteria

`V0.3.3-M4` is complete when all of the following are true:

- Failed tool outcomes are still visible in diagnostics and transcript after SQLite reopen.
- Resume after terminal tool failure preserves terminal task state and failure diagnostics.
- Projection rebuild preserves failed tool and partial-output semantics.
- Persisted projection reuse replays tail events after `through_sequence_no`, including tool failures after the projection boundary.
- SQLite runtime event store round-trips tool outcome payloads across reopen.
- SQLite context projection store round-trips lifecycle boundaries needed for tail replay.
- gRPC watch reconnect, CLI inspect, and TUI diagnostics preserve service-owned degradation facts without client-owned inference.
- Existing `v0.3.3-M3` diagnostics summaries and `v0.3.1-M4` outcome matrix tests still pass.

## Handoff To V0.3.3-M5

Leave these items for release closure:

- Mark M4 implementation status only after the acceptance evidence is recorded.
- Roll M1-M4 evidence into v0.3.3 release closure.
- Freeze residual limitations around sandbox rejection and projection degradation.
- Run final `cargo test -q` for release smoke.
