# V0.3-M2 Interactive TUI/CLI Local Console Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Upgrade CLI/TUI from mostly snapshot-oriented thin clients into realtime local controls for chat, streaming observation, approval, interrupt, resume, and task cancellation while preserving service-owned runtime truth.

**Architecture:** Keep `zen-agent-service` as the only owner of session/task/tool/approval state. CLI/TUI only submit gRPC commands, consume `WatchSessionEvents` / diagnostics projections, and reduce those service-owned snapshots into presentation state. M2 does not add provider routing, context compression, memory recovery, shell safety hardening, or any direct SQLite/provider access from clients.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `clap`, `crossterm`, `ratatui`, existing `zen_agent_proto::control` generated clients, existing M1 streaming runtime events.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m1-streaming-runtime-contract-implementation-plan.md`

## Current Code Baseline

M1 is already reflected in code:

- `WatchSessionEventsRequest` has `after_sequence_no` and `replay_limit`.
- `WatchSessionEventsReply` has `requested_after_sequence_no`, `latest_sequence_no`, `replay_kind`, and `stream_terminal`.
- `GetSessionDiagnosticsReply` has `latest_runtime_sequence_no` and `latest_streaming_event_type`.
- `SessionRuntimeAppService` emits `ContextSignalEmitted`, `ModelCallStarted`, `AssistantDelta`, `ModelCallCompleted`, `TaskStateChanged`, tool, approval, interrupt, resume, and background events.
- `bins/zen-agent-cli` already has synchronous `prompt`, `approve`, `deny`, `interrupt-session`, `resume-session`, `cancel-task`, `watch-events`, and `watch-task` commands.
- `bins/zen-agent-tui` already renders status/tasks/session/task/chat snapshots, but `--view chat` is not interactive and its composer still points users to CLI.

M2 should therefore focus on client-side realtime consumption and controls, not on changing the service runtime contract.

## M2 Scope

In scope:

- CLI streaming prompt/watch output based on service-owned `WatchSessionEvents`.
- CLI watch options for cursor/replay limit and event metadata.
- TUI client methods for submit prompt, approve/deny, interrupt/resume, cancel task, and watch session events.
- TUI state reducer that turns runtime events and diagnostics snapshots into renderable chat/control state.
- TUI interactive chat loop with composer, streaming transcript, tool activity, latest approval, budget/context signal, task state, and control actions.
- Focused CLI/TUI smoke tests that prove reconnect/resume and thin-client boundaries.

Out of scope:

- No service-side event contract redesign.
- No direct CLI/TUI SQLite reads.
- No direct CLI/TUI provider calls.
- No provider/profile/model switching.
- No context compression/recovery implementation.
- No shell secret redaction or remembered approval changes.
- No full-screen design polish beyond a usable local console.

## Event Rendering Contract For M2

CLI/TUI should interpret M1 runtime events as follows:

| Runtime event | M2 client behavior |
| --- | --- |
| `UserPromptSubmitted` | Append/confirm user message context if present in diagnostics/transcript. |
| `ContextSignalEmitted` | Update context/pressure status line. |
| `ModelCallStarted` | Mark assistant/model activity as running. |
| `AssistantDelta` | Append `payload.delta_text` to the in-flight assistant buffer. |
| `ModelCallCompleted` | Mark model call as completed/failed from payload outcome. |
| `AssistantTurnCompleted` | Finalize assistant text from transcript/diagnostics if available. |
| `TaskStateChanged` | Update latest task id/state. |
| `ToolCallRequested` / `ToolCallStarted` / `ToolCallCompleted` | Update tool activity list. |
| `ApprovalRequired` / `ApprovalResolved` | Update approval panel and enabled control actions. |
| `SessionInterrupted` / `SessionResumed` | Update session lifecycle state. |

If a payload cannot be parsed, clients must still display the event kind and raw payload. Payload parse failure is a presentation degradation, not a runtime failure.

## Task 1: Extend CLI Runtime Event Projection

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI projection unit test**

Add a test to `cli_smoke.rs`:

```rust
#[test]
fn cli_formats_streaming_runtime_events_with_cursor_metadata() {
    let event = zen_agent_cli::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "AssistantDelta".to_owned(),
        payload_json: r#"{"task_id":"task-1","delta_text":"hello","delta_index":0,"is_final_delta":false}"#.to_owned(),
        recorded_at: "2026-05-06T00:00:00Z".to_owned(),
        requested_after_sequence_no: 3,
        latest_sequence_no: 9,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };

    let line = zen_agent_cli::format_runtime_event_line(&event);

    assert!(line.contains("7/9"));
    assert!(line.contains("LIVE"));
    assert!(line.contains("AssistantDelta"));
    assert!(line.contains("hello"));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_formats_streaming_runtime_events_with_cursor_metadata -- --exact
