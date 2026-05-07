# V0.3.1-M4 High Risk Tool Failure State Consistency Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make high-risk tool failure states consistently observable across task state, approval state, tool result, diagnostics, transcript, CLI, and TUI surfaces.

**Architecture:** Build on the M3 `ToolRuntimeOutcome` and `ToolRuntimeContractKind` vocabulary without adding new tool families or client-owned runtime truth. `zen-agent-app` remains the owner of the failure matrix and diagnostics projection; gRPC, CLI, and TUI only carry and render service-owned fields. Timeout, partial output, executor failure, approval denial, policy rejection, and post-approval failure should all resolve to explicit outcome rows that future tool expansion can reuse.

**Tech Stack:** Rust workspace, `tokio`, `serde_json`, existing `SessionRuntimeAppService`, `RuntimeEventKind::ToolCallCompleted`, `ToolRuntimeOutcome`, `ToolRuntimeContractKind`, tonic/prost control-plane protobufs, CLI/TUI thin clients, and smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m3-approval-tool-assistant-outcome-contract-implementation-plan.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

## M3 Baseline To Preserve

M3 landed in commit `55a2253` and establishes:

- Domain vocabulary:
  - `ToolRuntimeOutcome::{Succeeded, Denied, Rejected, Failed}`
  - `ToolRuntimeContractKind::{ApprovalDenied, PolicyRejected, SandboxRejected, ToolFailed, ToolSucceeded}`
- Approval denial emits `ToolCallCompleted.outcome=DENIED` with `contract_kind=approval_denied` and `not_executed=true`.
- Policy rejection emits `ToolCallCompleted.outcome=REJECTED` with `contract_kind=policy_rejected` and `not_executed=true`.
- Executor failure emits `ToolCallCompleted.outcome=FAILED` with `contract_kind=tool_failed` and `not_executed=false`.
- Transcript projection includes non-success tool outcomes as `tool` transcript items.
- CLI/TUI remain thin clients.

Required M3 evidence currently passes:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -q
```

## Current Code Baseline

- `crates/zen-agent-app/src/session_runtime.rs` has helper functions:
  - `append_non_executed_tool_outcome(...)`
  - `tool_runtime_contract_output_json(...)`
  - `tool_failed_output_json(...)`
- `SessionDiagnosticsSnapshot` currently exposes runtime events, context/memory/recovery/provider fields, latest task, latest approval, latest background job, and budget, but not a normalized latest tool outcome projection.
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` has `GetSessionDiagnosticsReply` fields through `active_model = 20`; M4 can add fields `21-25` for latest tool outcome diagnostics.
- CLI `run_inspect_session_command` prints only event sequence/type for recent runtime events, so it does not highlight `contract_kind` or `not_executed`.
- CLI `run_inspect_task_command` prints only `tool_name lifecycle_state`, so it does not show failed outcome details.
- TUI interactive event reduction stores latest tool activity as `"ToolCallCompleted <tool_name>"`; it does not show outcome contract.
- TUI diagnostics screen prints recent runtime events as sequence/type only.
- Native shell timeout currently surfaces through executor error text `native.shell.run timed out`, and M3 classifies it as `tool_failed`.
- Partial output is represented by successful native tool outputs with `truncated: true`, `stdout_truncated: true`, or `stderr_truncated: true`; M4 should define this as a successful-but-partial row rather than a failure.

## M4 Scope

In scope:

- A small domain-owned matrix row type for operator-facing failure semantics.
- App-owned latest tool outcome diagnostics projection derived from persisted `ToolCallCompleted` events.
- Tests for approval denial, policy rejection, executor failure, shell timeout, partial output, and post-approval failure.
- CLI/TUI rendering of service-owned `latest_tool_*` diagnostics.
- Documentation that freezes the M4 matrix and explicitly hands deeper tool expansion to later versions.

Out of scope:

