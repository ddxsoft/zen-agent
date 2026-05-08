# V0.3.3-M1 WatchSessionEvents Reconnect Replay Contract Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make `WatchSessionEvents` reconnect, replay, cursor, duplicate replay, bounded replay, and watch consistency behavior a stable runtime contract without adding new RPC surface.

**Architecture:** Keep reconnect truth service-owned: `zen-agent-service` owns watch stream cursor behavior, `zen-agent-app` owns event replay reads over the runtime event store, and CLI/TUI remain thin consumers of cursor metadata. Reuse the existing `WatchSessionEventsReply` fields (`requested_after_sequence_no`, `latest_sequence_no`, `replay_kind`, `stream_terminal`) rather than adding a parallel debug channel or client-side runtime truth.

**Tech Stack:** Rust workspace, `tonic` streaming gRPC, `tokio`, existing `RuntimeEventStorePort`, `SessionRuntimeAppService`, CLI/TUI smoke tests, and service `grpc_smoke` tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`

## Current Code Baseline

- `bins/zen-agent-service/src/grpc.rs` already implements `WatchSessionEvents` as a polling gRPC stream over `SessionRuntimeAppService::list_runtime_events_after_bounded`.
- `WatchSessionEventsReply` already carries `requested_after_sequence_no`, `latest_sequence_no`, `replay_kind`, and `stream_terminal`, but `stream_terminal` is always `false`.
- `SessionRuntimeAppService::list_runtime_events_after_bounded` already clamps replay reads to `1..=512` and reads from `RuntimeEventStorePort`.
- `SqliteRuntimeStateStore::list_session_events_after_bounded` already returns events where `sequence_no > after_sequence_no`, ordered ascending and bounded by `LIMIT`.
- CLI and TUI clients already pass `after_sequence_no` and `replay_limit` through to the service.
- TUI state currently reduces events into transcript/task/tool state, but it does not guard all reductions against duplicate replay by `sequence_no`.

## M1 Scope

In scope:

- Stable `after_sequence_no` replay semantics:
  - `0` means replay from the beginning.
  - exact latest cursor means no replay and the watch remains live.
  - beyond latest cursor is a terminal cursor mismatch response.
  - repeated reconnect from the same cursor must not duplicate downstream transcript state.
- Stable bounded replay semantics:
  - `replay_limit = 0` uses the service default.
  - non-zero replay limit is clamped by service policy.
  - bounded replay returns ordered batches and then transitions to live mode once caught up.
- Stable watch stream metadata:
  - every event reports the original requested cursor.
  - every event reports service-owned latest sequence at poll time.
  - replayed events are marked `REPLAY`; new events after catch-up are marked `LIVE`.
  - terminal cursor mismatch messages are marked `CURSOR_OUT_OF_RANGE` and `stream_terminal = true`.
- CLI/TUI convergence:
  - CLI renders terminal/cursor metadata.
  - TUI ignores duplicate event sequence reductions while keeping latest cursor metadata accurate.

Out of scope:

- No new RPCs, tool families, provider surface, plugin runtime, MCP, browser, or voice.
- No client-owned reconnect truth, task truth, or diagnostics truth.
- No changes to `WatchTaskEvents` beyond preserving compatibility.
- No M2 interrupt/resume state machine expansion beyond tests needed to prove reconnect replay consistency.
- No M3 diagnostics field expansion beyond rendering existing watch cursor metadata.

## Contract Vocabulary

Use these values consistently:

- `replay_kind = "REPLAY"` for events read before the stream has caught up to service-owned latest sequence.
- `replay_kind = "LIVE"` for events observed after initial catch-up.
- `replay_kind = "CURSOR_OUT_OF_RANGE"` for a terminal reply when `after_sequence_no > latest_sequence_no`.
- `stream_terminal = false` for replay/live event replies.
- `stream_terminal = true` only for terminal cursor mismatch replies.
- Terminal reply shape:
  - `sequence_no = latest_sequence_no`
  - `event_type = "WatchCursorOutOfRange"`
  - `payload_json = {"requested_after_sequence_no":N,"latest_sequence_no":M,"reason":"requested cursor is beyond latest session runtime event"}`

## Task 1: Lock App And Store Replay Cursor Semantics

**Files:**

- Modify: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`
- Modify: `crates/zen-agent-app/tests/session_runtime_smoke.rs`
- Inspect: `crates/zen-agent-ports/src/runtime_event_store.rs`
- Inspect: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- Inspect: `crates/zen-agent-app/src/session_runtime.rs`

