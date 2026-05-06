# V0.3-M1 Streaming Runtime Contract Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Promote the existing persisted runtime events and watch RPCs into a stable realtime runtime contract for assistant, model, tool, approval, task, diagnostics, cursor replay, and reconnect behavior.

**Architecture:** Keep `zen-agent-service` as the only runtime owner and keep CLI/TUI as thin gRPC clients. M1 extends the service-owned event stream and persistence contract first, then maps that contract through app diagnostics and gRPC watch streams. Do not implement M2 interactive TUI/CLI controls, provider routing, memory compression, or shell safety hardening in this milestone.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `prost`, `sqlx/sqlite`, existing `SessionRuntimeAppService`, existing runtime/task event stores, existing gRPC control-plane services.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/operations/2026-05-06-zen-agent-v0.2-operator-guide.md`
- `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`

## Current Code Baseline

The codebase already has these M1-adjacent pieces:

- `RuntimeEventRecord` includes `sequence_no`, `event_kind`, `payload_json`, and `recorded_at`.
- `RuntimeEventStorePort` supports `list_session_events_after(session_id, after_sequence_no)`.
- SQLite runtime event storage persists and replays events ordered by `sequence_no`.
- `SessionControl.WatchSessionEvents` and `TaskControl.WatchTaskEvents` already stream by polling persisted events after a cursor.
- `SessionRuntimeAppService::submit_prompt(...)` writes `UserPromptSubmitted` and `AssistantTurnCompleted`.
- Tool prompts already write policy, sandbox, tool requested/started/completed, budget, approval, and background events.
- gRPC smoke tests already cover basic watch stream, reconnect replay, tool activity, background progress, task watch, and diagnostics.

M1 should therefore harden and formalize the streaming contract instead of replacing the runtime model.

## M1 Scope

In scope:

- Add domain event variants and payloads for `ModelCallStarted`, `ModelCallCompleted`, `AssistantDelta`, `TaskStateChanged`, and `ContextSignalEmitted`.
- Keep existing final event names such as `AssistantTurnCompleted`, `ToolCallStarted`, `ToolCallCompleted`, `ApprovalRequired`, and `ApprovalResolved` unless a test proves renaming is necessary.
- Introduce explicit stream replay metadata at the app/proto boundary: requested `after_sequence_no`, returned event count, latest cursor, and bounded replay limit behavior.
- Ensure assistant output is observable as service-owned `AssistantDelta` events before final transcript projection.
- Ensure model call start/completed and task state changes can be observed on the same session event cursor as assistant/tool/approval events.
- Ensure diagnostics exposes latest streaming cursor, latest streaming event type, latest task state, latest approval state, and recent runtime events.
- Preserve event store as runtime truth; do not introduce in-memory streaming truth.

Out of scope:

- No TUI composer or interactive approval UI.
- No CLI command redesign beyond tests required to validate service contract.
- No provider profile/model switching.
- No context compression/recovery implementation beyond a minimal `ContextSignalEmitted` event contract.
- No shell env redaction or remembered approval changes.
- No direct client SQLite reads.

## Event Contract Target

After M1, a normal direct prompt should produce a session event sequence shaped like:

```text
SessionStarted
UserPromptSubmitted
TaskStateChanged        payload.to_state = RUNNING
ContextSignalEmitted    payload.pressure_state = OK
ModelCallStarted
AssistantDelta          one or more chunks from the service-owned runtime
ModelCallCompleted
AssistantTurnCompleted
TaskStateChanged        payload.to_state = COMPLETED
```

A tool prompt should include the same model/task envelope plus the existing tool and approval events on the same cursor:

```text
ToolCallRequested
PolicyDecisionRecorded
SandboxProfileSelected
ToolCallStarted
ToolCallCompleted
BudgetCharged
ApprovalRequired
ApprovalResolved
```

Exact ordering may differ where current policy/tool code already has tested order, but the event stream must remain monotonically sequenced per session.

## Task 1: Freeze Streaming Runtime Event Domain

**Files:**

- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs` only if new payloads need explicit exports
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`

**Step 1: Write failing domain test for M1 event kinds**

Add assertions to `runtime_event_domain_smoke`:

```rust
assert_eq!(RuntimeEventKind::ModelCallStarted.as_str(), "ModelCallStarted");
assert_eq!(RuntimeEventKind::ModelCallCompleted.as_str(), "ModelCallCompleted");
assert_eq!(RuntimeEventKind::AssistantDelta.as_str(), "AssistantDelta");
assert_eq!(RuntimeEventKind::TaskStateChanged.as_str(), "TaskStateChanged");
assert_eq!(RuntimeEventKind::ContextSignalEmitted.as_str(), "ContextSignalEmitted");
```

Add payload construction checks:

```rust
let delta = AssistantDeltaPayload {
    task_id: "task-1".to_owned(),
    delta_text: "hello".to_owned(),
    delta_index: 0,
    is_final_delta: false,
};
assert_eq!(delta.delta_text, "hello");