- No new tool family.
- No new runtime event stream.
- No persistent shell, SSH, Docker, Modal, Daytona, Singularity, browser, MCP, plugin runtime, or provider router.
- No client-side SQLite reads.
- No CLI/TUI parsing of SQLite or owning task/tool truth.
- No attempt to make every executor-discovered sandbox failure a pre-execution `sandbox_rejected` until a real pre-execution sandbox gate exists.

## M4 Outcome Matrix

Use this matrix as the implementation target:

| Row | Trigger | Tool executed? | Tool outcome | Contract kind | `not_executed` | Task state | Assistant continuation |
|------|------|------|------|------|------|------|------|
| approval denied | operator denies pending approval | No | `DENIED` | `approval_denied` | `true` | `CANCELED` | assistant denial only |
| policy rejected | policy rejects before approval/execution | No | `REJECTED` | `policy_rejected` | `true` | `FAILED` | terminal error, no success result |
| sandbox rejected | pre-execution sandbox gate rejects | No | `REJECTED` | `sandbox_rejected` | `true` | `FAILED` | terminal error, no success result |
| executor failed | executor starts and returns error | Attempted | `FAILED` | `tool_failed` | `false` | `FAILED` | terminal error, no success result |
| tool timeout | executor starts and times out | Attempted | `FAILED` | `tool_failed` | `false` | `FAILED` | terminal error, no success result |
| partial output | executor succeeds but truncates output | Yes | `SUCCEEDED` | `tool_succeeded` | `false` | `COMPLETED` or continuation | normal continuation with partial flag visible |
| post-approval failure | approval is approved, then execution fails | Attempted | `FAILED` | `tool_failed` | `false` | `FAILED` | terminal error, no success result |

## Task 1: Freeze Domain Matrix Vocabulary

**Files:**

- Modify: `crates/zen-agent-domain/src/tool_call.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`

**Step 1: Write the failing matrix test**

Add to `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`:

```rust
#[test]
fn tool_runtime_matrix_rows_expose_operator_contract() {
    let denied = ToolRuntimeMatrixRow::approval_denied();
    assert_eq!(denied.outcome, ToolRuntimeOutcome::Denied);
    assert_eq!(denied.contract_kind, ToolRuntimeContractKind::ApprovalDenied);
    assert!(denied.not_executed);
    assert_eq!(denied.task_terminal_state, "CANCELED");
    assert_eq!(denied.assistant_continuation, "denial_only");

    let timeout = ToolRuntimeMatrixRow::tool_timeout();
    assert_eq!(timeout.outcome, ToolRuntimeOutcome::Failed);
    assert_eq!(timeout.contract_kind, ToolRuntimeContractKind::ToolFailed);
    assert!(!timeout.not_executed);
    assert_eq!(timeout.task_terminal_state, "FAILED");
    assert_eq!(timeout.assistant_continuation, "terminal_error");

    let partial = ToolRuntimeMatrixRow::partial_output();
    assert_eq!(partial.outcome, ToolRuntimeOutcome::Succeeded);
    assert_eq!(partial.contract_kind, ToolRuntimeContractKind::ToolSucceeded);
    assert!(!partial.not_executed);
    assert_eq!(partial.assistant_continuation, "normal_with_partial_flag");
}
```

Update the import at the top:

```rust
use zen_agent_domain::{
    ApprovalRequestState, ToolCallLifecycleState, ToolRuntimeContractKind, ToolRuntimeMatrixRow,
    ToolRuntimeOutcome,
};
```

**Step 2: Run the test to verify it fails**

Run:

```bash
cargo test -p zen-agent-domain tool_runtime_matrix_rows_expose_operator_contract -q
```

Expected: FAIL because `ToolRuntimeMatrixRow` does not exist.

**Step 3: Add the minimal domain matrix row**

