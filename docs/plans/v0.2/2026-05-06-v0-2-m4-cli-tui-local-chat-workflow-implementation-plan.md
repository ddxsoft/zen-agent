# V0.2-M4 CLI/TUI Local Chat Workflow Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Let a local user complete the main Agent workflow through CLI/TUI: start a session, submit a prompt, handle approval, inspect task/session state, and read transcript without using gateway commands or direct store access.

**Architecture:** Keep `zen-agent-service` as the only runtime owner and reuse the existing gRPC control-plane RPCs already present after M1-M3: `StartSession`, `SubmitPrompt`, `RespondApproval`, `GetSession`, `GetSessionTranscript`, diagnostics, and watch streams. M4 is a client-surface milestone: add thin CLI/TUI wrappers, formatting, and smoke tests over existing service-owned runtime behavior; do not add SQLite reads, runtime orchestration in clients, new native tools, or M5 background scheduler hardening.

**Tech Stack:** Rust workspace, `clap`, `tonic`, `ratatui`, `tokio`, existing `zen_agent_proto::control` clients, existing service test harnesses, profile-local client config.

## Current Code Baseline

M3 is treated as complete for this split because the codebase already contains:

- `native.fs.read`, `native.fs.write`, and `native.shell.run` registrations and adapter tests.
- Explicit `workspace_root` in service config and `ToolExecutionContext`.
- Policy and sandbox profiles for `WORKSPACE_READ`, `WORKSPACE_WRITE`, and `WORKSPACE_SHELL`.
- gRPC support for `StartSession`, `SubmitPrompt`, `RespondApproval`, `GetSessionTranscript`, diagnostics, task list, and watch streams.

M4 starts from this client baseline:

- `bins/zen-agent-cli/src/client.rs` can fetch status, transcript, tasks, diagnostics, gateway prompts, interrupt/resume, and watches, but has no first-class `start_session`, `submit_prompt`, or `respond_approval` helpers.
- `bins/zen-agent-cli/src/main.rs` exposes operational commands, but not `start-session`, `prompt`, `approve`, or `deny`.
- `bins/zen-agent-tui/src/ui.rs` renders status/tasks/session diagnostics/transcript panels, but has no chat-oriented screen combining transcript, composer intent, task state, and approval state.
- `bins/zen-agent-tui/src/main.rs` has status/tasks/session/task views only; no `--view chat`.
- Existing CLI/TUI tests seed sessions by calling proto clients directly. M4 should move the user workflow into the binaries' own client/library APIs.

## M4 Scope

In scope:

- Add CLI commands:
  - `start-session`
  - `prompt <session-id> <prompt-text>`
  - `approve <approval-request-id>`
  - `deny <approval-request-id>`
  - make existing `transcript`, `inspect-session`, `task`, and `inspect-task` usable as the inspection path for the chat workflow.
- Add CLI library functions and client helpers for the same operations.
- Add TUI chat-oriented snapshot and renderer:
  - transcript
  - composer placeholder or submitted prompt context
  - latest task state
  - latest approval state and approval request id
  - minimal diagnostics/runtime events
- Add a TUI `--view chat --session-id <id>` path that renders the chat screen from service data.
- Update local self-host quickstart so the main path uses CLI/TUI direct local workflow, not gateway loopback.
- Update master plan and milestones statuses/links.

Out of scope:

- No new proto RPC unless an existing RPC cannot express the workflow.
- No interactive multiline TUI composer loop in M4; a read-only chat screen plus CLI prompt submission is enough for the milestone exit.
- No M5 operational scheduler work.
- No filesystem-backed skills.
- No direct SQLite reads from CLI/TUI.

## User Workflow Contract

The M4 happy path must be:

```text
zen-agent-cli start-session
zen-agent-cli prompt <session-id> "hello"
zen-agent-cli transcript <session-id>
zen-agent-cli prompt <session-id> 'tool:native.fs.write {"path":"note.txt","content":"updated"}'
zen-agent-cli inspect-session <session-id>
zen-agent-cli approve <approval-request-id> --note "ok"
zen-agent-cli transcript <session-id>
zen-agent-tui --view chat --session-id <session-id>
```

