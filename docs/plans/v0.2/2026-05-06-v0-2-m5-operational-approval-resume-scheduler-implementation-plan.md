# V0.2-M5 Operational Approval Resume Scheduler Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make approval, resume, background execution, and diagnostics reliable enough for daily local operation after the M4 CLI/TUI workflow.

**Architecture:** Keep `zen-agent-service` as the only runtime owner. M5 hardens existing app/service behavior already present after M1-M4: `RespondApproval`, `InterruptSession`, `ResumeSession`, background scheduler ticks, diagnostics, CLI inspection, and TUI chat/status views. Do not add new tool capabilities, direct SQLite reads from clients, or new gateway/platform scope.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `sqlx/sqlite`, `clap`, `ratatui`, existing `SessionRuntimeAppService`, existing gRPC control-plane clients, profile-local JSON config.

## Current Code Baseline

The codebase already has these M5-adjacent capabilities:

- `SessionRuntimeAppService::respond_approval(...)` can approve or deny pending approval requests.
- Approval of policy-gated tool calls can execute native/legacy tools and complete the task.
- Approval of model-requested tools can resume the model turn loop and complete the task.
- `interrupt_session` blocks new prompt submission until `resume_session`.
- Pending approvals and background jobs survive interrupt/resume.
- `run_due_background_jobs_once(...)` executes due deterministic background jobs.
- `zen-agent-service` starts a fixed 100ms background scheduler loop.
- CLI can call `approve`, `deny`, `interrupt-session`, `resume-session`, `inspect-session`, `inspect-task`, `tasks`, and transcript commands.
- TUI can render status, tasks, session diagnostics, task diagnostics, and chat workflow snapshots.

M5 should therefore be a hardening milestone, not a runtime rewrite.

## M5 Scope

In scope:

- Make deny outcomes assistant-visible in transcript and diagnostics.
- Keep approval response behavior explicit for approved, denied, already-resolved, and canceled/terminal cases.
- Make background scheduler behavior configurable and testable through service config/profile/env.
- Ensure one failing background job does not prevent other due jobs from running in the same tick.
- Improve CLI/TUI operational diagnostics so users can see approval request id/state, background job id/state, task state, resolution notes, and recent runtime/task events.
- Update runbook/operations docs for approval, resume, and scheduler workflows.
- Update master plan and milestone docs to mark M4 done and M5 active.

Out of scope:

- No new native tools.
- No direct client database access.
- No M6 filesystem-backed skills.
- No gateway/platform expansion.
- No multi-user scheduler or distributed job claiming.

## User Workflow Contract

M5 should preserve the M4 happy path and strengthen recovery paths:

```text
zen-agent-cli start-session
zen-agent-cli prompt <session-id> 'tool:native.fs.write {"path":"note.txt","content":"updated"}'
zen-agent-cli inspect-session <session-id>
zen-agent-cli deny <approval-request-id> --note "not safe"
zen-agent-cli transcript <session-id>
zen-agent-cli prompt <session-id> "background:echo hello"
zen-agent-cli inspect-task <task-id>
zen-agent-cli interrupt-session <session-id>
zen-agent-cli resume-session <session-id>
zen-agent-tui --view chat --session-id <session-id>
```

## Task 1: Make Denied Approvals Assistant-Visible

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: Write failing test for generic approval denial transcript**

Add to `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn denied_approval_records_assistant_visible_outcome() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(started.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    let denied = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    let transcript = service.get_session_transcript(started.session_id).await?;

    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(transcript
        .items
        .iter()
        .any(|item| item.role == "assistant"
            && item.text == "stub-approval-denied: deploy prod"));
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_approval_records_assistant_visible_outcome -- --exact
```

Expected: FAIL because the denied branch currently cancels the task without appending an assistant-visible runtime event.

**Step 3: Write failing test for policy-gated tool denial**

Add:

```rust
#[tokio::test]
async fn denied_policy_tool_approval_does_not_execute_tool_and_records_outcome() -> Result<()> {
    let workspace = unique_workspace("deny-fs-write")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace.clone()).await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"blocked\"}".to_owned(),
        )
        .await?;

    let denied = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
    let transcript = service.get_session_transcript(started.session_id).await?;

    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(!workspace.join("note.txt").exists());
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text.contains("stub-approval-denied:")));
    Ok(())
}
```