In `crates/zen-agent-domain/src/tool_call.rs`, add after `ToolRuntimeContractKind`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolRuntimeMatrixRow {
    pub outcome: ToolRuntimeOutcome,
    pub contract_kind: ToolRuntimeContractKind,
    pub not_executed: bool,
    pub task_terminal_state: &'static str,
    pub assistant_continuation: &'static str,
}

impl ToolRuntimeMatrixRow {
    pub fn approval_denied() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Denied,
            contract_kind: ToolRuntimeContractKind::ApprovalDenied,
            not_executed: true,
            task_terminal_state: "CANCELED",
            assistant_continuation: "denial_only",
        }
    }

    pub fn policy_rejected() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Rejected,
            contract_kind: ToolRuntimeContractKind::PolicyRejected,
            not_executed: true,
            task_terminal_state: "FAILED",
            assistant_continuation: "terminal_error",
        }
    }

    pub fn sandbox_rejected() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Rejected,
            contract_kind: ToolRuntimeContractKind::SandboxRejected,
            not_executed: true,
            task_terminal_state: "FAILED",
            assistant_continuation: "terminal_error",
        }
    }

    pub fn tool_failed() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Failed,
            contract_kind: ToolRuntimeContractKind::ToolFailed,
            not_executed: false,
            task_terminal_state: "FAILED",
            assistant_continuation: "terminal_error",
        }
    }

    pub fn tool_timeout() -> Self {
        Self::tool_failed()
    }

    pub fn partial_output() -> Self {
        Self {
            outcome: ToolRuntimeOutcome::Succeeded,
            contract_kind: ToolRuntimeContractKind::ToolSucceeded,
            not_executed: false,
            task_terminal_state: "COMPLETED",
            assistant_continuation: "normal_with_partial_flag",
        }
    }
}
```

Export it from `crates/zen-agent-domain/src/lib.rs`:

```rust
pub use tool_call::{
    ToolCallId, ToolCallLifecycleState, ToolCallRecord, ToolRuntimeContractKind,
    ToolRuntimeMatrixRow, ToolRuntimeOutcome,
};
```

**Step 4: Run the test to verify it passes**

Run:

```bash
cargo test -p zen-agent-domain tool_runtime_matrix_rows_expose_operator_contract -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/tool_call.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs
git commit -m "feat: define tool failure outcome matrix rows"
```

## Task 2: Add Service-Owned Latest Tool Outcome Diagnostics

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write the failing app diagnostics test**

Add to `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn session_diagnostics_projects_latest_tool_outcome_contract() -> Result<()> {
    let workspace = unique_workspace("diagnostics-tool-outcome")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.write {\"path\":\"missing/note.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    let _ = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("post-approval execution should fail");

    let diagnostics = service
        .inspect_session(started.session_id, 0, 64)
        .await?;

    assert_eq!(diagnostics.latest_tool_name.as_deref(), Some("native.fs.write"));
    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    assert_eq!(
        diagnostics.latest_tool_contract_kind.as_deref(),
        Some("tool_failed")
    );
    assert_eq!(diagnostics.latest_tool_not_executed, Some(false));
    assert!(diagnostics
        .latest_tool_message
        .as_deref()
        .unwrap_or_default()
        .contains("tool execution failed"));

    Ok(())
}
```

If `unique_workspace` is not available in this test file, add the same helper shape used in `tool_approval_runtime_smoke.rs`:

```rust
fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
```

**Step 2: Run the test to verify it fails**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke session_diagnostics_projects_latest_tool_outcome_contract -- --exact
```

Expected: FAIL because `SessionDiagnosticsSnapshot` has no latest tool outcome fields.

**Step 3: Add app snapshot fields**

In `crates/zen-agent-app/src/session_runtime.rs`, extend `SessionDiagnosticsSnapshot`:

```rust
pub latest_tool_name: Option<String>,
pub latest_tool_outcome: Option<String>,
pub latest_tool_contract_kind: Option<String>,
pub latest_tool_not_executed: Option<bool>,
pub latest_tool_message: Option<String>,
```

Add helper structs and functions near existing payload helper functions:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
struct LatestToolOutcomeProjection {
    tool_name: String,
    outcome: String,
    contract_kind: Option<String>,
    not_executed: Option<bool>,
    message: Option<String>,
}

fn latest_tool_outcome_projection(
    events: &[RuntimeEventRecord],
) -> Option<LatestToolOutcomeProjection> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ToolCallCompleted)
        .and_then(|event| serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).ok())
        .map(|payload| {
            let output = serde_json::from_str::<serde_json::Value>(&payload.output_json).ok();
            LatestToolOutcomeProjection {
                tool_name: payload.tool_name,
                outcome: payload.outcome,
                contract_kind: output
                    .as_ref()
                    .and_then(|value| value.get("contract_kind"))
                    .and_then(|value| value.as_str())
                    .map(ToOwned::to_owned),
                not_executed: output
                    .as_ref()
                    .and_then(|value| value.get("not_executed"))
                    .and_then(|value| value.as_bool()),
                message: output
                    .as_ref()
                    .and_then(|value| value.get("message").or_else(|| value.get("error")))
                    .and_then(|value| value.as_str())
                    .map(ToOwned::to_owned),
            }
        })
}
```

In `inspect_session`, compute once:

```rust
let latest_tool_outcome = latest_tool_outcome_projection(&all_runtime_events);
```

Then populate the new fields:

```rust
latest_tool_name: latest_tool_outcome.as_ref().map(|item| item.tool_name.clone()),
latest_tool_outcome: latest_tool_outcome.as_ref().map(|item| item.outcome.clone()),
latest_tool_contract_kind: latest_tool_outcome
    .as_ref()
    .and_then(|item| item.contract_kind.clone()),