```

Expected: FAIL because `RuntimeEventSnapshot` does not carry M1 watch metadata and no formatter exists.

**Step 3: Extend CLI event snapshot**

In `bins/zen-agent-cli/src/client.rs`, extend `RuntimeEventSnapshot`:

```rust
pub struct RuntimeEventSnapshot {
    pub session_id: String,
    pub sequence_no: u64,
    pub event_type: String,
    pub payload_json: String,
    pub recorded_at: String,
    pub requested_after_sequence_no: u64,
    pub latest_sequence_no: u64,
    pub replay_kind: String,
    pub stream_terminal: bool,
}
```

Update all non-watch mappers to set neutral values:

```rust
requested_after_sequence_no: 0,
latest_sequence_no: event.sequence_no,
replay_kind: String::new(),
stream_terminal: false,
```

Update `watch_session_events_until(...)` to map the real reply metadata:

```rust
requested_after_sequence_no: event.requested_after_sequence_no,
latest_sequence_no: event.latest_sequence_no,
replay_kind: event.replay_kind,
stream_terminal: event.stream_terminal,
```

**Step 4: Add CLI formatter helpers**

In `bins/zen-agent-cli/src/lib.rs`, add:

```rust
pub fn format_runtime_event_line(event: &client::RuntimeEventSnapshot) -> String {
    let summary = runtime_event_summary(event);
    let replay = if event.replay_kind.is_empty() {
        "SNAPSHOT"
    } else {
        event.replay_kind.as_str()
    };
    format!(
        "{}/{} {} {} {}",
        event.sequence_no, event.latest_sequence_no, replay, event.event_type, summary
    )
}

fn runtime_event_summary(event: &client::RuntimeEventSnapshot) -> String {
    match event.event_type.as_str() {
        "AssistantDelta" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .and_then(|value| value.get("delta_text").and_then(|text| text.as_str()).map(str::to_owned))
            .unwrap_or_else(|| event.payload_json.clone()),
        "TaskStateChanged" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .map(|value| {
                format!(
                    "{} -> {}",
                    value.get("from_state").and_then(|state| state.as_str()).unwrap_or(""),
                    value.get("to_state").and_then(|state| state.as_str()).unwrap_or("")
                )
            })
            .unwrap_or_else(|| event.payload_json.clone()),
        _ => event.payload_json.clone(),
    }
}
```

Add `serde_json.workspace = true` to `bins/zen-agent-cli/Cargo.toml`.

**Step 5: Use formatter in watch command**

Replace the current `run_watch_events_command(...)` line formatter with:

```rust
let lines = events
    .iter()
    .map(format_runtime_event_line)
    .collect::<Vec<_>>();
```

Keep `watch-task` unchanged in this task.

**Step 6: Run CLI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-cli/Cargo.toml bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: format cli streaming runtime events"
```

## Task 2: Add CLI Streaming Prompt And Watch Cursor Options

**Files:**

- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing parser test for streaming flags**

Extend `cli_parser_accepts_chat_workflow_commands`:

```rust
let cli = Cli::parse_from([
    "zen-agent-cli",
    "prompt",
    "session-1",
    "hello",
    "--stream",
    "--stream-limit",
    "8",
]);
match cli.command {
    Command::Prompt {
        session_id,
        prompt_text,
        stream,
        stream_limit,
        ..
    } => {
        assert_eq!(session_id, "session-1");
        assert_eq!(prompt_text, "hello");
        assert!(stream);
        assert_eq!(stream_limit, 8);
    }
    other => panic!("unexpected command: {other:?}"),
}

let cli = Cli::parse_from([
    "zen-agent-cli",
    "watch-events",
    "session-1",
    "--after-sequence-no",
    "7",
    "--replay-limit",
    "32",
    "--limit",
    "4",
]);
match cli.command {
    Command::WatchEvents {
        session_id,
        after_sequence_no,
        replay_limit,
        limit,
    } => {
        assert_eq!(session_id, "session-1");
        assert_eq!(after_sequence_no, 7);
        assert_eq!(replay_limit, 32);
        assert_eq!(limit, 4);
    }
    other => panic!("unexpected command: {other:?}"),
}
```