**Step 1: Write failing SQLite bounded replay test**

Add to `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`:

```rust
#[tokio::test]
async fn sqlite_runtime_events_after_cursor_are_ordered_empty_at_latest_and_empty_beyond_latest() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime-events-cursor-contract");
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

    for sequence_no in 1..=3 {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::AssistantDelta,
                payload_json: "{}".to_owned(),
                recorded_at: now,
            })
            .await?;
    }

    let replayed = store
        .list_session_events_after_bounded(&session_id, 1, 8)
        .await?;
    assert_eq!(
        replayed
            .iter()
            .map(|event| event.sequence_no)
            .collect::<Vec<_>>(),
        vec![2, 3]
    );

    let at_latest = store
        .list_session_events_after_bounded(&session_id, 3, 8)
        .await?;
    assert!(at_latest.is_empty());

    let beyond_latest = store
        .list_session_events_after_bounded(&session_id, 99, 8)
        .await?;
    assert!(beyond_latest.is_empty());

    Ok(())
}
```

If this file already has local helpers with different names, reuse them instead of adding duplicates.

**Step 2: Run test to verify current store behavior**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke sqlite_runtime_events_after_cursor_are_ordered_empty_at_latest_and_empty_beyond_latest -q
```

Expected: PASS if store semantics already match; otherwise FAIL showing ordering or empty replay drift.

**Step 3: Write app-level bounded replay clamp test**

Add to `crates/zen-agent-app/tests/session_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn session_runtime_bounded_replay_clamps_limit_and_keeps_after_cursor_exclusive() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    service
        .submit_prompt(started.session_id.clone(), "hello bounded replay".to_owned())
        .await?;

    let first = service
        .list_runtime_events_after_bounded(started.session_id.clone(), 1, 1)
        .await?;
    assert_eq!(first.len(), 1);
    assert!(first[0].sequence_no > 1);

    let latest = service.get_session(started.session_id.clone()).await?.unwrap();
    let empty = service
        .list_runtime_events_after_bounded(
            started.session_id.clone(),
            latest.runtime_event_count as i64,
            16,
        )
        .await?;
    assert!(empty.is_empty());

    Ok(())
}
```

Use the existing `make_runtime`/fixture pattern in this test file; do not introduce a second runtime builder if one already exists.

**Step 4: Run app replay test**

Run:

```bash
cargo test -p zen-agent-app --test session_runtime_smoke session_runtime_bounded_replay_clamps_limit_and_keeps_after_cursor_exclusive -q
```

Expected: PASS or a focused failure showing the app-level replay wrapper needs adjustment.

**Step 5: Implement only if tests fail**

If store/app tests fail, make the minimal fix in:

- `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- `crates/zen-agent-app/src/session_runtime.rs`

Do not change proto or client behavior in this task.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs crates/zen-agent-app/tests/session_runtime_smoke.rs crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: lock runtime event replay cursor semantics"
```

## Task 2: Formalize Service Watch Terminal And Replay Metadata

**Files:**

- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Inspect: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`

**Step 1: Write failing cursor-out-of-range terminal test**