All commands must connect through control-plane gRPC using the same `--endpoint` / `--profile-dir` resolution already used by existing CLI/TUI commands.

## Task 1: Add CLI Client Helpers For Session Prompt And Approval

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI library tests**

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add tests that call new library functions:

```rust
#[tokio::test]
async fn start_session_command_reports_created_session() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;

    assert!(output.contains("session_id:"));
    assert!(output.contains("state: IDLE"));
    assert!(output.contains("last_event_type: SessionStarted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Add a second failing test for prompt submission:

```rust
#[tokio::test]
async fn prompt_command_submits_user_prompt_and_prints_assistant_reply() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let output = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id,
        "hello cli".to_owned(),
    )
    .await?;

    assert!(output.contains("task_id:"));
    assert!(output.contains("task_state: COMPLETED"));
    assert!(output.contains("assistant: stub-echo: hello cli"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run tests to verify failure**

Run: `cargo test -p zen-agent-cli --test cli_smoke start_session_command_reports_created_session -- --exact`

Expected: FAIL because `run_start_session_command` does not exist.

Run: `cargo test -p zen-agent-cli --test cli_smoke prompt_command_submits_user_prompt_and_prints_assistant_reply -- --exact`

Expected: FAIL because `run_prompt_command` does not exist.

**Step 3: Implement client helpers**

In `bins/zen-agent-cli/src/client.rs`, import:

```rust
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient,
    session_control_client::SessionControlClient,
    RespondApprovalRequest, StartSessionRequest, SubmitPromptRequest,
};
```

Add snapshots:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: u64,
    pub last_event_type: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: String,
    pub approval_request_state: String,
    pub background_job_id: String,
    pub background_job_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResponseSnapshot {
    pub approval_request_id: String,
    pub approval_state: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
}
```

Add helpers:

```rust
pub async fn start_session(endpoint: String) -> Result<SessionSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session.start_session(StartSessionRequest {}).await?.into_inner();
    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn submit_prompt(
    endpoint: String,
    session_id: String,
    prompt_text: String,
) -> Result<SubmitPromptSnapshot> {
    let mut session = SessionControlClient::connect(endpoint).await?;
    let reply = session
        .submit_prompt(SubmitPromptRequest { session_id, prompt_text })
        .await?
        .into_inner();
    Ok(SubmitPromptSnapshot { /* map all fields */ })
}

pub async fn respond_approval(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
) -> Result<ApprovalResponseSnapshot> {
    let mut approval = ApprovalControlClient::connect(endpoint).await?;
    let reply = approval
        .respond_approval(RespondApprovalRequest {
            approval_request_id,
            decision,
            note,
        })
        .await?
        .into_inner();
    Ok(ApprovalResponseSnapshot { /* map all fields */ })
}
```

In `bins/zen-agent-cli/src/lib.rs`, add:

```rust
pub async fn run_start_session_command(endpoint: String) -> Result<String> {
    let snapshot = client::start_session(endpoint).await?;
    Ok(format!(
        "session_id: {}\nstate: {}\nworkspace_id: {}\nruntime_event_count: {}\nlast_event_type: {}\n",
        snapshot.session_id,
        snapshot.lifecycle_state,
        snapshot.workspace_id,
        snapshot.runtime_event_count,
        snapshot.last_event_type,
    ))
}

pub async fn run_prompt_command(
    endpoint: String,
    session_id: String,
    prompt_text: String,
) -> Result<String> {
    let snapshot = client::submit_prompt(endpoint, session_id, prompt_text).await?;
    Ok(format!(
        concat!(
            "session_id: {session_id}\n",
            "task_id: {task_id}\n",
            "task_state: {task_state}\n",
            "approval_request_id: {approval_request_id}\n",
            "approval_state: {approval_state}\n",
            "background_job_id: {background_job_id}\n",
            "background_state: {background_state}\n",
            "assistant: {assistant}\n"
        ),
        session_id = snapshot.session_id,
        task_id = snapshot.task_id,
        task_state = snapshot.task_lifecycle_state,
        approval_request_id = snapshot.approval_request_id,
        approval_state = snapshot.approval_request_state,
        background_job_id = snapshot.background_job_id,
        background_state = snapshot.background_job_state,
        assistant = snapshot.assistant_text,
    ))
}
```

**Step 4: Run focused tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke start_session_command_reports_created_session -- --exact`

Expected: PASS.

Run: `cargo test -p zen-agent-cli --test cli_smoke prompt_command_submits_user_prompt_and_prints_assistant_reply -- --exact`

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli session prompt client helpers"
```

## Task 2: Expose CLI Start Session And Prompt Commands

**Files:**

- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write command parse tests**

Add unit tests if the binary exposes parseable `Cli`, or add smoke assertions to `status_command_reports_runtime_snapshot()` after implementation. Prefer making the parser testable by changing `Cli` and `Command` visibility to `pub(crate)`.

Expected command shape:

```rust
Command::StartSession
Command::Prompt {
    session_id: String,
    prompt_text: String,
}
```

**Step 2: Run parse tests to verify failure**

Run: `cargo test -p zen-agent-cli --test cli_smoke cli_parser_accepts_chat_workflow_commands -- --exact`

Expected: FAIL until commands exist.

**Step 3: Add `clap` commands**

In `bins/zen-agent-cli/src/main.rs`, extend `Command`:

```rust
StartSession,
Prompt {
    session_id: String,
    prompt_text: String,
},
```

Extend the `match`:

```rust
Command::StartSession => {
    print!("{}", zen_agent_cli::run_start_session_command(endpoint).await?);
}
Command::Prompt { session_id, prompt_text } => {
    print!("{}", zen_agent_cli::run_prompt_command(endpoint, session_id, prompt_text).await?);
}
```

Keep existing `Transcript`, `InspectSession`, and watch commands unchanged.

**Step 4: Run CLI smoke tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: PASS with old operational commands and new chat workflow functions.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: expose cli start session and prompt commands"
```

## Task 3: Add CLI Approve And Deny Workflow

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing approval command tests**

Add an end-to-end CLI library test:

```rust
#[tokio::test]
async fn approve_command_resolves_waiting_approval_task() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"updated\"}".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let approved = zen_agent_cli::run_approve_command(
        endpoint.clone(),
        approval_id,
        "approved by cli smoke".to_owned(),
    )
    .await?;

    assert!(approved.contains("approval_state: APPROVED"));
    assert!(approved.contains("task_state: COMPLETED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Add a deny variant:

```rust
#[tokio::test]
async fn deny_command_resolves_waiting_approval_task_without_execution() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id,
        "approval:deploy prod".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let denied = zen_agent_cli::run_deny_command(
        endpoint.clone(),
        approval_id,
        "not safe".to_owned(),
    )
    .await?;

    assert!(denied.contains("approval_state: DENIED"));
    assert!(denied.contains("task_state:"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Add a local helper:

```rust
fn extract_field(output: &str, field: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{field}: ")))
        .expect(field)
        .trim()
        .to_owned()
}
```

**Step 2: Run tests to verify failure**

Run: `cargo test -p zen-agent-cli --test cli_smoke approve_command_resolves_waiting_approval_task -- --exact`

Expected: FAIL because approval command helpers do not exist.

Run: `cargo test -p zen-agent-cli --test cli_smoke deny_command_resolves_waiting_approval_task_without_execution -- --exact`

Expected: FAIL because deny command helpers do not exist.

**Step 3: Implement approval command formatting**

In `bins/zen-agent-cli/src/lib.rs`:

```rust
pub async fn run_approve_command(
    endpoint: String,
    approval_request_id: String,
    note: String,
) -> Result<String> {
    run_approval_command(endpoint, approval_request_id, "approve".to_owned(), note).await
}

pub async fn run_deny_command(
    endpoint: String,
    approval_request_id: String,
    note: String,
) -> Result<String> {
    run_approval_command(endpoint, approval_request_id, "deny".to_owned(), note).await
}

async fn run_approval_command(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
) -> Result<String> {
    let snapshot = client::respond_approval(endpoint, approval_request_id, decision, note).await?;
    Ok(format!(
        "approval_request_id: {}\napproval_state: {}\ntask_id: {}\ntask_state: {}\n",
        snapshot.approval_request_id,
        snapshot.approval_state,
        snapshot.task_id,
        snapshot.task_lifecycle_state,
    ))
}
```

In `bins/zen-agent-cli/src/main.rs`, add:

```rust
Approve {
    approval_request_id: String,
    #[arg(long, default_value = "approved from cli")]
    note: String,
},
Deny {
    approval_request_id: String,
    #[arg(long, default_value = "denied from cli")]
    note: String,
},
```

Map them to `run_approve_command` and `run_deny_command`.

**Step 4: Run focused tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke approve_command_resolves_waiting_approval_task -- --exact`

Expected: PASS.

Run: `cargo test -p zen-agent-cli --test cli_smoke deny_command_resolves_waiting_approval_task_without_execution -- --exact`

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli approval response workflow"
```

## Task 4: Add CLI Chat Workflow Regression Smoke

**Files:**

- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write the full workflow smoke**

Add one test that represents the M4 exit:

```rust
#[tokio::test]
async fn cli_chat_workflow_covers_prompt_approval_and_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let prompt = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "hello workflow".to_owned(),
    )
    .await?;
    assert!(prompt.contains("assistant: stub-echo: hello workflow"));

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"workflow.txt\",\"content\":\"ok\"}".to_owned(),
    )
    .await?;
    assert!(waiting.contains("approval_state: PENDING"));

    let approval_id = extract_field(&waiting, "approval_request_id");
    let approved = zen_agent_cli::run_approve_command(
        endpoint.clone(),
        approval_id,
        "ok".to_owned(),
    )
    .await?;
    assert!(approved.contains("APPROVED"));

    let transcript = zen_agent_cli::run_transcript_command(endpoint.clone(), session_id).await?;
    assert!(transcript.contains("hello workflow"));
    assert!(transcript.contains("assistant:"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run the workflow smoke**

Run: `cargo test -p zen-agent-cli --test cli_smoke cli_chat_workflow_covers_prompt_approval_and_transcript -- --exact`

Expected: PASS.

**Step 3: Commit**

```bash
git add bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "test: cover cli local chat workflow"
```

## Task 5: Add TUI Chat Snapshot And Renderer

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing renderer test**

Add a pure render test in `tui_smoke.rs`:

```rust
#[test]
fn chat_screen_renders_transcript_task_and_approval_state() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "AssistantTurnCompleted"),
        transcript: transcript_snapshot("session-1", vec![
            ("user", "hello"),
            ("assistant", "stub-echo: hello"),
        ]),
        latest_task: Some(task_snapshot("task-1", "WAITING_APPROVAL")),
        latest_approval: Some(approval_snapshot("approval-1", "PENDING")),
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
    };

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("Chat"));
    assert!(rendered.contains("session-1"));
    assert!(rendered.contains("stub-echo: hello"));
    assert!(rendered.contains("task-1"));
    assert!(rendered.contains("WAITING_APPROVAL"));
    assert!(rendered.contains("approval-1"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("Composer"));
}
```

Use local helper constructors in the test file to keep snapshots readable.

**Step 2: Run test to verify failure**

Run: `cargo test -p zen-agent-tui --test tui_smoke chat_screen_renders_transcript_task_and_approval_state -- --exact`

Expected: FAIL because `ChatWorkflowSnapshot` and `render_chat_workflow_to_string` do not exist.

**Step 3: Add `ChatWorkflowSnapshot`**

In `bins/zen-agent-tui/src/client.rs`:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatWorkflowSnapshot {
    pub session: SessionSnapshot,
    pub transcript: SessionTranscriptSnapshot,
    pub latest_task: Option<TaskSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub budget_usage: BudgetUsageSnapshot,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
}

pub async fn fetch_chat_workflow_snapshot(
    endpoint: String,
    session_id: String,
) -> Result<ChatWorkflowSnapshot> {
    let diagnostics = fetch_session_diagnostics(endpoint.clone(), session_id.clone(), 0, 12).await?;
    let transcript = fetch_session_transcript(endpoint, session_id).await?;
    Ok(ChatWorkflowSnapshot {
        session: diagnostics.session,
        transcript,
        latest_task: diagnostics.latest_task,
        latest_approval: diagnostics.latest_approval,
        budget_usage: diagnostics.budget_usage,
        runtime_events: diagnostics.runtime_events,
    })
}
```

**Step 4: Add chat renderer**

In `bins/zen-agent-tui/src/ui.rs`, add:

```rust
pub fn draw_chat_workflow(frame: &mut Frame, snapshot: &ChatWorkflowSnapshot) {
    let areas = Layout::vertical([
        Constraint::Length(5),
        Constraint::Min(10),
        Constraint::Length(7),
        Constraint::Length(4),
    ])
    .split(frame.area());

    // Header: session state, latest task, approval id/state.
    // Transcript: user/assistant/tool-visible transcript lines.
    // Diagnostics: budget and recent runtime events.
    // Composer: "Use CLI prompt <session-id> <text> to submit a message in M4."
}
```

Keep the renderer deterministic for snapshot tests. The composer is intentionally a placeholder in M4; interactive input can be expanded after the read-only chat screen is stable.

Add:

```rust
pub fn render_chat_workflow_to_string(
    snapshot: &ChatWorkflowSnapshot,
    width: u16,
    height: u16,
) -> String { /* TestBackend render */ }
```

**Step 5: Add library helper**

In `bins/zen-agent-tui/src/lib.rs`:

```rust
pub async fn run_chat_once_for_test(
    endpoint: String,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_chat_workflow_snapshot(endpoint, session_id).await?;
    Ok(ui::render_chat_workflow_to_string(&snapshot, width, height))
}
```

Also add `run_chat_once_with_profile_for_test(...)`.

**Step 6: Run renderer test**

Run: `cargo test -p zen-agent-tui --test tui_smoke chat_screen_renders_transcript_task_and_approval_state -- --exact`

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add tui chat workflow renderer"
```

## Task 6: Expose TUI Chat View And End-To-End Smoke

**Files:**

- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing end-to-end TUI test**

Add:

```rust
#[tokio::test]
async fn tui_chat_view_renders_live_session_workflow() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "hello tui chat").await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.fs.write {\"path\":\"tui.txt\",\"content\":\"ok\"}",
    )
    .await?;

    let rendered =
        zen_agent_tui::run_chat_once_for_test(endpoint.clone(), session_id, 120, 30).await?;

    assert!(rendered.contains("Chat"));
    assert!(rendered.contains("hello tui chat"));
    assert!(rendered.contains("stub-echo: hello tui chat"));
    assert!(rendered.contains("PENDING"));
    assert!(rendered.contains("approval"));
    assert!(rendered.contains("Composer"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run: `cargo test -p zen-agent-tui --test tui_smoke tui_chat_view_renders_live_session_workflow -- --exact`

Expected: FAIL until `run_chat_once_for_test` is wired and renderer includes the required fields.

**Step 3: Add `--view chat`**

In `bins/zen-agent-tui/src/main.rs`:

```rust
enum View {
    Status,
    Tasks,
    Session,
    Task,
    Chat,
}
```

Map:

```rust
View::Chat => {
    let session_id = cli
        .session_id
        .ok_or_else(|| anyhow::anyhow!("--session-id is required for --view chat"))?;
    let snapshot = zen_agent_tui::client::fetch_chat_workflow_snapshot(endpoint, session_id).await?;
    zen_agent_tui::ui::render_chat_workflow_to_terminal(&snapshot)?;
}
```

Add `render_chat_workflow_to_terminal(...)` next to existing terminal renderers.

**Step 4: Run TUI smoke tests**

Run: `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS with existing status/tasks/session/task views unchanged.

**Step 5: Commit**

```bash
git add bins/zen-agent-tui/src/main.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: expose tui chat workflow view"
```

## Task 7: Update Operations Docs And Plan Links

**Files:**

- Modify: `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`
- Modify: `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- Modify: `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`
- Test: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

**Step 1: Update quickstart main path**

In `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`, add a direct local workflow section:

```bash
zen-agent-cli --profile-dir .zen-agent/profile start-session
zen-agent-cli --profile-dir .zen-agent/profile prompt <session-id> "hello from cli"
zen-agent-cli --profile-dir .zen-agent/profile transcript <session-id>
zen-agent-tui --profile-dir .zen-agent/profile --view chat --session-id <session-id>
```

Add approval example:

```bash
zen-agent-cli --profile-dir .zen-agent/profile prompt <session-id> 'tool:native.fs.write {"path":"note.txt","content":"hello"}'
zen-agent-cli --profile-dir .zen-agent/profile inspect-session <session-id>
zen-agent-cli --profile-dir .zen-agent/profile approve <approval-request-id> --note "local write approved"
```

**Step 2: Update config guide command list**

In `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`, add CLI/TUI command references and keep gateway as secondary.

**Step 3: Update milestone statuses**

In `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`:

- Change M3 current status from `ACTIVE` to completed wording if still present.
- Add a link to this M4 plan in the M4 section.
- Clarify M4 scope: client workflow only; operational approval continuation hardening remains M5.

In `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`:

- Set `V0.2-M3` to `DONE`.
- Set `V0.2-M4` to `ACTIVE`.
- Link this plan.
- Update "Current Execution Entry" to M4 and "recently completed" to M3.

**Step 4: Run doc-link guard test**

Run: `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q`

Expected: PASS. If this smoke does not inspect v0.2 docs, still run it as the existing release/doc contract guard.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md docs/plans/v0.2/2026-05-06-v0-2-m4-cli-tui-local-chat-workflow-implementation-plan.md
git commit -m "docs: split v0.2 m4 cli tui chat workflow plan"
```

## Task 8: Final M4 Verification

**Files:**

- No production edits unless verification exposes regressions.

**Step 1: Run focused M4 tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 2: Run M2/M3 regression tests**

Run:

```bash
cargo test -p zen-agent-service --test openai_compatible_service_smoke -q
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke -q
```

Expected: PASS.

**Step 3: Run full workspace check**

Run: `cargo test -q`

Expected: PASS.

**Step 4: Commit only if fixes were required**

```bash
git add <fixed-files>
git commit -m "fix: stabilize v0.2 m4 chat workflow regressions"
```

## M4 Completion Criteria

`V0.2-M4` is complete when all of the following are true:

- CLI can start a session through `StartSession`.
- CLI can submit a prompt through `SubmitPrompt`.
- CLI can approve and deny approval requests through `RespondApproval`.
- CLI can complete `session -> prompt -> approval -> transcript` without gateway commands.
- TUI has a chat-oriented view that renders transcript, latest task state, approval state, and minimal diagnostics.
- TUI chat view reads only through gRPC client helpers and does not read SQLite.
- Local self-host quickstart documents the direct CLI/TUI workflow.
- M3 remains the native tool milestone; M4 does not add new tools or runtime ownership.

## Explicit Non-Goals For M4

- No long-running interactive TUI input loop beyond a stable chat view.
- No background scheduler operational hardening; that is M5.
- No new tool capabilities.
- No local skill discovery; that is M6.
- No gateway platform expansion.
- No direct database access from CLI/TUI.