**Step 4: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_policy_tool_approval_does_not_execute_tool_and_records_outcome -- --exact
```

Expected: FAIL because no assistant-visible denial event is written.

**Step 5: Implement minimal denied assistant event**

In `SessionRuntimeAppService::respond_approval`, update the `ApprovalRequestState::Denied` branch from direct cancellation to:

```rust
ApprovalRequestState::Denied => {
    self.runtime_event_store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: prior_events.len() as i64 + 2,
            event_kind: RuntimeEventKind::AssistantTurnCompleted,
            payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                assistant_text: format!(
                    "stub-approval-denied: {}",
                    approval.requested_action
                ),
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    self.transition_task(
        task,
        TaskLifecycleState::Canceled,
        "approval denied",
        &mut task_events,
    )
    .await?
}
```

Keep approval resolution event ordering unchanged: `ApprovalResolved` remains `prior_events.len() + 1`; denied assistant outcome becomes `prior_events.len() + 2`.

**Step 6: Run focused tests**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_approval_records_assistant_visible_outcome -- --exact
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_policy_tool_approval_does_not_execute_tool_and_records_outcome -- --exact
```

Expected: PASS.

**Step 7: Run approval smoke**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "feat: record assistant-visible approval denial"
```

## Task 2: Harden Approval State Diagnostics Across App, CLI, And TUI

**Files:**

- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: listed test files

**Step 1: Write failing app diagnostics test**

Add to `diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_surfaces_denied_approval_resolution_note() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(started.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;

    let snapshot = service.inspect_session(started.session_id, 0, 12).await?;

    let approval = snapshot.latest_approval.expect("latest approval");
    assert_eq!(approval.approval_state, "DENIED");
    assert_eq!(approval.resolution_note.as_deref(), Some("not safe"));
    assert_eq!(
        snapshot.latest_task.expect("latest task").lifecycle_state,
        "CANCELED"
    );
    Ok(())
}
```

**Step 2: Run app diagnostics test**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_denied_approval_resolution_note -- --exact
```

Expected: This may PASS on the current app snapshot. If it passes, keep it as regression coverage and continue; if it fails, map the missing fields in `build_approval_request_snapshot` / diagnostics assembly.

**Step 3: Write failing CLI inspection test**

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add:

```rust
#[tokio::test]
async fn inspect_session_command_prints_approval_id_state_and_note() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "approval:deploy prod".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");
    zen_agent_cli::run_deny_command(endpoint.clone(), approval_id.clone(), "not safe".to_owned())
        .await?;

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 12).await?;

    assert!(output.contains(&format!("latest_approval_id: {approval_id}")));
    assert!(output.contains("latest_approval_state: DENIED"));
    assert!(output.contains("latest_approval_note: not safe"));
    assert!(output.contains("latest_task_state: CANCELED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 4: Run CLI test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke inspect_session_command_prints_approval_id_state_and_note -- --exact
```

Expected: FAIL because `run_inspect_session_command` currently prints only approval state, not id/note/task state.

**Step 5: Update CLI formatting**

In `bins/zen-agent-cli/src/lib.rs`, update `run_inspect_session_command` to compute and print:

```rust
let latest_task_state = snapshot
    .latest_task
    .as_ref()
    .map(|task| task.lifecycle_state.as_str())
    .unwrap_or("");
let latest_approval_id = snapshot
    .latest_approval
    .as_ref()
    .map(|approval| approval.approval_request_id.as_str())
    .unwrap_or("");
let latest_approval_note = snapshot
    .latest_approval
    .as_ref()
    .map(|approval| approval.resolution_note.as_str())
    .unwrap_or("");
```

Add these lines to the formatted output:

```text
latest_task_state: {latest_task_state}
latest_approval_id: {latest_approval_id}
latest_approval_note: {latest_approval_note}
```

Keep existing fields for compatibility.

**Step 6: Write TUI renderer test**

In `bins/zen-agent-tui/tests/tui_smoke.rs`, extend `chat_screen_renders_transcript_task_and_approval_state` or add a new test that uses `approval_snapshot("approval-1", "DENIED")` with `resolution_note: "not safe"` and asserts rendered output contains:

```rust
assert!(rendered.contains("approval-1"));
assert!(rendered.contains("DENIED"));
assert!(rendered.contains("not safe"));
assert!(rendered.contains("CANCELED"));
```

If the helper does not allow resolution note yet, add a `denied_approval_snapshot(...)` helper.

**Step 7: Run TUI test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke chat_screen_renders_denied_approval_note -- --exact
```

Expected: FAIL because chat renderer does not show approval resolution note.

**Step 8: Update TUI chat renderer**

In `bins/zen-agent-tui/src/ui.rs`, add approval note to the chat header:

```rust
approval_note: {}
```

using:

```rust
approval
    .map(|approval| approval.resolution_note.as_str())
    .unwrap_or("")