let model_started = ModelCallStartedPayload {
    task_id: "task-1".to_owned(),
    provider: "stub".to_owned(),
    model: "stub".to_owned(),
};
assert_eq!(model_started.provider, "stub");

let model_completed = ModelCallCompletedPayload {
    task_id: "task-1".to_owned(),
    outcome: "SUCCEEDED".to_owned(),
    output_text_len: 5,
};
assert_eq!(model_completed.output_text_len, 5);

let task_changed = TaskStateChangedPayload {
    task_id: "task-1".to_owned(),
    from_state: "RUNNING".to_owned(),
    to_state: "COMPLETED".to_owned(),
    reason: "assistant turn completed".to_owned(),
};
assert_eq!(task_changed.to_state, "COMPLETED");

let context = ContextSignalEmittedPayload {
    task_id: "task-1".to_owned(),
    pressure_state: "OK".to_owned(),
    used_context_units: 0,
    max_context_units: 0,
    note: "context accounting not yet enabled".to_owned(),
};
assert_eq!(context.pressure_state, "OK");
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke runtime_event_domain_smoke -- --exact
```

Expected: FAIL because the new event kinds and payload structs do not exist.

**Step 3: Add minimal domain types**

In `RuntimeEventKind`, add:

```rust
ModelCallStarted,
ModelCallCompleted,
AssistantDelta,
TaskStateChanged,
ContextSignalEmitted,
```

Add `as_str()` mappings with the exact strings from the test.

Add payload structs:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallStartedPayload {
    pub task_id: String,
    pub provider: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallCompletedPayload {
    pub task_id: String,
    pub outcome: String,
    pub output_text_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantDeltaPayload {
    pub task_id: String,
    pub delta_text: String,
    pub delta_index: u32,
    pub is_final_delta: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStateChangedPayload {
    pub task_id: String,
    pub from_state: String,
    pub to_state: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSignalEmittedPayload {
    pub task_id: String,
    pub pressure_state: String,
    pub used_context_units: u32,
    pub max_context_units: u32,
    pub note: String,
}
```

Use neutral placeholder context units for M1. Real context pressure accounting belongs to M3.

**Step 4: Run domain tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs crates/zen-agent-domain/src/lib.rs
git commit -m "feat: define streaming runtime event contract"
```

## Task 2: Persist And Replay New Runtime Event Kinds

**Files:**

- Modify: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`

**Step 1: Write failing SQLite replay test**

Add a test that appends and replays all M1 event kinds:

```rust
#[tokio::test]
async fn sqlite_runtime_event_store_round_trips_streaming_event_kinds() -> Result<()> {
    let store = zen_agent_adapters::sqlite::SqliteRuntimeStateStore::in_memory().await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let kinds = vec![
        RuntimeEventKind::ModelCallStarted,
        RuntimeEventKind::AssistantDelta,
        RuntimeEventKind::ModelCallCompleted,
        RuntimeEventKind::TaskStateChanged,
        RuntimeEventKind::ContextSignalEmitted,
    ];

    for (index, kind) in kinds.iter().cloned().enumerate() {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: index as i64 + 1,
                event_kind: kind,
                payload_json: "{}".to_owned(),
                recorded_at: now,
            })
            .await?;
    }

    let replayed = store.list_session_events_after(&session_id, 1).await?;
    assert_eq!(replayed.len(), 4);
    assert_eq!(replayed[0].event_kind, RuntimeEventKind::AssistantDelta);
    assert_eq!(replayed[3].event_kind, RuntimeEventKind::ContextSignalEmitted);
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke sqlite_runtime_event_store_round_trips_streaming_event_kinds -- --exact
```