latest_tool_not_executed: latest_tool_outcome.as_ref().and_then(|item| item.not_executed),
latest_tool_message: latest_tool_outcome
    .as_ref()
    .and_then(|item| item.message.clone()),
```

**Step 4: Run app diagnostics test**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke session_diagnostics_projects_latest_tool_outcome_contract -- --exact
```

Expected: PASS.

**Step 5: Extend proto diagnostics fields**

In `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`, add fields to `GetSessionDiagnosticsReply`:

```proto
  string latest_tool_name = 21;
  string latest_tool_outcome = 22;
  string latest_tool_contract_kind = 23;
  bool latest_tool_not_executed = 24;
  string latest_tool_message = 25;
```

Update `crates/zen-agent-proto/tests/proto_smoke.rs` wherever `GetSessionDiagnosticsReply` literals are constructed. Use defaults or explicit values:

```rust
latest_tool_name: String::new(),
latest_tool_outcome: String::new(),
latest_tool_contract_kind: String::new(),
latest_tool_not_executed: false,
latest_tool_message: String::new(),
```

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: PASS.

**Step 6: Map gRPC diagnostics fields**

In `bins/zen-agent-service/src/grpc.rs`, add to `GetSessionDiagnosticsReply`:

```rust
latest_tool_name: snapshot.latest_tool_name.unwrap_or_default(),
latest_tool_outcome: snapshot.latest_tool_outcome.unwrap_or_default(),
latest_tool_contract_kind: snapshot.latest_tool_contract_kind.unwrap_or_default(),
latest_tool_not_executed: snapshot.latest_tool_not_executed.unwrap_or_default(),
latest_tool_message: snapshot.latest_tool_message.unwrap_or_default(),
```