Add to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_watch_session_events_returns_terminal_marker_for_cursor_beyond_latest() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = client.start_session(StartSessionRequest {}).await?.into_inner();

    let mut stream = client
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: started.runtime_event_count + 99,
            replay_limit: 8,
        })
        .await?
        .into_inner();

    let terminal = timeout(Duration::from_secs(2), stream.message())
        .await??
        .expect("terminal cursor marker");

    assert_eq!(terminal.event_type, "WatchCursorOutOfRange");
    assert_eq!(terminal.replay_kind, "CURSOR_OUT_OF_RANGE");
    assert!(terminal.stream_terminal);
    assert_eq!(terminal.latest_sequence_no, started.runtime_event_count);
    assert_eq!(terminal.sequence_no, started.runtime_event_count);
    assert_eq!(
        terminal.requested_after_sequence_no,
        started.runtime_event_count + 99
    );
    assert!(terminal.payload_json.contains("requested cursor is beyond latest"));

    let after_terminal = timeout(Duration::from_millis(250), stream.message()).await;
    assert!(after_terminal.is_err() || after_terminal??.is_none());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_returns_terminal_marker_for_cursor_beyond_latest -q
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_marks_bounded_replay_then_live_without_duplicate_cursor -q
```

Expected: FAIL because the stream currently waits instead of returning a terminal cursor marker.

**Step 3: Implement terminal marker in service watch stream**

In `bins/zen-agent-service/src/grpc.rs`, inside `watch_session_events` after session existence is confirmed and before spawning the polling loop:

```rust
if requested_after_sequence_no > snapshot.runtime_event_count as u64 {
    let payload_json = serde_json::json!({
        "requested_after_sequence_no": requested_after_sequence_no,
        "latest_sequence_no": snapshot.runtime_event_count,
        "reason": "requested cursor is beyond latest session runtime event"
    })
    .to_string();
    let reply = WatchSessionEventsReply {
        session_id,
        sequence_no: snapshot.runtime_event_count as u64,
        event_type: "WatchCursorOutOfRange".to_owned(),
        payload_json,
        recorded_at: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(internal_error)?,
        requested_after_sequence_no,
        latest_sequence_no: snapshot.runtime_event_count as u64,
        replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
        stream_terminal: true,
    };
    return Ok(tonic::Response::new(Box::pin(tokio_stream::iter(vec![Ok(reply)]))
        as Self::WatchSessionEventsStream));
}
```

Use the actual local snapshot variable name. If `get_session` currently discards the snapshot with `?;`, bind it to `let snapshot = ...?;`.

**Step 4: Write replay/live metadata regression test**

Add to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_watch_session_events_marks_bounded_replay_then_live_without_duplicate_cursor() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut operator = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let started = operator.start_session(StartSessionRequest {}).await?.into_inner();

    operator
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello replay metadata".to_owned(),
            skill_names: vec![],
        })
        .await?;

    let mut stream = watcher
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
    assert!(second.sequence_no > first.sequence_no);

    drop(stream);
    let last_seen = second.sequence_no;

    operator
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;

    let mut reconnect_stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: last_seen,
            replay_limit: 2,
        })
        .await?
        .into_inner();

    let live_or_replay = timeout(Duration::from_secs(2), reconnect_stream.message())
        .await??
        .unwrap();
    assert!(live_or_replay.sequence_no > last_seen);
    assert_eq!(live_or_replay.requested_after_sequence_no, last_seen);
    assert!(!live_or_replay.stream_terminal);
    assert!(matches!(live_or_replay.replay_kind.as_str(), "REPLAY" | "LIVE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 5: Run service watch tests**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_returns_terminal_marker_for_cursor_beyond_latest -q
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_marks_bounded_replay_then_live_without_duplicate_cursor -q
```

Expected: PASS after implementation.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: formalize watch session cursor terminal contract"
```

## Task 3: Make CLI Watch Rendering Expose Terminal Cursor State

**Files:**

- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Inspect: `bins/zen-agent-cli/src/client.rs`

**Step 1: Write failing CLI formatter test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[test]
fn cli_formats_terminal_watch_cursor_marker() {
    let event = zen_agent_cli::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "WatchCursorOutOfRange".to_owned(),
        payload_json: r#"{"requested_after_sequence_no":9,"latest_sequence_no":4,"reason":"requested cursor is beyond latest session runtime event"}"#.to_owned(),
        recorded_at: "2026-05-08T00:00:00Z".to_owned(),
        requested_after_sequence_no: 9,
        latest_sequence_no: 4,
        replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
        stream_terminal: true,
    };

    let line = zen_agent_cli::format_runtime_event_line(&event);

    assert!(line.contains("4/4"));
    assert!(line.contains("CURSOR_OUT_OF_RANGE"));
    assert!(line.contains("terminal"));
    assert!(line.contains("WatchCursorOutOfRange"));
    assert!(line.contains("requested cursor is beyond latest"));
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_formats_terminal_watch_cursor_marker -q
```

Expected: FAIL because `stream_terminal` is not rendered.

**Step 3: Implement formatter suffix and terminal summary**

Update `format_runtime_event_line` in `bins/zen-agent-cli/src/lib.rs`:

```rust
let terminal = if event.stream_terminal { " terminal" } else { "" };
format!(
    "{}/{} {}{} {} {}",
    event.sequence_no,
    event.latest_sequence_no,
    replay,
    terminal,
    event.event_type,
    summary
)
```

Update `runtime_event_summary` to handle `WatchCursorOutOfRange`:

```rust
"WatchCursorOutOfRange" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
    .ok()
    .and_then(|value| {
        value
            .get("reason")
            .and_then(|text| text.as_str())
            .map(str::to_owned)
    })
    .unwrap_or_else(|| event.payload_json.clone()),
```