```

Ensure the header area is tall enough; if needed change the first layout constraint from `Length(6)` to `Length(7)`.

**Step 9: Run focused tests**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_denied_approval_resolution_note -- --exact
cargo test -p zen-agent-cli --test cli_smoke inspect_session_command_prints_approval_id_state_and_note -- --exact
cargo test -p zen-agent-tui --test tui_smoke chat_screen_renders_denied_approval_note -- --exact
```

Expected: PASS.

**Step 10: Commit**

```bash
git add crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: surface approval resolution diagnostics"
```

## Task 3: Add Configurable Background Scheduler Interval

**Files:**

- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: listed test files

**Step 1: Write failing profile config test**

In `crates/zen-agent-core/tests/local_profile_smoke.rs`, add an assertion to the profile initialization test or a new test:

```rust
let raw = std::fs::read_to_string(&layout.service_config_path)?;
assert!(raw.contains("\"background_scheduler\""));
assert!(raw.contains("\"tick_interval_ms\""));
```

Expected profile JSON shape:

```json
"background_scheduler": {
  "enabled": true,
  "tick_interval_ms": 100
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke local_profile_initializes_service_and_client_config -- --exact
```

Expected: FAIL because profile config has no `background_scheduler`.

**Step 3: Extend profile schema**

In `crates/zen-agent-core/src/local_profile.rs`, add:

```rust
const DEFAULT_BACKGROUND_SCHEDULER_ENABLED: bool = true;
const DEFAULT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS: u64 = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundSchedulerProfileConfig {
    pub enabled: Option<bool>,
    pub tick_interval_ms: Option<u64>,
}
```

Add to `ServiceProfileConfig`:

```rust
pub background_scheduler: Option<BackgroundSchedulerProfileConfig>,
```

When writing the default profile, set:

```rust
background_scheduler: Some(BackgroundSchedulerProfileConfig {
    enabled: Some(DEFAULT_BACKGROUND_SCHEDULER_ENABLED),
    tick_interval_ms: Some(DEFAULT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS),
}),
```

Use `Option<...>` for backward-compatible loading of existing profile files.

**Step 4: Write failing service config tests**

In `bins/zen-agent-service/tests/service_config_smoke.rs`, extend env cleanup with:

```rust
"ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED",
"ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS",
```

Add assertions to `resolved_service_config_prefers_explicit_then_env_then_profile_then_default()`:

Profile JSON includes:

```json
"background_scheduler": {
  "enabled": true,
  "tick_interval_ms": 250
}
```

Assert:

```rust
assert!(profile_only.background_scheduler_enabled);
assert_eq!(profile_only.background_scheduler_tick_interval_ms, 250);
```

Env override:

```rust
std::env::set_var("ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED", "false");
std::env::set_var("ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS", "75");
assert!(!env_override.background_scheduler_enabled);
assert_eq!(env_override.background_scheduler_tick_interval_ms, 75);
```

**Step 5: Run service config test to verify failure**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke resolved_service_config_prefers_explicit_then_env_then_profile_then_default -- --exact
```

Expected: FAIL because resolved config has no scheduler fields.

**Step 6: Extend resolved service config**

In `bins/zen-agent-service/src/config.rs`, add fields to `ResolvedServiceConfig`:

```rust
pub background_scheduler_enabled: bool,
pub background_scheduler_tick_interval_ms: u64,
```

Add defaults:

```rust
pub fn default_background_scheduler_enabled() -> bool { true }
pub fn default_background_scheduler_tick_interval_ms() -> u64 { 100 }
```

Resolve precedence:

1. `ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED`
2. `ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS`
3. profile `background_scheduler`
4. defaults

Reject invalid `tick_interval_ms == 0` with:

```rust
anyhow!("background scheduler tick_interval_ms must be greater than 0")
```

**Step 7: Use config in service scheduler loop**

In `bins/zen-agent-service/src/grpc.rs`, change scheduler spawning:

```rust
let scheduler_enabled = config.background_scheduler_enabled;
let scheduler_interval =
    Duration::from_millis(config.background_scheduler_tick_interval_ms);
```

If disabled, do not spawn the scheduler task. If enabled, use `scheduler_interval` instead of `Duration::from_millis(100)`.

Keep shutdown behavior clean for both enabled and disabled cases.

Update constructors in `bins/zen-agent-service/src/lib.rs` to populate defaults where `ResolvedServiceConfig` literals are built.

**Step 8: Run focused tests**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_background_prompt_completes_after_scheduler_tick_without_client_connection -- --exact
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/tests/local_profile_smoke.rs bins/zen-agent-service/src/config.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/src/lib.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: configure background scheduler loop"
```

