# V0.3.3-M2 Interrupt Resume Task Observation Consistency Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make session interrupt/resume behavior converge consistently across watch replay, session snapshots, task observation, approval pending state, cancel boundaries, and CLI/TUI rendering.

**Architecture:** Keep session/task/approval truth service-owned in `zen-agent-app` and exposed through the existing gRPC control plane. `WatchSessionEvents` remains the reconnect source for event-lane convergence, while `GetSession`, diagnostics, task, and approval APIs remain the snapshot sources for latest state; CLI/TUI only render and reduce those service-owned facts.

**Tech Stack:** Rust workspace, `tonic` gRPC service tests, `tokio`, existing `SessionRuntimeAppService`, `WatchSessionEvents`, task/approval stores, CLI smoke tests, and TUI smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m1-watch-session-events-reconnect-replay-contract-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`

## Current Code Baseline

- `crates/zen-agent-app/src/session_runtime.rs` already persists `SessionInterrupted` and `SessionResumed` runtime events.
- `submit_prompt_with_skills` rejects new prompts while a session is interrupted.
- `interrupt_and_resume_do_not_clear_pending_approval` already proves pending approvals survive interrupt/resume at app level.
- `grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor` already proves basic reconnect replay for interrupt/resume events.
- `GetSession`, `GetSessionDiagnostics`, `GetTask`, and approval snapshots already carry latest task and approval state.
- CLI commands already expose interrupt/resume and session inspection output.
- TUI snapshot rendering already reads interrupted state and task/approval panels from backend snapshots.
- TUI interactive event reduction currently handles task and approval events, but does not explicitly surface `SessionInterrupted` / `SessionResumed` in `InteractiveChatState::status_line`.

## M2 Scope

In scope:

- Explicit app-level contract for interrupt/resume preserving latest task and latest approval state.
- Service-level reconnect contract for replaying approval pending, interrupt, resume, and cancellation events from sequence cursors.
- Snapshot convergence after reconnect:
  - session lifecycle returns to `IDLE` after resume;
  - latest task remains `WAITING_APPROVAL` until approval/cancel resolution;
  - latest approval remains `PENDING` until approval/cancel resolution;
  - assistant stream text is not cleared by session interrupt/resume events alone.
- Boundary behavior for cancel while approval is pending and session is interrupted.
- CLI/TUI rendering of resume consistency without moving runtime truth into clients.

Out of scope:

- No new RPCs or proto fields.
- No new task states, approval states, provider surface, plugin runtime, MCP, browser, or voice.
- No scheduler redesign or long-running task orchestration.
- No M3 diagnostics expansion; use existing diagnostics and snapshots only.
- No change to provider/model capability contracts from `v0.3.2`.

## Contract Vocabulary

Use these values consistently:

- `SessionInterrupted` means the session rejects new prompts but does not clear latest task, approval, transcript, or assistant stream projection.
- `SessionResumed` means the session returns to `IDLE` and future prompts are accepted.
- Pending approval survives session interrupt/resume unless `RespondApproval` or `CancelTask` resolves it.
- Canceling a `WAITING_APPROVAL` task denies the pending approval, emits `ApprovalResolved`, transitions the task to `CANCELED`, and remains valid even if the session lifecycle is `INTERRUPTED`.
- Reconnect clients should combine replayed runtime events with fresh snapshots; clients must not infer task or approval truth locally.

## Task 1: Lock App Runtime Resume Consistency

**Files:**

- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Inspect: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`

**Step 1: Write app-level snapshot preservation test**

Add to `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`:

```rust
#[tokio::test]
async fn resumed_session_snapshot_preserves_latest_pending_task_and_approval() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service.interrupt_session(started.session_id.clone()).await?;
    service.resume_session(started.session_id.clone()).await?;

    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .get_task(waiting.task_id.clone())
        .await?
        .expect("task should exist");
    let approval = service
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval should exist"),
        )
        .await?
        .expect("approval should exist");
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(session.lifecycle_state, "IDLE");
    assert_eq!(session.latest_task_id.as_deref(), Some(waiting.task_id.as_str()));
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("WAITING_APPROVAL")
    );
    assert_eq!(
        session.latest_approval_request_id.as_deref(),
        waiting.approval_request_id.as_deref()
    );
    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("PENDING")
    );
    assert_eq!(task.lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(approval.approval_state, "PENDING");
    assert!(events.iter().any(|event| event.event_kind == "ApprovalRequired"));
    assert!(events.iter().any(|event| event.event_kind == "SessionInterrupted"));
    assert!(events.iter().any(|event| event.event_kind == "SessionResumed"));

    Ok(())
}
```

**Step 2: Run test to verify baseline**

Run:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke resumed_session_snapshot_preserves_latest_pending_task_and_approval -q
```

Expected: PASS if current app snapshot behavior is already stable; otherwise FAIL showing which latest task/approval field drifts.

**Step 3: Implement minimal app fix if needed**

If the test fails, update only `crates/zen-agent-app/src/session_runtime.rs`:

- Ensure `interrupt_session` and `resume_session` only update `SessionRecord.lifecycle_state`.
- Do not clear `latest_task_id`, `latest_approval_request_id`, or persisted task/approval records.
- Ensure `get_session` continues to build snapshots from `get_latest_task_for_session` and `get_latest_approval_for_session`.

Do not introduce new snapshot fields.

**Step 4: Add cancel-during-interrupt boundary test**

Add to `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`:

```rust
#[tokio::test]
async fn cancel_waiting_approval_task_while_interrupted_resolves_approval_and_survives_resume(
) -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "approval:deploy prod".to_owned(),
        )
        .await?;

    service.interrupt_session(started.session_id.clone()).await?;
    let canceled = service
        .cancel_task(waiting.task_id.clone(), "operator canceled while interrupted".to_owned())
        .await?;
    let resumed = service.resume_session(started.session_id.clone()).await?;
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let approval = service
        .get_approval_request(
            waiting
                .approval_request_id
                .clone()
                .expect("approval should exist"),
        )
        .await?
        .expect("approval should exist");

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(approval.approval_state, "DENIED");
    assert_eq!(resumed.lifecycle_state, "IDLE");
    assert_eq!(
        session.latest_task_lifecycle_state.as_deref(),
        Some("CANCELED")
    );
    assert_eq!(
        session.latest_approval_request_state.as_deref(),
        Some("DENIED")
    );

    Ok(())
}
```

**Step 5: Run app boundary test**

Run:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke cancel_waiting_approval_task_while_interrupted_resolves_approval_and_survives_resume -q
```

Expected: PASS or focused failure in `cancel_task` / latest snapshot update.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/tests/resume_interrupt_smoke.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: lock app resume task approval consistency"
```

## Task 2: Prove Service Reconnect Replay And Snapshot Convergence

**Files:**

- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Inspect: `bins/zen-agent-service/src/grpc.rs`
- Inspect: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write gRPC replay plus snapshot convergence test**

Add to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_reconnect_after_resume_preserves_pending_approval_snapshot() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut operator = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;

    let started = operator.start_session(StartSessionRequest {}).await?.into_inner();
    let submitted = operator
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();
    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state, "PENDING");

    let cursor_after_approval = submitted.runtime_event_count;
    operator
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;
    operator
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;

    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: cursor_after_approval,
            replay_limit: 8,
        })
        .await?
        .into_inner();

    let first = timeout(Duration::from_secs(2), stream.message())
        .await??
        .expect("interrupted event");
    let second = timeout(Duration::from_secs(2), stream.message())
        .await??
        .expect("resumed event");
    assert_eq!(first.event_type, "SessionInterrupted");
    assert_eq!(second.event_type, "SessionResumed");
    assert_eq!(first.replay_kind, "REPLAY");
    assert_eq!(second.replay_kind, "REPLAY");
    drop(stream);

    let fetched = operator
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(fetched.lifecycle_state, "IDLE");
    assert_eq!(fetched.latest_task_id, submitted.task_id);
    assert_eq!(fetched.latest_task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(fetched.latest_approval_request_id, submitted.approval_request_id);
    assert_eq!(fetched.latest_approval_request_state, "PENDING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_reconnect_after_resume_preserves_pending_approval_snapshot -q
```