**Step 4: Run CLI formatter tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_formats_streaming_runtime_events_with_cursor_metadata -q
cargo test -p zen-agent-cli --test cli_smoke cli_formats_terminal_watch_cursor_marker -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: render watch cursor terminal state in cli"
```

## Task 4: Make TUI Runtime Event Reduction Idempotent By Sequence

**Files:**

- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Inspect: `bins/zen-agent-tui/src/client.rs`
- Inspect: `bins/zen-agent-tui/src/lib.rs`

**Step 1: Write failing duplicate replay reduction test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_chat_state_ignores_duplicate_replayed_runtime_event_sequences() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    let event = zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "AssistantDelta".to_owned(),
        payload_json: r#"{"task_id":"task-1","delta_text":"hello","delta_index":0,"is_final_delta":false}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "REPLAY".to_owned(),
        stream_terminal: false,
    };

    state.apply_runtime_event(&event);
    state.apply_runtime_event(&event);

    assert_eq!(state.assistant_stream_text, "hello");
    assert_eq!(state.runtime_events.len(), 1);
    assert_eq!(state.latest_sequence_no, 4);
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_ignores_duplicate_replayed_runtime_event_sequences -q
```

Expected: FAIL because duplicate `AssistantDelta` appends duplicate text.

**Step 3: Implement sequence dedupe before reducing event payload**

In `bins/zen-agent-tui/src/ui.rs`, at the start of `InteractiveChatState::apply_runtime_event`:

```rust
self.latest_sequence_no = event.latest_sequence_no.max(event.sequence_no);
if self
    .runtime_events
    .iter()
    .any(|existing| existing.sequence_no == event.sequence_no)
{
    return;
}
self.runtime_events.push(event.clone());
```

Remove the old unconditional `self.runtime_events.push(event.clone());` line.

**Step 4: Write terminal marker reduction test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_chat_state_renders_terminal_watch_cursor_marker_without_payload_degradation() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 4,
        event_type: "WatchCursorOutOfRange".to_owned(),
        payload_json: r#"{"requested_after_sequence_no":9,"latest_sequence_no":4,"reason":"requested cursor is beyond latest session runtime event"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 9,
        latest_sequence_no: 4,
        replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
        stream_terminal: true,
    });

    assert_eq!(state.latest_sequence_no, 4);
    assert!(state.status_line.contains("cursor out of range"));
    assert!(!state.status_line.contains("parse degraded"));
}
```

**Step 5: Implement terminal marker state**

In the `match event.event_type.as_str()` block in `InteractiveChatState::apply_runtime_event`, add:

```rust
"WatchCursorOutOfRange" => {
    let requested = value
        .get("requested_after_sequence_no")
        .and_then(|item| item.as_u64())
        .unwrap_or(event.requested_after_sequence_no);
    let latest = value
        .get("latest_sequence_no")
        .and_then(|item| item.as_u64())
        .unwrap_or(event.latest_sequence_no);
    self.status_line = format!("watch cursor out of range: requested {requested}, latest {latest}");
}
```

**Step 6: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_ignores_duplicate_replayed_runtime_event_sequences -q
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_renders_terminal_watch_cursor_marker_without_payload_degradation -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: make tui watch replay reduction idempotent"
```

## Task 5: Prove CLI/TUI Watch Consistency Over Reconnect

**Files:**

- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Inspect: `bins/zen-agent-cli/src/client.rs`
- Inspect: `bins/zen-agent-tui/src/client.rs`
- Inspect: `bins/zen-agent-cli/src/lib.rs`
- Inspect: `bins/zen-agent-tui/src/lib.rs`

**Step 1: Add CLI reconnect helper test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[tokio::test]
async fn cli_watch_reconnect_from_latest_cursor_returns_no_duplicate_replay() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = zen_agent_cli::client::start_session(endpoint.clone()).await?.session_id;
    zen_agent_cli::client::submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "hello cli reconnect".to_owned(),
        vec![],
    )
    .await?;

    let before = zen_agent_cli::client::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let replay = zen_agent_cli::client::watch_session_events_until(
        endpoint.clone(),
        session_id.clone(),
        before.runtime_event_count,
        8,
        2,
    )
    .await?;

    assert!(replay.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Adapt helper names to the existing CLI test fixture if they differ.

**Step 2: Add TUI state convergence test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_replayed_and_live_event_lanes_converge_on_same_transcript_state() {
    let replayed = zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 5,
        event_type: "AssistantTurnCompleted".to_owned(),
        payload_json: r#"{"assistant_text":"done"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 5,
        replay_kind: "REPLAY".to_owned(),
        stream_terminal: false,
    };

    let mut replay_state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    replay_state.apply_runtime_event(&replayed);

    let mut live_state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    let mut live = replayed.clone();
    live.replay_kind = "LIVE".to_owned();
    live_state.apply_runtime_event(&live);

    assert_eq!(replay_state.transcript_lines, live_state.transcript_lines);
    assert_eq!(replay_state.latest_sequence_no, live_state.latest_sequence_no);
}
```

**Step 3: Run CLI/TUI consistency tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_watch_reconnect_from_latest_cursor_returns_no_duplicate_replay -q
cargo test -p zen-agent-tui --test tui_smoke tui_replayed_and_live_event_lanes_converge_on_same_transcript_state -q
```