## Task 4: Isolate Background Scheduler Job Failures

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`

**Step 1: Write failing test for failure isolation**

Add a test that schedules two due jobs, one unsupported and one valid. Use existing stores through app service helpers if available. If no helper exists, add a narrow test-only fixture in the test module by using existing public background job store APIs from the service builder only if already exposed. Do not add test-only production methods.

Preferred test shape:

```rust
#[tokio::test]
async fn scheduler_tick_continues_after_failed_background_job() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let first = service
        .submit_prompt(started.session_id.clone(), "background:unsupported fail".to_owned())
        .await?;
    let second = service
        .submit_prompt(started.session_id.clone(), "background:echo still runs".to_owned())
        .await?;

    let result = service
        .run_due_background_jobs_once(OffsetDateTime::now_utc())
        .await?;

    assert_eq!(result.executed_job_count, 2);
    assert_eq!(result.failed_job_count, 1);
    assert_eq!(service.get_task(first.task_id).await?.unwrap().lifecycle_state, "FAILED");
    assert_eq!(service.get_task(second.task_id).await?.unwrap().lifecycle_state, "COMPLETED");
    Ok(())
}
```

If `background:unsupported` is not parsed today, first add parser support in Step 3 below.

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test background_job_runtime_smoke scheduler_tick_continues_after_failed_background_job -- --exact
```

Expected: FAIL because unsupported background prompts are not registered or `SchedulerTickResult` has no `failed_job_count`.

**Step 3: Add unsupported background prompt registration for deterministic failure tests**

In `parse_background_echo_prompt`, keep existing behavior. Add a separate parser:

```rust
fn parse_background_unsupported_prompt(prompt_text: &str) -> Option<String> {
    prompt_text
        .strip_prefix("background:unsupported ")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}
```

In `submit_prompt_for_session`, before normal model/tool handling, route this prompt to a generalized background registration helper that writes `job_type: "background:unsupported"` and payload `{"text": "..."};`.

Refactor `register_background_prompt(...)` only as much as needed to accept `job_type` and payload JSON; preserve existing `background:echo` behavior.

**Step 4: Extend scheduler result**

Update `SchedulerTickResult`:

```rust
pub struct SchedulerTickResult {
    pub executed_job_count: usize,
    pub failed_job_count: usize,
}
```

Update existing tests to assert `failed_job_count == 0` where useful.

**Step 5: Isolate per-job errors**

In `run_due_background_jobs_once(...)`, change loop to continue after each job:

```rust
let mut executed_job_count = 0;
let mut failed_job_count = 0;

for job in runnable_jobs {
    executed_job_count += 1;
    if self.execute_background_job(job).await.is_err() {
        failed_job_count += 1;
    }
}
```

Do not swallow state transitions inside `execute_background_job`; that function already marks unsupported jobs failed. Only prevent one failed job from aborting the tick.

**Step 6: Run focused scheduler tests**

Run:

```bash
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_background_prompt_completes_after_scheduler_tick_without_client_connection -- --exact
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/background_job_runtime_smoke.rs
git commit -m "feat: isolate background scheduler job failures"
```

## Task 5: Improve CLI Operational Workflow Output

**Files:**

- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI workflow test**

Add:

```rust
#[tokio::test]
async fn cli_operational_workflow_surfaces_resume_and_background_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let background = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "background:echo cli operational".to_owned(),
    )
    .await?;
    let task_id = extract_field(&background, "task_id");

    let interrupted =
        zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    let resumed =
        zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let task = zen_agent_cli::run_task_command(endpoint.clone(), task_id).await?;
    let session = zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 12).await?;

    assert!(interrupted.contains("state: INTERRUPTED"));
    assert!(resumed.contains("state: IDLE"));
    assert!(task.contains("background_job_id:"));
    assert!(task.contains("latest_background_job_state: SUCCEEDED"));
    assert!(session.contains("latest_background_job_id:"));
    assert!(session.contains("latest_background_job_state: SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_operational_workflow_surfaces_resume_and_background_state -- --exact
```

Expected: FAIL because interrupt/resume output currently uses `lifecycle_state:` not `state:`, and task/session output omits background job id in some paths.

**Step 3: Update CLI output**

In `run_interrupt_session_command` and `run_resume_session_command`, add `state: ...` while keeping `lifecycle_state: ...` for compatibility.

In `run_task_command`, add:

```text
latest_approval_request_id: {approval_id}
latest_background_job_id: {background_id}
```

In `run_inspect_session_command`, add:

```text
latest_background_job_id: {latest_background_id}
```