Expected: FAIL because `parse_event_kind` does not recognize the new strings.

**Step 3: Update SQLite event parser**

In `parse_event_kind`, add exact mappings for:

```rust
"ModelCallStarted" => Ok(RuntimeEventKind::ModelCallStarted),
"ModelCallCompleted" => Ok(RuntimeEventKind::ModelCallCompleted),
"AssistantDelta" => Ok(RuntimeEventKind::AssistantDelta),
"TaskStateChanged" => Ok(RuntimeEventKind::TaskStateChanged),
"ContextSignalEmitted" => Ok(RuntimeEventKind::ContextSignalEmitted),
```

Do not change table schema; M1 only adds event kinds and payload JSON.

**Step 4: Run adapter tests**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs
git commit -m "feat: persist streaming runtime event kinds"
```

## Task 3: Add App-Level Streaming Turn Events For Direct Prompt

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Test: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

**Step 1: Write failing app test for streaming envelope**

Add a test:

```rust
#[tokio::test]
async fn submit_prompt_records_streaming_model_and_assistant_delta_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let event_types: Vec<_> = events.iter().map(|event| event.event_kind.as_str()).collect();
    assert!(event_types.contains(&"UserPromptSubmitted"));
    assert!(event_types.contains(&"TaskStateChanged"));
    assert!(event_types.contains(&"ContextSignalEmitted"));
    assert!(event_types.contains(&"ModelCallStarted"));
    assert!(event_types.contains(&"AssistantDelta"));
    assert!(event_types.contains(&"ModelCallCompleted"));
    assert!(event_types.contains(&"AssistantTurnCompleted"));
    assert_eq!(reply.assistant_text, "stub-echo: hello world");

    let delta = events
        .iter()
        .find(|event| event.event_kind.as_str() == "AssistantDelta")
        .expect("assistant delta");
    assert!(delta.payload_json.contains("stub-echo: hello world"));
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test submit_prompt_smoke submit_prompt_records_streaming_model_and_assistant_delta_events -- --exact
```

Expected: FAIL because only user and final assistant events are written for a simple prompt.

**Step 3: Add small event append helper**

In `SessionRuntimeAppService`, add a private helper to reduce repeated sequence math:

```rust
async fn append_runtime_event(
    &self,
    session_id: &SessionId,
    events: &mut Vec<RuntimeEventRecord>,
    event_kind: RuntimeEventKind,
    payload_json: String,
) -> Result<RuntimeEventRecord> {
    let event = self
        .runtime_event_store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: events.len() as i64 + 1,
            event_kind,
            payload_json,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    events.push(event.clone());
    Ok(event)
}
```

If current generic bounds make a helper awkward, keep the implementation local inside `submit_prompt_for_session` and refactor later only if duplication grows.

**Step 4: Emit task/context/model/delta events in direct prompt path**

Inside `submit_prompt_for_session`, after task creation and before/around `chat_model.complete(...)`, append:

- `TaskStateChanged` with the transition into the model-running state used by the current task lifecycle.
- `ContextSignalEmitted` with `pressure_state: "OK"` and note `"context accounting not yet enabled"`.
- `ModelCallStarted` with `provider: "configured"` and `model: "configured"` unless the app can access a more specific value without widening the port.
- `AssistantDelta` after the model returns final text, with the full assistant text as one service-owned delta.
- `ModelCallCompleted` with `outcome: "SUCCEEDED"` and `output_text_len`.

For M1, one full-text delta is acceptable because the contract is service-owned event streaming. Token-level provider streaming can be added after the contract is stable.

**Step 5: Update existing count assertions**

Existing tests in `submit_prompt_smoke.rs` assert exact event counts such as `3` and `5`. Update them to assert:

```rust
assert!(reply.runtime_event_count >= 8);
assert_eq!(reply.last_event_type.as_deref(), Some("TaskStateChanged"));
```

or, preferably, assert event kinds by querying `list_runtime_events_after(...)`. Avoid brittle exact counts unless ordering is the behavior under test.

**Step 6: Run app prompt tests**

Run:

```bash
cargo test -p zen-agent-app --test submit_prompt_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs
git commit -m "feat: emit streaming prompt runtime events"
```

## Task 4: Bridge Task Transitions Into Session Runtime Events

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/task_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Test: listed test files

**Step 1: Write failing task-state stream test**

Add to `task_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn task_transitions_are_visible_on_session_runtime_event_cursor() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let task_state_events: Vec<_> = events
        .iter()
        .filter(|event| event.event_kind.as_str() == "TaskStateChanged")
        .collect();

    assert!(task_state_events.len() >= 2);
    assert!(task_state_events
        .iter()
        .any(|event| event.payload_json.contains(&reply.task_id)
            && event.payload_json.contains("\"to_state\":\"COMPLETED\"")));
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test task_runtime_smoke task_transitions_are_visible_on_session_runtime_event_cursor -- --exact
```

Expected: FAIL until app-level task transition events are consistently written.

**Step 3: Add session-event emission for task transitions**

Add a new helper that wraps `transition_task(...)` where session event visibility is required:

```rust
async fn transition_task_and_record_runtime_event(
    &self,
    session_id: &SessionId,
    task: TaskRecord,
    next: TaskLifecycleState,
    reason: &str,
    task_events: &mut Vec<TaskEventRecord>,
    session_events: &mut Vec<RuntimeEventRecord>,
) -> Result<TaskRecord>
```

The helper should:

- capture `previous = task.lifecycle_state.as_str().to_owned()`
- call existing `transition_task(...)`
- append `RuntimeEventKind::TaskStateChanged` with `TaskStateChangedPayload`
- return the updated task

**Step 4: Use the helper in submit, tool, approval, background, cancel paths**

Replace direct `transition_task(...)` calls in paths that should be visible to session watchers:

- direct prompt created/running/completed
- tool prompt executing/completed/waiting approval
- approval resolved to completed/canceled
- background job planned/running/completed/failed
- cancel task

Keep existing `TaskEventStorePort` events unchanged. M1 adds session-level observability; it does not remove task-level events.

**Step 5: Run focused app tests**

Run:

```bash
cargo test -p zen-agent-app --test task_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/task_runtime_smoke.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs
git commit -m "feat: mirror task transitions into runtime events"
```

## Task 5: Harden Tool And Approval Streaming Event Payloads

**Files:**

- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Test: listed test files

**Step 1: Write failing test for tool event payload completeness**

Add to `tool_turn_loop_smoke.rs`:

```rust
#[tokio::test]
async fn tool_activity_events_include_task_tool_and_lifecycle_context() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let events = service.list_runtime_events_after(started.session_id, 1).await?;

    for event_type in ["ToolCallRequested", "ToolCallStarted", "ToolCallCompleted"] {
        let event = events
            .iter()
            .find(|event| event.event_kind.as_str() == event_type)
            .expect(event_type);
        assert!(event.payload_json.contains(&reply.task_id));
        assert!(event.payload_json.contains("native.echo"));
    }
    Ok(())
}
```

**Step 2: Write failing approval stream test**

Add to `tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn approval_events_share_runtime_cursor_with_task_and_tool_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(started.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;

    let events = service.list_runtime_events_after(started.session_id, 1).await?;
    let event_types: Vec<_> = events.iter().map(|event| event.event_kind.as_str()).collect();
    assert!(event_types.contains(&"ApprovalRequired"));
    assert!(event_types.contains(&"ApprovalResolved"));
    assert!(event_types.contains(&"TaskStateChanged"));
    Ok(())
}
```

**Step 3: Run tests to verify failures**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke tool_activity_events_include_task_tool_and_lifecycle_context -- --exact
cargo test -p zen-agent-app --test tool_approval_runtime_smoke approval_events_share_runtime_cursor_with_task_and_tool_events -- --exact
```