**Step 2: Run parser test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli cli_parser_accepts_chat_workflow_commands -- --exact
```

Expected: FAIL because `Prompt` and `WatchEvents` do not expose those options.

**Step 3: Extend CLI command variants**

In `bins/zen-agent-cli/src/main.rs`:

```rust
Prompt {
    session_id: String,
    prompt_text: String,
    #[arg(long = "skill")]
    skill_names: Vec<String>,
    #[arg(long)]
    stream: bool,
    #[arg(long, default_value_t = 16)]
    stream_limit: usize,
},
WatchEvents {
    session_id: String,
    #[arg(long, default_value_t = 1)]
    after_sequence_no: u64,
    #[arg(long, default_value_t = 0)]
    replay_limit: u32,
    #[arg(long, default_value_t = 8)]
    limit: usize,
},
```

Update all existing pattern matches to bind or ignore the new fields.

**Step 4: Add bounded watch client method**

Change `watch_session_events_until(...)` signature in `bins/zen-agent-cli/src/client.rs`:

```rust
pub async fn watch_session_events_until(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    replay_limit: u32,
    limit: usize,
) -> Result<Vec<RuntimeEventSnapshot>>
```

Pass `replay_limit` to `WatchSessionEventsRequest`.

Update existing callers to pass `0` where default service behavior is wanted.

Keep this helper batch-oriented: it should return after `limit` events or stream closure. Do not rely on it by itself as the terminal condition for `prompt --stream`.

**Step 5: Add streaming prompt command helper**

In `bins/zen-agent-cli/src/lib.rs`, add a small terminal detector plus the streaming helper:

```rust
fn is_terminal_prompt_event(event: &client::RuntimeEventSnapshot) -> bool {
    match event.event_type.as_str() {
        "AssistantTurnCompleted" | "ApprovalRequired" => true,
        "TaskStateChanged" => serde_json::from_str::<serde_json::Value>(&event.payload_json)
            .ok()
            .and_then(|value| value.get("to_state").and_then(|state| state.as_str()).map(str::to_owned))
            .map(|state| matches!(state.as_str(), "COMPLETED" | "FAILED" | "CANCELED"))
            .unwrap_or(false),
        _ => false,
    }
}