**Step 4: Run CLI smoke**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 5: Remove test artifacts**

If `bins/zen-agent-cli/note.txt` or workflow output files appear from existing CLI tests, remove only those test-generated untracked files:

```powershell
Remove-Item -LiteralPath bins\zen-agent-cli\note.txt, bins\zen-agent-cli\workflow.txt -Force
```

**Step 6: Commit**

```bash
git add bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: improve cli operational diagnostics"
```

## Task 6: Improve TUI Chat Operational Diagnostics

**Files:**

- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing renderer test**

Add:

```rust
#[test]
fn chat_screen_renders_background_job_identity_and_state() {
    let mut task = task_snapshot("task-1", "PLANNED");
    task.latest_background_job_state = "SUCCEEDED".to_owned();
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "BackgroundJobCompleted"),
        transcript: transcript_snapshot(
            "session-1",
            vec![("user", "background:echo hello"), ("assistant", "stub-background: echoed hello")],
        ),
        latest_task: Some(task),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
    };

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 120, 30);

    assert!(rendered.contains("background"));
    assert!(rendered.contains("SUCCEEDED"));
    assert!(rendered.contains("BackgroundJobCompleted"));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke chat_screen_renders_background_job_identity_and_state -- --exact
```

Expected: FAIL if current chat renderer does not show background state or last event clearly enough.

**Step 3: Update chat renderer**

In `draw_chat_workflow`, include:

```text
background: {latest_background_job_state}
last_event: {snapshot.session.last_event_type}
```

Keep the screen deterministic for `TestBackend`. Increase header height if needed.

**Step 4: Run TUI smoke**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: improve tui operational diagnostics"
```

## Task 7: Update M5 Operations Docs And Plan Links

**Files:**

- Modify: `docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`
- Modify: `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- Modify: `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`
- Test: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

**Step 1: Update runbook**

Add a v0.2 operational section covering:

```bash
zen-agent-cli inspect-session <session-id>
zen-agent-cli inspect-task <task-id>
zen-agent-cli approve <approval-request-id> --note "..."
zen-agent-cli deny <approval-request-id> --note "..."
zen-agent-cli interrupt-session <session-id>
zen-agent-cli resume-session <session-id>
zen-agent-tui --view chat --session-id <session-id>
zen-agent-tui --view task --task-id <task-id>
```

Include scheduler config:

```json
"background_scheduler": {
  "enabled": true,
  "tick_interval_ms": 100
}
```

**Step 2: Update install/config guide**

Document:

- `background_scheduler.enabled`
- `background_scheduler.tick_interval_ms`
- `ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED`
- `ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS`

Keep M4 CLI/TUI chat path as the main user entry.

**Step 3: Update milestone statuses**

In milestones:

- Set `V0.2-M4` to `DONE`.
- Add this M5 plan link in `V0.2-M5`.
- Clarify M5 scope as operational hardening, not new tool capability.

In master plan:

- Set `V0.2-M4` to `DONE`.
- Set `V0.2-M5` to `ACTIVE`.
- Link this plan.
- Set current execution entry to this M5 plan.

**Step 4: Run doc guard**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md
git commit -m "docs: document v0.2 m5 operational workflows"
```

## Task 8: Final M5 Verification

**Files:**

- No production edits unless verification exposes regressions.

**Step 1: Run focused M5 tests**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 2: Run config and release guard tests**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
```

Expected: PASS.

**Step 3: Run full workspace check**

Run:

```bash
cargo test -q
```

Expected: PASS.

**Step 4: Commit only if fixes were required**

```bash
git add <fixed-files>
git commit -m "fix: stabilize v0.2 m5 operational regressions"
```

## M5 Completion Criteria

`V0.2-M5` is complete when all of the following are true:

- Approval deny produces assistant-visible transcript output.
- Approval approve/deny/cancel/already-resolved states are tested and diagnosable.
- CLI inspection surfaces approval id/state/note, task state, and background job id/state.
- TUI chat/task views surface approval and background operational state.
- Background scheduler interval can be configured from profile/env.
- Background scheduler can be disabled for deterministic operator scenarios.
- One failed background job does not prevent other due jobs from running in the same tick.
- Interrupt/resume still blocks/resumes prompt submission and preserves pending approval/background state.
- M4 CLI/TUI chat workflow remains green.
- No client reads SQLite directly.

## Explicit Non-Goals For M5

- No new native tool capability.
- No filesystem-backed skills.
- No gateway expansion.
- No distributed scheduler, leases, or multi-worker job claiming.
- No web dashboard.
- No service manager packaging.