Expected: FAIL if current payloads omit task/tool context or if approval resolution lacks neighboring task stream events.

**Step 4: Extend tool payloads conservatively**

Update payload structs only where required:

- `ToolCallStartedPayload` may need to be introduced because `ToolCallStarted` currently has no dedicated payload struct.
- `ToolCallCompletedPayload` should include `task_id` and `tool_name` if tests require it and existing payloads lack it.

Use `Option<String>` only if backward compatibility with existing persisted JSON parsing requires it. Since payloads are serialized JSON and not strongly parsed in the store, prefer explicit required fields for new writes.

**Step 5: Update app event writes**

Ensure `SessionRuntimeAppService` writes:

- `ToolCallRequestedPayload { tool_call_id, task_id, tool_name }`
- `ToolCallStartedPayload { tool_call_id, task_id, tool_name }`
- `ToolCallCompletedPayload { tool_call_id, task_id, tool_name, outcome, output_json }`
- `ApprovalRequiredPayload { approval_request_id, task_id, requested_action, reason }`
- `ApprovalResolvedPayload { approval_request_id, task_id, decision, note }` if adding `task_id` is needed for diagnostics

Keep current event names and cursor sequencing.

**Step 6: Run focused tool and approval tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs
git commit -m "feat: harden tool approval stream payloads"
```

## Task 6: Expose Streaming Cursor State In Diagnostics

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Test: listed test files

**Step 1: Write failing app diagnostics test**

Add:

```rust
#[tokio::test]
async fn inspect_session_reports_latest_streaming_cursor_and_event_type() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello diagnostics".to_owned())
        .await?;

    let snapshot = service.inspect_session(started.session_id, 0, 20).await?;

    assert!(snapshot.latest_runtime_sequence_no >= 1);
    assert_eq!(
        snapshot.latest_streaming_event_type.as_deref(),
        Some("TaskStateChanged")
    );
    assert!(snapshot
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "AssistantDelta"));
    Ok(())
}
```

If `latest_streaming_event_type` should mean the latest event among the M1 streaming subset, document that and compute it accordingly. If it should mean latest runtime event of any kind, name it `latest_runtime_event_type`.

**Step 2: Run app diagnostics test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_reports_latest_streaming_cursor_and_event_type -- --exact
```