pub async fn run_streaming_prompt_command_with_skills(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
    stream_limit: usize,
) -> Result<String> {
    let before = client::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let mut after_sequence_no = before.runtime_event_count;
    let submit_endpoint = endpoint.clone();
    let submit_session_id = session_id.clone();
    let submit_prompt = prompt_text.clone();
    let submit_skills = skill_names.clone();

    let submit_task = tokio::spawn(async move {
        client::submit_prompt_with_skills(
            submit_endpoint,
            submit_session_id,
            submit_prompt,
            submit_skills,
        )
        .await
    });

    let reply = submit_task.await??;
    let mut events = Vec::new();
    let mut idle_polls = 0usize;

    while events.len() < stream_limit {
        let remaining = stream_limit.saturating_sub(events.len()).min(16);
        let batch = tokio::time::timeout(
            std::time::Duration::from_millis(1500),
            client::watch_session_events_until(
                endpoint.clone(),
                session_id.clone(),
                after_sequence_no,
                64,
                remaining.max(1),
            ),
        )
        .await
        .unwrap_or_else(|_| Ok(Vec::new()))?;

        if batch.is_empty() {
            idle_polls += 1;
            if idle_polls >= 1 {
                break;
            }
            continue;
        }

        idle_polls = 0;
        after_sequence_no = batch
            .last()
            .map(|event| event.sequence_no)
            .unwrap_or(after_sequence_no);
        let reached_terminal = batch.iter().any(is_terminal_prompt_event);
        events.extend(batch);
        if reached_terminal {
            break;
        }
    }

    let mut lines = events.iter().map(format_runtime_event_line).collect::<Vec<_>>();
    lines.push(format!("assistant: {}", reply.assistant_text));
    Ok(lines.join("\n"))
}
```

The stop conditions are part of the contract for `prompt --stream`:

- stop when `AssistantTurnCompleted` is observed
- stop when `ApprovalRequired` is observed
- stop when `TaskStateChanged` reaches `COMPLETED` / `FAILED` / `CANCELED`
- stop when the watch times out idle after the submit reply has already completed
- always keep `after_sequence_no` anchored to `before.runtime_event_count` and advance from streamed events only

Do not introduce an in-memory event bus.

**Step 6: Route `prompt --stream` and watch options**

In `main.rs`, call `run_streaming_prompt_command_with_skills(...)` when `stream` is true. Otherwise preserve the current synchronous prompt behavior.

Update `WatchEvents` branch to pass `after_sequence_no`, `replay_limit`, and `limit`.

**Step 7: Add CLI streaming prompt smoke**

Add:

```rust
#[tokio::test]
async fn streaming_prompt_command_prints_service_owned_deltas() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let output = zen_agent_cli::run_streaming_prompt_command_with_skills(
        endpoint.clone(),
        session_id,
        "hello streaming cli".to_owned(),
        vec![],
        12,
    )
    .await?;

    assert!(output.contains("AssistantDelta"));
    assert!(output.contains("ModelCallStarted"));
    assert!(output.contains("AssistantTurnCompleted"));
    assert!(output.contains("assistant: stub-echo: hello streaming cli"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 8: Run CLI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke streaming_prompt_command_prints_service_owned_deltas -- --exact
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli streaming prompt"
```

## Task 3: Surface CLI Control Errors With Operator Categories

**Files:**

- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing formatting tests**

Add:

```rust
#[test]
fn cli_formats_control_plane_errors_with_operator_category() {
    let provider = zen_agent_cli::format_operator_error("missing api key env value for OPENAI_API_KEY");
    assert!(provider.contains("category: provider/profile"));
    assert!(provider.contains("OPENAI_API_KEY"));

    let approval = zen_agent_cli::format_operator_error("approval request already resolved");
    assert!(approval.contains("category: approval"));

    let context = zen_agent_cli::format_operator_error("context pressure exceeded");
    assert!(context.contains("category: context"));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_formats_control_plane_errors_with_operator_category -- --exact
```

Expected: FAIL because no categorizer exists.

**Step 3: Add category formatter**

In `bins/zen-agent-cli/src/lib.rs`, add:

```rust
pub fn format_operator_error(message: &str) -> String {
    let category = if message.contains("approval") {
        "approval"
    } else if message.contains("context") || message.contains("compression") || message.contains("memory") {
        "context"
    } else if message.contains("provider")
        || message.contains("model")
        || message.contains("api key")
        || message.contains("OPENAI_API_KEY")
    {
        "provider/profile"
    } else if message.contains("task") || message.contains("session") {
        "runtime"
    } else {
        "unknown"
    };
    format!("category: {category}\nerror: {message}\n")
}
```

Keep this deliberately presentation-only. Do not change gRPC error contracts in M2.

**Step 4: Use category formatter at CLI process boundary**

In `bins/zen-agent-cli/src/main.rs`, replace direct `?` from the command execution branch only if doing so does not make the code noisy:

```rust
if let Err(error) = run_cli(cli).await {
    eprint!("{}", zen_agent_cli::format_operator_error(&error.to_string()));
    std::process::exit(1);
}
```

If extracting `run_cli(cli)` is too large for this step, keep the formatter exported and covered by tests; integrate the process boundary in Task 8.

**Step 5: Run CLI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: classify cli operator errors"
```

## Task 4: Add TUI Client Command And Watch Surface

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI client smoke**

Add:

```rust
#[tokio::test]
async fn tui_client_can_submit_watch_and_approve_without_runtime_ownership() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let before = zen_agent_tui::client::fetch_session_snapshot(endpoint.clone(), session_id.clone()).await?;
    let reply = zen_agent_tui::client::submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "hello tui client".to_owned(),
        vec![],
    )
    .await?;
    let events = zen_agent_tui::client::watch_session_events_until(
        endpoint.clone(),
        session_id,
        before.runtime_event_count,
        64,
        8,
    )
    .await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello tui client");
    assert!(events.iter().any(|event| event.event_type == "AssistantDelta"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_client_can_submit_watch_and_approve_without_runtime_ownership -- --exact
```

Expected: FAIL because TUI client lacks submit/watch command methods.

**Step 3: Add TUI snapshots**

In `bins/zen-agent-tui/src/client.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptSnapshot {
    pub session_id: String,
    pub assistant_text: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: String,
    pub approval_request_state: String,
    pub applied_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseSnapshot {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
}
```

Extend `RuntimeEventSnapshot` with M1 watch metadata just as in CLI:

```rust
pub requested_after_sequence_no: u64,
pub latest_sequence_no: u64,
pub replay_kind: String,
pub stream_terminal: bool,
```

**Step 4: Add TUI gRPC command methods**

Import the missing generated clients/messages:

```rust
approval_control_client::ApprovalControlClient,
CancelTaskRequest,
InterruptSessionRequest,
RespondApprovalRequest,
ResumeSessionRequest,
SubmitPromptRequest,
WatchSessionEventsRequest,
```

Add:

```rust
pub async fn submit_prompt(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot>

pub async fn respond_approval(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
) -> Result<ApprovalResponseSnapshot>

pub async fn interrupt_session(endpoint: String, session_id: String) -> Result<SessionSnapshot>
pub async fn resume_session(endpoint: String, session_id: String) -> Result<SessionSnapshot>
pub async fn cancel_task(endpoint: String, task_id: String, note: String) -> Result<TaskSnapshot>
pub async fn watch_session_events_until(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    replay_limit: u32,
    limit: usize,
) -> Result<Vec<RuntimeEventSnapshot>>
```

All methods must use gRPC only.

**Step 5: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_client_can_submit_watch_and_approve_without_runtime_ownership -- --exact
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add tui control client methods"
```

## Task 5: Add TUI Interactive Chat State Reducer

**Files:**

- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing reducer test**

Add:

```rust
#[test]
fn tui_chat_state_reduces_streaming_events_into_renderable_state() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());

    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        sequence_no: 2,
        event_type: "ModelCallStarted".to_owned(),
        payload_json: r#"{"task_id":"task-1","provider":"stub","model":"stub"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        sequence_no: 3,
        event_type: "AssistantDelta".to_owned(),
        payload_json: r#"{"task_id":"task-1","delta_text":"hello","delta_index":0,"is_final_delta":false}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        sequence_no: 4,
        event_type: "TaskStateChanged".to_owned(),
        payload_json: r#"{"task_id":"task-1","from_state":"RUNNING","to_state":"COMPLETED","reason":"done"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 4,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert_eq!(state.assistant_stream_text, "hello");
    assert_eq!(state.latest_task_state.as_deref(), Some("COMPLETED"));
    assert_eq!(state.latest_sequence_no, 4);
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_reduces_streaming_events_into_renderable_state -- --exact
```

Expected: FAIL because no interactive state reducer exists.

**Step 3: Add interactive state type**

In `bins/zen-agent-tui/src/ui.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveChatState {
    pub session_id: String,
    pub composer_text: String,
    pub transcript_lines: Vec<String>,
    pub assistant_stream_text: String,
    pub latest_task_id: Option<String>,
    pub latest_task_state: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_state: Option<String>,
    pub latest_tool_activity: Vec<String>,
    pub latest_context_signal: Option<String>,
    pub consumed_tool_units: u32,
    pub max_tool_units: u32,
    pub latest_sequence_no: u64,
    pub status_line: String,
    pub runtime_events: Vec<crate::client::RuntimeEventSnapshot>,
}
```

Add constructor:

```rust
impl InteractiveChatState {
    pub fn for_session(session_id: String) -> Self { ... }
}
```

**Step 4: Implement event reducer**

Add `apply_runtime_event(&mut self, event: &crate::client::RuntimeEventSnapshot)` with these minimal behaviors:

- Always update `latest_sequence_no`.
- For `UserPromptSubmitted`, parse `prompt_text` and append a `user: ...` line if the service-owned transcript has not already supplied it.
- For `AssistantDelta`, parse `delta_text` and append it to `assistant_stream_text`.
- For `AssistantTurnCompleted`, parse `assistant_text`, append `assistant: ...` to `transcript_lines`, and clear the in-flight `assistant_stream_text`.
- For `TaskStateChanged`, parse `task_id` and `to_state`.
- For `ApprovalRequired`, parse `approval_request_id` and set state to `PENDING`.
- For `ApprovalResolved`, parse `approval_request_id` and `decision`.
- For tool events, push a short `"ToolCallStarted native.echo"` / `"ToolCallCompleted native.echo"` style line.
- For `ContextSignalEmitted`, parse `pressure_state`.
- On parse failure, set `status_line` to `"event payload parse degraded: <EventKind>"` and keep the raw event in `runtime_events`.

Use `serde_json::Value`, not ad hoc splitting. Add `serde_json.workspace = true` to `bins/zen-agent-tui/Cargo.toml`.

**Step 5: Seed state from existing snapshots**

Add:

```rust
impl InteractiveChatState {
    pub fn apply_chat_snapshot(&mut self, snapshot: &ChatWorkflowSnapshot) { ... }
}
```

This should:

- replace `transcript_lines` from `snapshot.transcript.items`
- copy latest task / approval / budget context from the snapshot
- reset `assistant_stream_text` before replaying recent runtime events so only still-in-flight deltas remain
- apply each recent runtime event after the transcript snapshot is loaded

Do treat transcript as a service projection worth rendering. Do not treat it as client-owned runtime truth.

**Step 6: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_chat_state_reduces_streaming_events_into_renderable_state -- --exact
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/Cargo.toml bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: reduce tui streaming chat state"
```

## Task 6: Render TUI Interactive Chat Surface

**Files:**

- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing render test**

Add:

```rust
#[test]
fn tui_interactive_chat_surface_renders_composer_stream_and_controls() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.composer_text = "hello".to_owned();
    state.transcript_lines = vec!["user: hello".to_owned()];
    state.assistant_stream_text = "streaming reply".to_owned();
    state.latest_task_id = Some("task-1".to_owned());
    state.latest_task_state = Some("RUNNING".to_owned());
    state.latest_approval_request_id = Some("approval-1".to_owned());
    state.latest_approval_state = Some("PENDING".to_owned());
    state.latest_context_signal = Some("OK".to_owned());
    state.consumed_tool_units = 1;
    state.max_tool_units = 12;
    state.latest_tool_activity.push("ToolCallStarted native.echo".to_owned());

    let rendered = zen_agent_tui::ui::render_interactive_chat_to_string(&state, 120, 32);

    assert!(rendered.contains("session-1"));
    assert!(rendered.contains("user: hello"));
    assert!(rendered.contains("streaming reply"));
    assert!(rendered.contains("hello"));
    assert!(rendered.contains("approval-1"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("native.echo"));
    assert!(rendered.contains("OK"));
    assert!(rendered.contains("1/12"));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_interactive_chat_surface_renders_composer_stream_and_controls -- --exact
```

Expected: FAIL because no interactive renderer exists.

**Step 3: Add interactive draw function**

In `bins/zen-agent-tui/src/ui.rs`, add:

```rust
pub fn draw_interactive_chat(frame: &mut Frame, state: &InteractiveChatState)
```

Use a layout with stable heights:

- Top status: session id, latest sequence, task state, approval state, context signal, and budget usage (`consumed_tool_units/max_tool_units`).
- Main transcript/stream area: service-owned transcript history plus current in-flight `assistant_stream_text`.
- Tool/approval area: latest tool activity and pending approval details.
- Composer area: current input buffer and compact status line.

Do not nest cards. Existing ratatui `Block` usage is acceptable for terminal panels.

**Step 4: Add render helper**

Add:

```rust
pub fn render_interactive_chat_to_string(
    state: &InteractiveChatState,
    width: u16,
    height: u16,
) -> String
```

Use `TestBackend` like existing render helpers.

**Step 5: Replace stale composer copy**

In `draw_chat_workflow(...)`, replace:

```rust
"Use CLI prompt {} <text> to submit a message in M4."
```

with a neutral composer snapshot such as:

```rust
"composer: "
```

M2 should not ship a UI saying chat submission is a future milestone.

**Step 6: Run TUI render tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_interactive_chat_surface_renders_composer_stream_and_controls -- --exact
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: render tui interactive chat"
```

## Task 7: Implement TUI Interactive Chat Loop

**Files:**

- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing scripted interaction test**

Add a test helper-oriented smoke:

```rust
#[tokio::test]
async fn tui_interactive_chat_script_submits_prompt_and_streams_reply() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_interactive_chat_script_for_test(
        endpoint.clone(),
        session_id,
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type("hello tui interactive".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent("AssistantTurnCompleted".to_owned()),
        ],
        120,
        32,
    )
    .await?;

    assert!(rendered.contains("user: hello tui interactive"));
    assert!(rendered.contains("assistant: stub-echo: hello tui interactive"));
    assert!(rendered.contains("AssistantTurnCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_interactive_chat_script_submits_prompt_and_streams_reply -- --exact
```

Expected: FAIL because no interactive loop or scripted helper exists.

**Step 3: Add test action enum**

In `bins/zen-agent-tui/src/lib.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveChatTestAction {
    Type(String),
    Submit,
    Approve(String),
    Deny(String),
    Interrupt,
    Resume,
    CancelLatestTask(String),
    WaitForEvent(String),
}
```

**Step 4: Add scripted test runner**

Add:

```rust
pub async fn run_interactive_chat_script_for_test(
    endpoint: String,
    session_id: String,
    actions: Vec<InteractiveChatTestAction>,
    width: u16,
    height: u16,
) -> Result<String>
```

Implementation:

- Fetch `fetch_chat_workflow_snapshot(...)`.
- Build `InteractiveChatState` and apply snapshot.
- Track `after_sequence_no` from snapshot/session runtime count.
- For `Type`, append to `state.composer_text`.
- For `Submit`, call `client::submit_prompt(...)` with `state.composer_text`, then clear composer.
- For `WaitForEvent(kind)`, loop on `client::watch_session_events_until(..., after_sequence_no, 64, 16)`, apply each batch, advance `after_sequence_no`, and stop when `kind` is seen or an idle timeout fires.
- After `AssistantTurnCompleted`, `ApprovalRequired`, or terminal `TaskStateChanged`, call `fetch_chat_workflow_snapshot(...)` and `state.apply_chat_snapshot(&snapshot)` to resync transcript and budget from the service projection.
- For approval/interrupt/resume/cancel actions, call the corresponding TUI client method and update state from diagnostics.
- Return `ui::render_interactive_chat_to_string(...)`.

This scripted helper is the acceptance harness for logic; the real terminal loop can share the same state/reducer.

**Step 5: Add terminal loop entry point**

Add:

```rust
pub async fn run_interactive_chat_terminal(
    endpoint: String,
    session_id: String,
) -> Result<()>
```

Use `crossterm` event polling and `ratatui` terminal drawing:

- Fetch the initial chat snapshot, seed `InteractiveChatState`, and initialize `after_sequence_no`.
- Spawn a background watch pump with `tokio::sync::mpsc` that repeatedly calls `client::watch_session_events_until(endpoint.clone(), session_id.clone(), after_sequence_no, 64, 16)`, forwards each event to the UI loop, and advances the cursor.
- If the watch pump hits a transport error or idle timeout, set `state.status_line` to a reconnect note, sleep briefly, and reopen `WatchSessionEvents` from `state.latest_sequence_no` so disconnects do not drop service-owned progress.
- In the foreground loop, drain pending events from the channel on every tick, apply them to `InteractiveChatState`, and redraw before processing keyboard input.
- After `AssistantTurnCompleted`, `ApprovalRequired`, or any control action reply, refresh `fetch_chat_workflow_snapshot(...)` and call `state.apply_chat_snapshot(&snapshot)` so the interactive surface keeps service-owned transcript and budget projections in sync.
- printable chars append to composer
- Backspace removes char
- Enter submits composer via `SubmitPrompt`
- Ctrl-A approves latest pending approval with note `"approved from tui"`
- Ctrl-D denies latest pending approval with note `"denied from tui"`
- Ctrl-I interrupts session
- Ctrl-R resumes session
- Ctrl-X cancels latest task with note `"canceled from tui"`
- Esc exits

Keep the key handling small and test most behavior through `run_interactive_chat_script_for_test`.

**Step 6: Wire `--view chat` to interactive loop**

In `bins/zen-agent-tui/src/main.rs`, add:

```rust
#[arg(long)]
once: bool,
```

For `View::Chat`:

- If `--once`, keep current snapshot render.
- Otherwise call `run_interactive_chat_terminal(...)`.

Update tests or profile helpers to use `run_chat_once_for_test` directly, so existing smoke tests stay deterministic.

**Step 7: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_interactive_chat_script_submits_prompt_and_streams_reply -- --exact
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/src/main.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add tui interactive chat loop"
```

## Task 8: Add TUI Approval And Control Script Coverage

**Files:**

- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing approval/control script test**

Add:

```rust
#[tokio::test]
async fn tui_interactive_chat_script_handles_approval_interrupt_resume_and_cancel() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_interactive_chat_script_for_test(
        endpoint.clone(),
        session_id.clone(),
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type(
                "tool:native.fs.write {\"path\":\"m2.txt\",\"content\":\"ok\"}".to_owned(),
            ),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent("ApprovalRequired".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Approve("approved from tui script".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Interrupt,
            zen_agent_tui::InteractiveChatTestAction::Resume,
        ],
        120,
        32,
    )
    .await?;

    assert!(rendered.contains("ApprovalRequired") || rendered.contains("APPROVED"));
    assert!(rendered.contains("APPROVED"));
    assert!(rendered.contains("SessionResumed") || rendered.contains("IDLE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_interactive_chat_script_handles_approval_interrupt_resume_and_cancel -- --exact
```

Expected: FAIL if the scripted runner does not yet refresh approval/session state correctly.

**Step 3: Refresh diagnostics after control actions**

In `run_interactive_chat_script_for_test`, after `Approve`, `Deny`, `Interrupt`, `Resume`, and `CancelLatestTask`, call:

```rust
let snapshot = client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone()).await?;
state.apply_chat_snapshot(&snapshot);
```

For approval actions, use `state.latest_approval_request_id` unless the action supplies an explicit id in a later refactor. If no approval is pending, set `state.status_line = "no pending approval"`.

**Step 4: Ensure renderer surfaces control outcomes**

Make sure `draw_interactive_chat(...)` includes:

- `latest_approval_request_id`
- `latest_approval_state`
- `latest_task_id`
- `latest_task_state`
- `status_line`
- recent runtime event kinds

**Step 5: Run focused TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_interactive_chat_script_handles_approval_interrupt_resume_and_cancel -- --exact
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: cover tui interactive controls"
```

## Task 9: M2 Service Boundary And Documentation Closure

**Files:**

- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Optional Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md` only for clarified M2 semantics
- Test: listed test files

**Step 1: Add no-direct-storage guard tests**

Add tests that scan client source for forbidden SQLite/provider ownership imports:

```rust
#[test]
fn cli_client_remains_thin_control_plane_client() {
    let source = include_str!("../src/client.rs");
    assert!(!source.contains("sqlx"));
    assert!(!source.contains("Sqlite"));
    assert!(!source.contains("OpenAiCompatibleChatModel"));
}

#[test]
fn tui_client_remains_thin_control_plane_client() {
    let source = include_str!("../src/client.rs");
    assert!(!source.contains("sqlx"));
    assert!(!source.contains("Sqlite"));
    assert!(!source.contains("OpenAiCompatibleChatModel"));
}
```

Put each test in its own crate's smoke test file.

**Step 2: Run guard tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_client_remains_thin_control_plane_client -- --exact
cargo test -p zen-agent-tui --test tui_smoke tui_client_remains_thin_control_plane_client -- --exact
```

Expected: PASS.

**Step 3: Add M2 implementation plan link**

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`, under `V0.3-M2`, add:

```markdown
**实施计划：**

- `docs/plans/v0.3/2026-05-06-v0-3-m2-interactive-tui-cli-local-console-implementation-plan.md`
```

Do not mark M2 complete until implementation and verification are done.

**Step 4: Run M2 acceptance tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 5: Run milestone evidence commands**

Run:

```bash
cargo test -p zen-agent-tui tui_interactive_chat_smoke -q
cargo test -p zen-agent-tui tui_streaming_render_smoke -q
cargo test -p zen-agent-cli cli_streaming_chat_smoke -q
cargo test -p zen-agent-service grpc_smoke -q
```

If these exact named aliases do not exist, add thin alias tests that call the same assertions from the new M2 smoke coverage. Keep aliases small; do not duplicate large server setup unnecessarily.

**Step 6: Commit**

```bash
git add bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md
git commit -m "docs: link v0.3 m2 implementation plan"
```

Only include `v0.3-design.md` if it was actually changed.

## Final M2 Verification

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -q
```

Expected: PASS.

## M2 Completion Criteria

`V0.3-M2` is complete when all of the following are true:

- CLI can submit a prompt and print service-owned streaming events including `AssistantDelta`.
- CLI `prompt --stream` stops on terminal/approval runtime conditions instead of waiting forever for an arbitrary event count.
- CLI watch can reconnect from an explicit sequence cursor and show replay/live metadata.
- TUI chat view accepts composer input and submits `SubmitPrompt` through gRPC.
- TUI renders service-owned transcript history, in-flight assistant deltas, task state, tool activity, approval state, budget/context signal, and recent runtime events.
- TUI can approve, deny, interrupt, resume, and cancel through service gRPC surfaces.
- TUI/CLI disconnects do not affect service-owned tasks; reconnect reads state from diagnostics/watch and resyncs transcript/budget projections.
- TUI/CLI do not read SQLite, call providers, execute tools, or own session/task/runtime truth.

## Explicit Non-Goals For M2

- No model switching/provider profile UI beyond displaying classified errors.
- No context compression/recovery implementation.
- No memory recall/write UX.
- No shell secret redaction or remembered approval implementation.
- No new service-side runtime event semantics unless tests reveal an M1 mapping bug.
- No web dashboard, MCP/ACP/browser/plugin/gateway parity, multi-user/team/operator cockpit scope.