Expected: PASS if service and app already converge; otherwise FAIL showing replay or snapshot drift.

**Step 3: Write cancel boundary gRPC test**

Add to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_cancel_pending_approval_while_interrupted_converges_after_resume() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut task = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session.start_session(StartSessionRequest {}).await?.into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();

    session
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;
    let canceled = task
        .cancel_task(CancelTaskRequest {
            task_id: submitted.task_id.clone(),
            note: "operator canceled while interrupted".to_owned(),
        })
        .await?
        .into_inner()
        .task
        .expect("task snapshot");
    let resumed = session
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    let fetched = session
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(canceled.latest_approval_request_state, "DENIED");
    assert_eq!(resumed.lifecycle_state, "IDLE");
    assert_eq!(fetched.latest_task_lifecycle_state, "CANCELED");
    assert_eq!(fetched.latest_approval_request_state, "DENIED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 4: Run cancel boundary test**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_cancel_pending_approval_while_interrupted_converges_after_resume -q
```

Expected: PASS or focused failure in gRPC mapping/snapshot propagation.

**Step 5: Implement minimal service/app fix if needed**

If either test fails:

- Prefer fixing `crates/zen-agent-app/src/session_runtime.rs` if the service is faithfully exposing incorrect app state.
- Fix `bins/zen-agent-service/src/grpc.rs` only if mapping omits already-correct app state.
- Do not add proto fields or client-owned reconciliation.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-service/src/grpc.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: prove grpc resume observation consistency"
```

## Task 3: Lock CLI Reconnect And Inspection Behavior

**Files:**

- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Inspect: `bins/zen-agent-cli/src/lib.rs`
- Inspect: `bins/zen-agent-cli/src/client.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write CLI inspect-after-resume test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[tokio::test]
async fn cli_inspect_session_after_resume_preserves_pending_approval_observation() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "approval:deploy prod").await?;

    zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;

    let output = zen_agent_cli::run_inspect_session_command(
        endpoint.clone(),
        session_id,
        0,
        32,
    )
    .await?;

    assert!(output.contains("state: IDLE"));
    assert!(output.contains("latest_task_state: WAITING_APPROVAL"));
    assert!(output.contains("latest_approval_state: PENDING"));
    assert!(output.contains("SessionInterrupted"));
    assert!(output.contains("SessionResumed"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run CLI inspect test**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_inspect_session_after_resume_preserves_pending_approval_observation -q
```

Expected: PASS if CLI is already a thin renderer of service diagnostics; otherwise FAIL on missing output.

**Step 3: Write CLI cancel boundary test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[tokio::test]
async fn cli_cancel_waiting_approval_while_interrupted_converges_after_resume() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id.clone(),
        "approval:deploy prod",
    )
    .await?;

    zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    let canceled = zen_agent_cli::run_cancel_task_command(
        endpoint.clone(),
        task_id.clone(),
        "operator canceled while interrupted".to_owned(),
    )
    .await?;
    zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    let inspected = zen_agent_cli::run_inspect_session_command(
        endpoint.clone(),
        session_id,
        0,
        32,
    )
    .await?;

    assert!(canceled.contains("state: CANCELED"));
    assert!(canceled.contains("latest_approval_request_state: DENIED"));
    assert!(inspected.contains("state: IDLE"));
    assert!(inspected.contains("latest_task_state: CANCELED"));
    assert!(inspected.contains("latest_approval_state: DENIED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 4: Run CLI boundary test**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_cancel_waiting_approval_while_interrupted_converges_after_resume -q
```

Expected: PASS or focused failure in existing CLI rendering.

**Step 5: Implement minimal CLI fix if needed**

If tests fail because output omits existing service-owned fields:

- Update `bins/zen-agent-cli/src/lib.rs`.
- Do not add CLI caches or local task/approval inference.
- Keep output line names consistent with existing `latest_task_state` and `latest_approval_state`.

**Step 6: Commit**

```bash
git add bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/client.rs
git commit -m "test: lock cli resume observation consistency"
```

## Task 4: Make TUI Interactive Event Reduction Resume-Aware

**Files:**

- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Inspect: `bins/zen-agent-tui/src/lib.rs`
- Inspect: `bins/zen-agent-tui/src/client.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write TUI reducer test for pending approval across interrupt/resume**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_chat_state_keeps_pending_approval_and_stream_text_across_interrupt_resume_events() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 2,
        event_type: "AssistantDelta".to_owned(),
        payload_json: r#"{"task_id":"task-1","delta_text":"partial","delta_index":0,"is_final_delta":false}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: r#"{"approval_request_id":"approval-1","task_id":"task-1","requested_action":"native.fs.write","reason":"requires approval","command":null,"path":"m2.txt","workspace_root":"E:/work","sandbox_profile_name":"WORKSPACE_WRITE","estimated_tool_units":1,"risk_reason":"writes file","pattern_key":"native.fs.write:m2.txt","operator_explanation":"file write requires approval"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "SessionInterrupted".to_owned(),
        payload_json: r#"{"reason":"operator request"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 5,
        event_type: "SessionResumed".to_owned(),
        payload_json: r#"{"resumed_from":"INTERRUPTED"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert_eq!(state.assistant_stream_text, "partial");
    assert_eq!(state.latest_approval_request_id.as_deref(), Some("approval-1"));
    assert_eq!(state.latest_approval_state.as_deref(), Some("PENDING"));
    assert_eq!(state.latest_task_id.as_deref(), Some("task-1"));
    assert_eq!(state.latest_task_state.as_deref(), Some("WAITING_APPROVAL"));
    assert_eq!(state.latest_sequence_no, 5);
    assert!(state.status_line.contains("session resumed"));
}
```

**Step 2: Run reducer test to verify current behavior**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_keeps_pending_approval_and_stream_text_across_interrupt_resume_events -q
```

Expected: FAIL because `ApprovalRequired` does not currently set latest task observation and `SessionInterrupted` / `SessionResumed` do not set a resume-aware status line.

**Step 3: Implement TUI reducer handling for approval task observation and session lifecycle events**

In `bins/zen-agent-tui/src/ui.rs`, inside the existing `"ApprovalRequired"` arm in `InteractiveChatState::apply_runtime_event`, set latest task observation from the service-owned event payload:

```rust
self.latest_task_id = value
    .get("task_id")
    .and_then(|text| text.as_str())
    .map(str::to_owned);
self.latest_task_state = Some("WAITING_APPROVAL".to_owned());
```

In `bins/zen-agent-tui/src/ui.rs`, inside `InteractiveChatState::apply_runtime_event`, add match arms:

```rust
"SessionInterrupted" => {
    let reason = value
        .get("reason")
        .and_then(|text| text.as_str())
        .unwrap_or("operator request");
    self.status_line = format!("session interrupted: {reason}");
}
"SessionResumed" => {
    let resumed_from = value
        .get("resumed_from")
        .and_then(|text| text.as_str())
        .unwrap_or("INTERRUPTED");
    self.status_line = format!("session resumed from {resumed_from}");
}
```

Do not clear `assistant_stream_text`, latest task, or latest approval in these arms.

**Step 4: Add TUI reconnect snapshot test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[tokio::test]
async fn tui_reconnect_after_resume_renders_pending_approval_from_backend_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    submit_prompt(endpoint.clone(), session_id.clone(), "approval:deploy prod").await?;
    interrupt_session(endpoint.clone(), session_id.clone()).await?;
    zen_agent_tui::client::resume_session(endpoint.clone(), session_id.clone()).await?;

    let rendered =
        zen_agent_tui::run_chat_once_for_test(endpoint.clone(), session_id, 120, 30).await?;

    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("ApprovalRequired"));
    assert!(rendered.contains("SessionResumed") || rendered.contains("IDLE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 5: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_keeps_pending_approval_and_stream_text_across_interrupt_resume_events -q
cargo test -p zen-agent-tui --test tui_smoke tui_reconnect_after_resume_renders_pending_approval_from_backend_snapshot -q
```

Expected: PASS after reducer update.

**Step 6: Commit**

```bash
git add bins/zen-agent-tui/tests/tui_smoke.rs bins/zen-agent-tui/src/ui.rs
git commit -m "feat: make tui resume event reduction explicit"
```

## Task 5: Document M2 Contract And Evidence

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Optional Create: `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-m2-resume-consistency-closure.md`

**Step 1: Update v0.3.3 M2 milestone**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`, under `V0.3.3-M2`, add:

```markdown
**实施计划：**

- [2026-05-08-v0-3-3-m2-interrupt-resume-task-observation-consistency-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-08-v0-3-3-m2-interrupt-resume-task-observation-consistency-implementation-plan.md)
```

**Step 2: Add operator guide resume consistency note**

In `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, add:

```markdown
### Interrupt / resume observation contract

Interrupting a session stops new prompt submission but does not clear latest task, latest approval, transcript, or watch replay history. Resuming returns the session lifecycle to `IDLE`; pending approvals remain `PENDING` until explicitly approved, denied, or canceled through task control. Operators should reconnect with `WatchSessionEvents` for event-lane replay and use session/task diagnostics for latest service-owned state.
```

**Step 3: Update known limitations only if residual limitations remain**

If implementation leaves any limitation, add it to `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`. Example:

```markdown
- Interrupt/resume consistency is snapshot-backed; clients that restart should fetch a fresh session or diagnostics snapshot after replaying runtime events.
```

Do not add this limitation if implementation and existing docs already cover it clearly.

**Step 4: Run documentation vocabulary check**

Run:

```bash
rg -n "Interrupt / resume observation contract|resume consistency|SessionInterrupted|SessionResumed|v0-3-3-m2" docs bins crates
```

Expected: M2 plan, milestone, tests, and operator docs use consistent vocabulary.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md docs/plans/v0.3/2026-05-08-v0-3-3-m2-interrupt-resume-task-observation-consistency-implementation-plan.md
git commit -m "docs: define v0.3.3 m2 resume consistency plan"
```

## Final Verification

Run focused tests:

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_reconnect_after_resume_preserves_pending_approval_snapshot -q
cargo test -p zen-agent-service --test grpc_smoke grpc_cancel_pending_approval_while_interrupted_converges_after_resume -q
cargo test -p zen-agent-cli --test cli_smoke cli_inspect_session_after_resume_preserves_pending_approval_observation -q
cargo test -p zen-agent-cli --test cli_smoke cli_cancel_waiting_approval_while_interrupted_converges_after_resume -q
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_keeps_pending_approval_and_stream_text_across_interrupt_resume_events -q
cargo test -p zen-agent-tui --test tui_smoke tui_reconnect_after_resume_renders_pending_approval_from_backend_snapshot -q
```

Then run M2 exit gate:

```bash
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: all commands pass.

## M2 Exit Criteria

- Interrupt blocks new prompt submission without clearing latest task, approval, transcript, or replay history.
- Resume returns lifecycle to `IDLE` while preserving pending approval and latest task observation.
- Reconnect replay after resume emits missed `SessionInterrupted` and `SessionResumed` events from the requested cursor.
- `GetSession`, diagnostics, CLI, and TUI converge on the same latest task and approval state after interrupt/resume.
- Canceling a waiting-approval task while interrupted resolves the approval and task consistently after resume.
- TUI event reduction surfaces session interrupt/resume without clearing assistant stream text or pending approval state.
- No new RPC/proto surface or client-owned runtime truth is introduced.