Expected: FAIL because diagnostics snapshots do not expose latest cursor fields.

**Step 3: Add app snapshot fields**

Extend `SessionDiagnosticsSnapshot`:

```rust
pub latest_runtime_sequence_no: i64,
pub latest_streaming_event_type: Option<String>,
```

Populate them from all session events, not only the limited diagnostics window. Preserve existing `runtime_events` filtering by `after_sequence_no` and `limit`.

**Step 4: Extend proto diagnostics reply**

In `GetSessionDiagnosticsReply`, add fields after existing fields to avoid renumbering:

```proto
uint64 latest_runtime_sequence_no = 7;
string latest_streaming_event_type = 8;
```

Do not renumber existing proto fields.

**Step 5: Map diagnostics in gRPC**

In `bins/zen-agent-service/src/grpc.rs`, populate:

```rust
latest_runtime_sequence_no: snapshot.latest_runtime_sequence_no as u64,
latest_streaming_event_type: snapshot.latest_streaming_event_type.unwrap_or_default(),
```

**Step 6: Write gRPC diagnostics test**

In `grpc_smoke.rs`, extend or add:

```rust
#[tokio::test]
async fn grpc_session_diagnostics_reports_streaming_cursor_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "hello streaming diagnostics").await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 20,
        })
        .await?
        .into_inner();

    assert!(reply.latest_runtime_sequence_no > 1);
    assert!(!reply.latest_streaming_event_type.is_empty());
    assert!(reply
        .runtime_events
        .iter()
        .any(|event| event.event_type == "AssistantDelta"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 7: Run proto and diagnostics tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_streaming_cursor_state -- --exact
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose streaming cursor diagnostics"
```

## Task 7: Formalize Watch Replay Bounds And Terminal Semantics

**Files:**