Expected: PASS.

**Step 4: Fix only thin-client convergence bugs**

If the tests fail, fix only:

- `bins/zen-agent-cli/src/client.rs`
- `bins/zen-agent-cli/src/lib.rs`
- `bins/zen-agent-tui/src/client.rs`
- `bins/zen-agent-tui/src/lib.rs`
- `bins/zen-agent-tui/src/ui.rs`

Do not move reconnect truth into CLI/TUI. Clients may render and dedupe by service sequence metadata, but they must not infer task/runtime truth.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: prove watch reconnect convergence in cli and tui"
```

## Task 6: Document M1 Contract And Evidence

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Optional Create: `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-m1-watch-consistency-closure.md`

**Step 1: Update v0.3.3 M1 milestone**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md`, under `V0.3.3-M1`, add:

```markdown
**实施计划：**

- [2026-05-08-v0-3-3-m1-watch-session-events-reconnect-replay-contract-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-08-v0-3-3-m1-watch-session-events-reconnect-replay-contract-implementation-plan.md)
```

**Step 2: Add operator guide note**

In `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, add a short `Watch reconnect cursor contract` subsection:

```markdown
### Watch reconnect cursor contract

`WatchSessionEvents` uses service-owned runtime sequence numbers as the reconnect cursor. Reconnect with the last seen `sequence_no`; the service replays events where `sequence_no > after_sequence_no`, marks replayed items as `REPLAY`, and marks post-catch-up items as `LIVE`. A cursor beyond the latest service-owned runtime event returns one terminal `WatchCursorOutOfRange` marker with `stream_terminal = true`.
```

**Step 3: Update known limitations only if needed**

If any residual limitation remains, add it to `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`. Example:

```markdown
- `WatchSessionEvents` reconnect consistency is sequence-based and service-owned; clients should persist the last consumed sequence if they need durable reconnect across process restarts.
```

Do not add limitations for behavior that was fully fixed in this milestone.

**Step 4: Run documentation grep sanity check**

Run:

```bash
rg -n "WatchCursorOutOfRange|CURSOR_OUT_OF_RANGE|Watch reconnect cursor contract|v0-3-3-m1" docs bins crates
```

Expected: plan, tests, service implementation, and operator docs all use the same vocabulary.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md docs/plans/v0.3/2026-05-08-v0-3-3-m1-watch-session-events-reconnect-replay-contract-implementation-plan.md
git commit -m "docs: define v0.3.3 m1 watch consistency contract"
```

## Final Verification

Run focused tests:

```bash
cargo test -p zen-agent-service --test grpc_smoke streaming_watch_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_returns_terminal_marker_for_cursor_beyond_latest -q
cargo test -p zen-agent-service --test grpc_smoke grpc_watch_session_events_marks_bounded_replay_then_live_without_duplicate_cursor -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-app --test session_runtime_smoke session_runtime_bounded_replay_clamps_limit_and_keeps_after_cursor_exclusive -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke sqlite_runtime_events_after_cursor_are_ordered_empty_at_latest_and_empty_beyond_latest -q
```

Then run the M1 exit gate:

```bash
cargo test -p zen-agent-service --test grpc_smoke streaming_watch_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: all commands pass.

## M1 Exit Criteria

- `WatchSessionEvents` replay from `after_sequence_no` is exclusive, ordered, bounded, and service-owned.
- Reconnect from the last consumed sequence does not duplicate transcript or event lane state.
- Cursor beyond latest returns one explicit terminal marker instead of silently waiting forever.
- CLI surfaces cursor terminal state in watch output.
- TUI reduces duplicate replay events idempotently by runtime sequence.
- Operator docs describe how to reconnect and how to interpret `REPLAY`, `LIVE`, and `CURSOR_OUT_OF_RANGE`.
- No new RPC surface, provider/tool subsystem, plugin runtime, MCP, browser, or voice capability is introduced.