Add a gRPC smoke test in `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_session_diagnostics_returns_latest_tool_outcome_contract() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let err = session_client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "tool:unknown.tool {\"value\":\"hello\"}".to_owned(),
            skill_names: vec![],
        })
        .await
        .expect_err("unknown tool should be rejected");
    assert!(err.message().contains("policy rejected tool"));

    let inspected = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 64,
        })
        .await?
        .into_inner();

    assert_eq!(inspected.latest_tool_name, "unknown.tool");
    assert_eq!(inspected.latest_tool_outcome, "REJECTED");
    assert_eq!(inspected.latest_tool_contract_kind, "policy_rejected");
    assert!(inspected.latest_tool_not_executed);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_returns_latest_tool_outcome_contract -- --exact
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: project latest tool outcome diagnostics"
```

## Task 3: Cover Timeout And Post-Approval Failure Matrix Rows

**Files:**

- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs` only if tests expose missing contract fields
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`

**Step 1: Add post-approval failure assertions**

In the existing `executor_failed_tool_records_failed_outcome_contract` test from `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`, add:

```rust
let session = service
    .get_session(started.session_id.clone())
    .await?
    .expect("session should exist");
let task = service
    .get_task(waiting.task_id.clone())
    .await?
    .expect("task should exist");

assert_eq!(session.latest_task_lifecycle_state.as_deref(), Some("FAILED"));
assert_eq!(task.lifecycle_state, "FAILED");
assert_eq!(task.latest_approval_request_state.as_deref(), Some("APPROVED"));
assert_eq!(output["assistant_visible"], true);
assert_eq!(output["tool_visible"], true);
assert_eq!(output["transcript_visible"], true);
```

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke executor_failed_tool_records_failed_outcome_contract -- --exact
```

Expected: PASS. If it fails, fix only the post-approval failure branch in `respond_approval_with_options` / `execute_allowed_tool_request` so the approved approval remains visible and the task fails terminally.

**Step 2: Add shell timeout failure test**

Add to `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn approved_shell_timeout_records_tool_failed_contract() -> Result<()> {
    let workspace = unique_workspace("shell-timeout-contract")?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;
    let command = if cfg!(windows) {
        "Start-Sleep -Seconds 10"
    } else {
        "sleep 10"
    };

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            format!("tool:native.shell.run {{\"command\":\"{command}\"}}"),
        )
        .await?;
    let err = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("shell timeout should fail");
    assert!(err.to_string().contains("timed out"));

    let events = service.list_runtime_events_after(started.session_id, 0).await?;
    let completed = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"FAILED\"")
                && event.payload_json.contains("tool_failed")
                && event.payload_json.contains("timed out")
        })
        .expect("timeout completion");
    let payload: serde_json::Value = serde_json::from_str(&completed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["outcome"], "FAILED");
    assert_eq!(output["contract_kind"], "tool_failed");
    assert_eq!(output["not_executed"], false);

    Ok(())
}
```

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke approved_shell_timeout_records_tool_failed_contract -- --exact
```

Expected: PASS with current M3 behavior. If it fails because timeout error text differs by platform, make the assertion accept `timed out` or `elapsed`.

**Step 3: Add model-requested failing tool matrix assertions**

In `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`, update `failing_model_requested_tool_records_failed_completion`:

```rust
let events = service.list_runtime_events_after(started.session_id, 0).await?;
let failed = events
    .iter()
    .find(|event| {
        event.event_kind == "ToolCallCompleted"
            && event.payload_json.contains("\"FAILED\"")
            && event.payload_json.contains("tool_failed")
    })
    .expect("failed model tool completion");
let payload: serde_json::Value = serde_json::from_str(&failed.payload_json)?;
let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;
assert_eq!(output["contract_kind"], "tool_failed");
assert_eq!(output["not_executed"], false);
```

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke failing_model_requested_tool_records_failed_completion -- --exact
```

Expected: PASS after M3. If it fails, route model-requested tool executor failures through `tool_failed_output_json`.

**Step 4: Run focused tests**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: cover tool timeout and post approval failures"
```

## Task 4: Cover Partial Output As Successful Outcome With Visible Partial Flag

**Files:**

- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs` only if partial outputs are not visible enough
- Test: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`