- Modify: `crates/zen-agent-ports/src/runtime_event_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Test: listed test files

**Step 1: Write failing bounded replay gRPC test**

Add:

```rust
#[tokio::test]
async fn grpc_watch_session_events_replays_with_limit_and_cursor_metadata() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session.start_session(StartSessionRequest {}).await?.into_inner();
    session
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello bounded replay".to_owned(),
            skill_names: vec![],
        })
        .await?;

    let mut stream = session
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 2,
        })
        .await?
        .into_inner();

    let first = timeout(Duration::from_secs(2), stream.message()).await??.unwrap();
    let second = timeout(Duration::from_secs(2), stream.message()).await??.unwrap();

    assert_eq!(first.replay_kind, "REPLAY");
    assert_eq!(second.replay_kind, "REPLAY");
    assert_eq!(first.requested_after_sequence_no, 1);
    assert!(second.latest_sequence_no >= second.sequence_no);

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_replays_with_limit_and_cursor_metadata -- --exact
```

Expected: FAIL because request/reply do not include replay limit or cursor metadata.

**Step 3: Extend store port for bounded replay**

Add a method without removing existing methods:

```rust
async fn list_session_events_after_bounded(
    &self,
    session_id: &SessionId,
    after_sequence_no: i64,
    limit: usize,
) -> Result<Vec<RuntimeEventRecord>>;
```

Implement it in SQLite with `LIMIT ?3`. Keep `list_session_events_after(...)` as a convenience wrapper or existing unbounded behavior for current callers.

**Step 4: Extend app service replay method**

Add or update `list_runtime_events_after(...)` so M1 watch paths can pass a limit:

```rust
pub async fn list_runtime_events_after_bounded(
    &self,
    session_id: String,
    after_sequence_no: i64,
    limit: usize,
) -> Result<Vec<RuntimeEventDeltaSnapshot>>
```

Use a safe default such as `limit.clamp(1, 512)` in the app or service layer.

**Step 5: Extend proto without renumbering**

In `WatchSessionEventsRequest`, add:

```proto
uint32 replay_limit = 3;
```

In `WatchSessionEventsReply`, add:

```proto
uint64 requested_after_sequence_no = 6;
uint64 latest_sequence_no = 7;
string replay_kind = 8;
bool stream_terminal = 9;
```

Semantics:

- `replay_kind = "REPLAY"` for events already persisted when the poll iteration starts.
- `replay_kind = "LIVE"` for events observed after the watch loop has caught up.
- `stream_terminal = false` for session watch in M1 because sessions can receive future events after task completion.
- Terminal task semantics stay on `WatchTaskEvents` and can use `stream_terminal = true` later if the task reaches terminal state; do not block M1 on a server-close behavior change.

**Step 6: Update gRPC watch loop**

In `watch_session_events`, compute:

- `requested_after_sequence_no`
- bounded replay limit default, for example `256` when request is `0`
- `latest_sequence_no` from the latest known session event before sending each batch
- `replay_kind` based on whether the stream has caught up once

Keep polling behavior and client disconnect handling unchanged.

**Step 7: Add task watch metadata only if proto parity is cheap**

If implementing session watch metadata changes requires similar generated code updates for task watch tests, add the same fields to `WatchTaskEventsRequest/Reply`. Otherwise, document task watch metadata as a follow-up inside this plan's completion notes and keep M1 focused on session runtime stream.

**Step 8: Run focused watch tests**

Run:

```bash
cargo test -p zen-agent-ports -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_replays_with_limit_and_cursor_metadata -- --exact
cargo test -p zen-agent-service --test grpc_smoke grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor -- --exact
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-ports/src/runtime_event_store.rs crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: bound streaming watch replay"
```

## Task 8: M1 Service Smoke And Documentation Closure

**Files:**

- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md` only if status links are tracked there
- Optional Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md` only for clarified M1 semantics
- Test: listed test files

**Step 1: Add service-level M1 happy path test**

Add:

```rust
#[tokio::test]
async fn grpc_streaming_runtime_contract_smoke() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut submitter = SessionControlClient::connect(endpoint.clone()).await?;

    let started = submitter.start_session(StartSessionRequest {}).await?.into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 32,
        })
        .await?
        .into_inner();

    submitter
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello streaming contract".to_owned(),
            skill_names: vec![],
        })
        .await?;

    let mut seen = Vec::new();
    for _ in 0..8 {
        let event = timeout(Duration::from_secs(2), stream.message()).await??.unwrap();
        seen.push(event.event_type);
        if seen.iter().any(|kind| kind == "AssistantTurnCompleted")
            && seen.iter().any(|kind| kind == "TaskStateChanged")
        {
            break;
        }
    }

    assert!(seen.iter().any(|kind| kind == "UserPromptSubmitted"));
    assert!(seen.iter().any(|kind| kind == "ContextSignalEmitted"));
    assert!(seen.iter().any(|kind| kind == "ModelCallStarted"));
    assert!(seen.iter().any(|kind| kind == "AssistantDelta"));
    assert!(seen.iter().any(|kind| kind == "ModelCallCompleted"));
    assert!(seen.iter().any(|kind| kind == "AssistantTurnCompleted"));
    assert!(seen.iter().any(|kind| kind == "TaskStateChanged"));

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run service smoke to verify failure or regressions**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_streaming_runtime_contract_smoke -- --exact
```

Expected: PASS after Tasks 1-7. If it fails, fix missing event sequencing or gRPC mapping before continuing.

**Step 3: Update proto smoke**

Extend `crates/zen-agent-proto/tests/proto_smoke.rs` to instantiate new request/reply fields so generated code regressions are caught:

```rust
let request = WatchSessionEventsRequest {
    session_id: "session-1".to_owned(),
    after_sequence_no: 3,
    replay_limit: 32,
};
assert_eq!(request.replay_limit, 32);

let reply = WatchSessionEventsReply {
    session_id: "session-1".to_owned(),
    sequence_no: 4,
    event_type: "AssistantDelta".to_owned(),
    payload_json: "{}".to_owned(),
    recorded_at: "now".to_owned(),
    requested_after_sequence_no: 3,
    latest_sequence_no: 4,
    replay_kind: "REPLAY".to_owned(),
    stream_terminal: false,
};
assert_eq!(reply.event_type, "AssistantDelta");
```

**Step 4: Update milestone links only if this repo tracks active plan status**

If `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md` has a section for implementation-plan links, add:

```markdown
- M1 implementation plan: `plans/v0.3/2026-05-06-v0-3-m1-streaming-runtime-contract-implementation-plan.md`
```

Do not mark M1 done until implementation and final verification pass.

**Step 5: Run M1 acceptance tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test task_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 6: Run milestone evidence commands from v0.3 roadmap**

Run:

```bash
cargo test -p zen-agent-domain streaming_runtime_event_smoke -q
cargo test -p zen-agent-app streaming_turn_loop_smoke -q
cargo test -p zen-agent-service streaming_watch_smoke -q
cargo test -p zen-agent-proto proto_smoke -q
```

If these exact named tests do not exist yet, either add thin alias tests with those names or record the actual equivalent test names in the M1 completion note. Prefer adding aliases if they can call the same assertions without duplicating large setup.

**Step 7: Commit**

```bash
git add bins/zen-agent-service/tests/grpc_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md
git commit -m "test: cover v0.3 m1 streaming contract"
```

Only include docs in the commit if they were actually changed.

## Final M1 Verification

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test task_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -q
```

Expected: PASS.

## M1 Completion Criteria

`V0.3-M1` is complete when all of the following are true:

- `RuntimeEventKind` covers assistant delta, model call start/completed, task state changed, tool activity, approval state, context signal, and existing session lifecycle events.
- Direct prompt output is observable through `AssistantDelta` events emitted by service-owned runtime code.
- Tool start/completed, approval required/resolved, and task state transitions share the same session event cursor.
- Watch reconnect using `after_sequence_no` replays missed events.
- Watch replay supports a bounded limit without losing monotonic sequence ordering.
- Diagnostics exposes latest runtime cursor and recent streaming state.
- Event store remains the runtime truth; no front-end or provider-owned streaming truth is introduced.
- CLI/TUI do not read SQLite directly and do not connect directly to providers.

## Explicit Non-Goals For M1

- No TUI composer, interactive approval panel, or real-time rendering polish.
- No CLI streaming UX redesign beyond service contract validation.
- No full provider router or model switching.
- No token-accurate provider streaming requirement; one service-owned full-text `AssistantDelta` is acceptable for the first stable contract.
- No memory provider plugins, compression policy implementation, or recovery projection changes.
- No shell/write safety hardening beyond preserving existing approval events.
- No multi-user, team, namespace, operator cockpit, web dashboard, ACP, MCP, browser, voice, gateway parity, or plugin lifecycle scope.