**Step 1: Write the failing partial output test**

Add to `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`:

```rust
#[tokio::test]
async fn partial_file_read_output_remains_successful_but_visible() -> Result<()> {
    let workspace = unique_workspace("partial-file-read")?;
    let large = "x".repeat(70_000);
    std::fs::write(workspace.join("large.txt"), large)?;
    let service =
        zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.read {\"path\":\"large.txt\"}".to_owned(),
        )
        .await?;
    let events = service.list_runtime_events_after(started.session_id, 0).await?;
    let completed = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"SUCCEEDED\"")
                && event.payload_json.contains("\"truncated\":true")
        })
        .expect("partial successful completion");
    let payload: serde_json::Value = serde_json::from_str(&completed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(payload["outcome"], "SUCCEEDED");
    assert_eq!(output["truncated"], true);
    assert!(output["content"].as_str().unwrap().len() <= 65_536);

    Ok(())
}
```

**Step 2: Run it**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke partial_file_read_output_remains_successful_but_visible -- --exact
```

Expected: PASS if native fs read direct prompt is allowed and truncation is already surfaced. If it fails because `native.fs.read` direct prompt returns `stub-tool: ...` but still completes, assert on runtime event instead of assistant text.

**Step 3: Add optional contract kind only if needed**

If product review wants partial output to also carry `contract_kind=tool_succeeded`, do not mutate the executor output JSON directly. Instead, add a separate app-level note only in diagnostics projection:

```rust
latest_tool_contract_kind = Some("tool_succeeded")
```

for latest successful outputs that contain any of:

- `"truncated": true`
- `"stdout_truncated": true`
- `"stderr_truncated": true`

Keep the persisted executor output stable unless tests prove it already carries the field.

**Step 4: Run focused test**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke partial_file_read_output_remains_successful_but_visible -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/tool_turn_loop_smoke.rs crates/zen-agent-app/src/session_runtime.rs
git commit -m "test: cover partial tool output visibility"
```

## Task 5: Render Tool Outcome Diagnostics In CLI

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Add client fields**

In `bins/zen-agent-cli/src/client.rs`, extend `SessionDiagnosticsSnapshot`:

```rust
pub latest_tool_name: String,
pub latest_tool_outcome: String,
pub latest_tool_contract_kind: String,
pub latest_tool_not_executed: bool,
pub latest_tool_message: String,
```

Update `empty_for_test()` with empty/default values.

In the gRPC mapping for `get_session_diagnostics`, set:

```rust
latest_tool_name: reply.latest_tool_name,
latest_tool_outcome: reply.latest_tool_outcome,
latest_tool_contract_kind: reply.latest_tool_contract_kind,
latest_tool_not_executed: reply.latest_tool_not_executed,
latest_tool_message: reply.latest_tool_message,
```

**Step 2: Write failing formatter test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[test]
fn cli_diagnostics_formats_latest_tool_outcome_contract() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_tool_name: "native.fs.write".to_owned(),
        latest_tool_outcome: "FAILED".to_owned(),
        latest_tool_contract_kind: "tool_failed".to_owned(),
        latest_tool_not_executed: false,
        latest_tool_message: "tool execution failed".to_owned(),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("latest tool: native.fs.write FAILED"));
    assert!(rendered.contains("contract=tool_failed"));
    assert!(rendered.contains("not_executed=false"));
}
```

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_diagnostics_formats_latest_tool_outcome_contract -- --exact
```

Expected: FAIL until `format_diagnostics` renders the fields.

**Step 3: Render fields in `format_diagnostics`**

In `bins/zen-agent-cli/src/lib.rs`, update `format_diagnostics` to append:

```rust
if !snapshot.latest_tool_name.is_empty() || !snapshot.latest_tool_outcome.is_empty() {
    lines.push(format!(
        "latest tool: {} {} contract={} not_executed={} message={}",
        snapshot.latest_tool_name,
        snapshot.latest_tool_outcome,
        snapshot.latest_tool_contract_kind,
        snapshot.latest_tool_not_executed,
        snapshot.latest_tool_message
    ));
}
```

Use the existing `lines` vector or introduce it if `format_diagnostics` currently returns a formatted string directly. Keep output plain text.

**Step 4: Add integration smoke for inspect-session**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_command_renders_latest_tool_outcome_contract() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let _ = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:unknown.tool {\"value\":\"hello\"}".to_owned(),
    )
    .await
    .expect_err("unknown tool should fail");

    let output =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;

    assert!(output.contains("latest tool: unknown.tool REJECTED"));
    assert!(output.contains("contract=policy_rejected"));
    assert!(output.contains("not_executed=true"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke inspect_session_command_renders_latest_tool_outcome_contract -- --exact
```

Expected: PASS.

**Step 5: Run CLI smoke**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: render tool outcome diagnostics in cli"
```

## Task 6: Render Tool Outcome Diagnostics In TUI

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Add client fields**

In `bins/zen-agent-tui/src/client.rs`, extend `SessionDiagnosticsSnapshot` and `ChatWorkflowSnapshot` if the latter embeds session diagnostics fields directly:

```rust
pub latest_tool_name: String,
pub latest_tool_outcome: String,
pub latest_tool_contract_kind: String,
pub latest_tool_not_executed: bool,
pub latest_tool_message: String,
```

Map the new gRPC fields in `get_session_diagnostics` and any `fetch_session_snapshot` / workflow builder that copies diagnostics into chat snapshots.

**Step 2: Write failing session diagnostics render test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_session_diagnostics_renders_latest_tool_outcome_contract() {
    let snapshot = zen_agent_tui::client::SessionDiagnosticsSnapshot {
        latest_tool_name: "native.fs.write".to_owned(),
        latest_tool_outcome: "FAILED".to_owned(),
        latest_tool_contract_kind: "tool_failed".to_owned(),
        latest_tool_not_executed: false,
        latest_tool_message: "tool execution failed".to_owned(),
        ..zen_agent_tui::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_tui::ui::render_session_diagnostics_to_string(&snapshot, 160, 30);

    assert!(rendered.contains("native.fs.write"));
    assert!(rendered.contains("FAILED"));
    assert!(rendered.contains("tool_failed"));
}
```

If `empty_for_test()` does not exist in TUI client, add one mirroring CLI's test helper rather than manually constructing every field in every test.

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke tui_session_diagnostics_renders_latest_tool_outcome_contract -- --exact
```

Expected: FAIL until the TUI renders the fields.

**Step 3: Render fields in session diagnostics**

In `bins/zen-agent-tui/src/ui.rs`, update the diagnostics block in `draw_session_diagnostics_dashboard` to include:

```rust
latest_tool: {}
```

Use a helper:

```rust
fn format_latest_tool_outcome(snapshot: &SessionDiagnosticsSnapshot) -> String {
    if snapshot.latest_tool_name.is_empty() && snapshot.latest_tool_outcome.is_empty() {
        return String::new();
    }
    format!(
        "{} {} contract={} not_executed={} {}",
        snapshot.latest_tool_name,
        snapshot.latest_tool_outcome,
        snapshot.latest_tool_contract_kind,
        snapshot.latest_tool_not_executed,
        snapshot.latest_tool_message
    )
}
```

Keep the line short enough for current TUI snapshots; do not add scrolling behavior in M4.

**Step 4: Improve live event reduction for ToolCallCompleted**

In `InteractiveChatState::apply_runtime_event`, for `ToolCallCompleted`, parse:

```rust
let outcome = value.get("outcome").and_then(|text| text.as_str()).unwrap_or("");
let output = value
    .get("output_json")
    .and_then(|text| text.as_str())
    .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
let contract = output
    .as_ref()
    .and_then(|value| value.get("contract_kind"))
    .and_then(|text| text.as_str())
    .unwrap_or("");
```

Push activity:

```rust
self.latest_tool_activity
    .push(format!("ToolCallCompleted {tool_name} {outcome} {contract}"));
```

Leave `ToolCallRequested` and `ToolCallStarted` unchanged.

Add a unit test:

```rust
#[test]
fn tui_chat_state_reduces_tool_completed_contract() {
    let mut state = zen_agent_tui::ui::InteractiveChatState::for_session("session-1".to_owned());
    state.apply_runtime_event(&zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 3,
        event_type: "ToolCallCompleted".to_owned(),
        payload_json: r#"{"tool_call_id":"tool-1","task_id":"task-1","tool_name":"native.fs.write","outcome":"FAILED","output_json":"{\"contract_kind\":\"tool_failed\",\"not_executed\":false,\"message\":\"tool execution failed\"}"}"#.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 1,
        latest_sequence_no: 3,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    });

    assert!(state
        .latest_tool_activity
        .iter()
        .any(|line| line.contains("native.fs.write FAILED tool_failed")));
}
```

**Step 5: Run TUI smoke**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: render tool outcome diagnostics in tui"
```

## Task 7: Document M4 Matrix And Run Acceptance Evidence

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Test: no new test file

**Step 1: Add implementation-plan reference under M4**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`, under `V0.3.1-M4`, add:

```markdown
**实施计划：**

- [2026-05-07-v0-3-1-m4-high-risk-tool-failure-state-consistency-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-07-v0-3-1-m4-high-risk-tool-failure-state-consistency-implementation-plan.md)
```

Do not mark `V0.3.1-M5` complete.

**Step 2: Add operator guide matrix**

In `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, extend `Approval Safety` with:

```markdown
For `v0.3.1` failure-state inspection, prefer `inspect-session` first:

- `latest tool: <tool> DENIED contract=approval_denied not_executed=true`
- `latest tool: <tool> REJECTED contract=policy_rejected not_executed=true`
- `latest tool: <tool> FAILED contract=tool_failed not_executed=false`

Partial output is not a failed tool outcome. It remains `SUCCEEDED`, while native tool output exposes `truncated`, `stdout_truncated`, or `stderr_truncated`.
```

**Step 3: Update limitations**

Keep the existing sandbox limitation, but make it M4-specific:

```markdown
- `sandbox_rejected` is part of the `v0.3.1` outcome matrix for future pre-execution sandbox gates. Current executor-discovered sandbox/capability failures still surface as `tool_failed`; M4 only documents and tests this boundary, it does not add a new sandbox subsystem.
```

**Step 4: Run M4 acceptance evidence**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 5: Run M3 and diagnostics regression evidence**

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "docs: document v0.3.1 m4 failure matrix"
```

## Final M4 Verification

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: all PASS.

Run full workspace once before final completion:

```bash
cargo test -q
```

Expected: PASS.

## M4 Completion Criteria

`V0.3.1-M4` is complete when all of the following are true:

- Domain exposes a stable tool failure matrix row type.
- Session diagnostics project latest tool outcome, contract kind, not-executed flag, and message from persisted events.
- gRPC diagnostics carries latest tool outcome fields.
- Approval denial, policy rejection, timeout, executor failure, post-approval failure, and partial output all have focused tests.
- CLI `inspect-session` renders service-owned latest tool outcome fields.
- TUI diagnostics and live chat state render service-owned latest tool outcome fields.
- Existing M3 outcome tests still pass.
- `cargo test -q` passes.

## Handoff To V0.3.1-M5

Leave these items for release closure:

- Release notes and final operator evidence rollup.
- Final residual limitations review.
- Version-level docs consistency review across `v0.3` design, milestones, operator guide, and known limitations.
- Full `cargo test -q` release smoke after M1-M4 are frozen.
