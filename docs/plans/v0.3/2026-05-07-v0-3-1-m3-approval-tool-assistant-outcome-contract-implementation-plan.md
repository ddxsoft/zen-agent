# V0.3.1-M3 Approval Tool Assistant Outcome Contract Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Formalize approval, tool execution, and assistant continuation outcomes so denied, rejected, and failed high-risk tool paths are unambiguous across transcript-visible, tool-visible, and assistant-visible surfaces.

**Architecture:** Keep `zen-agent-service` and `SessionRuntimeAppService` as the only owners of approval/tool/task truth. Add stable domain vocabulary for tool runtime outcome contracts, then route existing approval denial, policy rejection, sandbox rejection, executor failure, and model continuation paths through that vocabulary without introducing new tools, providers, clients, or persistence tables.

**Tech Stack:** Rust workspace, `tokio`, `serde_json`, existing `RuntimeEventKind`, `ToolCallRecord`, `ApprovalRequestRecord`, `SessionRuntimeAppService`, SQLite-backed app test service, tonic gRPC smoke tests, and current transcript projection.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m2-memory-explainability-long-session-degradation-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m5-approval-shell-safety-hardening-implementation-plan.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

## M2 Baseline To Preserve

M2 has landed the memory explainability and long-session degradation plan. Preserve these boundaries:

- Do not reopen compression/recovery lifecycle vocabulary from M1.
- Do not change memory recall/write diagnostics added by M2.
- Do not make memory failure terminal unless the M2 contract already says it is terminal.
- Do not move runtime truth into CLI/TUI.

Required M2 evidence should keep passing:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

## Current Code Baseline

- `crates/zen-agent-domain/src/tool_call.rs` already has `ToolCallLifecycleState::{Requested, Running, Succeeded, Failed, Denied}` and uppercase `as_str()`.
- `crates/zen-agent-domain/src/runtime_event.rs` already has `PolicyDecisionRecorded`, `SandboxProfileSelected`, `ToolCallRequested`, `ToolCallStarted`, `ToolCallCompleted`, `ApprovalRequired`, and `ApprovalResolved`.
- `crates/zen-agent-app/src/session_runtime.rs` already records approval denial as a `ToolCallCompleted` event with outcome `DENIED`, `not_executed: true`, and an assistant denial message.
- Policy-denied and missing-tool paths currently return errors after task failure, but they do not yet emit a consistent tool outcome event.
- Executor failure records `ToolCallCompleted` with outcome `FAILED`, but the output shape is only `{ "error": ... }`.
- `crates/zen-agent-app/src/transcript_projection.rs` already projects non-`SUCCEEDED` tool completions as transcript `tool` items.
- `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs` already covers approval denial and successful post-approval tool execution.
- `bins/zen-agent-service/tests/grpc_smoke.rs` already covers gRPC approval approve, transcript reads, watch events, and remembered approvals.

## M3 Outcome Contract

M3 should freeze these exact observation rules:

| Case | Tool executed? | Tool event | Task state | Transcript-visible | Assistant-visible |
|------|------|------|------|------|------|
| Approval denied | No | `ToolCallCompleted.outcome=DENIED`, `not_executed=true`, `contract_kind=approval_denied` | `CANCELED` | tool item + assistant denial | denial text, never successful tool result |
| Policy rejected | No | `ToolCallCompleted.outcome=REJECTED`, `not_executed=true`, `contract_kind=policy_rejected` | `FAILED` | tool item | terminal error or assistant-safe failure text |
| Sandbox rejected | No | `ToolCallCompleted.outcome=REJECTED`, `not_executed=true`, `contract_kind=sandbox_rejected` | `FAILED` | tool item | terminal error, no success result |
| Executor failed | Attempted | `ToolCallCompleted.outcome=FAILED`, `not_executed=false`, `contract_kind=tool_failed` | `FAILED` | tool item | terminal error, no success result |
| Tool succeeded | Yes | `ToolCallCompleted.outcome=SUCCEEDED`, no transcript tool item | `EXECUTING` then continuation/completion | normal assistant result | tool result message only inside model continuation |

`REJECTED` is a new outcome string for pre-execution runtime rejection. It is distinct from `DENIED` because `DENIED` means a human/operator approval decision rejected a pending approval.

## Out Of Scope

- No new tool family, MCP, browser, plugin runtime, voice, remote shell, Docker, SSH, Modal, Daytona, or Singularity backend.
- No full policy engine rewrite.
- No new database table or runtime event stream.
- No provider fallback/router work.
- No CLI/TUI-owned interpretation of outcome truth.

## Task 1: Freeze Domain Outcome Vocabulary

**Files:**

- Modify: `crates/zen-agent-domain/src/tool_call.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`

**Step 1: Write the failing vocabulary test**

Add to `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`:

```rust
use zen_agent_domain::{
    ApprovalRequestState, ToolCallLifecycleState, ToolRuntimeContractKind, ToolRuntimeOutcome,
};

#[test]
fn tool_runtime_outcome_contract_names_are_stable() {
    assert_eq!(ToolRuntimeOutcome::Succeeded.as_str(), "SUCCEEDED");
    assert_eq!(ToolRuntimeOutcome::Denied.as_str(), "DENIED");
    assert_eq!(ToolRuntimeOutcome::Rejected.as_str(), "REJECTED");
    assert_eq!(ToolRuntimeOutcome::Failed.as_str(), "FAILED");

    assert_eq!(
        ToolRuntimeContractKind::ApprovalDenied.as_str(),
        "approval_denied"
    );
    assert_eq!(
        ToolRuntimeContractKind::PolicyRejected.as_str(),
        "policy_rejected"
    );
    assert_eq!(
        ToolRuntimeContractKind::SandboxRejected.as_str(),
        "sandbox_rejected"
    );
    assert_eq!(ToolRuntimeContractKind::ToolFailed.as_str(), "tool_failed");
    assert_eq!(ToolRuntimeContractKind::ToolSucceeded.as_str(), "tool_succeeded");
}
```

Keep the existing lifecycle test in the same file.

**Step 2: Run the test to verify it fails**

Run:

```bash
cargo test -p zen-agent-domain tool_runtime_outcome_contract_names_are_stable -q
```

Expected: FAIL because `ToolRuntimeOutcome` and `ToolRuntimeContractKind` do not exist.

**Step 3: Add minimal domain vocabulary**

In `crates/zen-agent-domain/src/tool_call.rs`, add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRuntimeOutcome {
    Succeeded,
    Denied,
    Rejected,
    Failed,
}

impl ToolRuntimeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Denied => "DENIED",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolRuntimeContractKind {
    ApprovalDenied,
    PolicyRejected,
    SandboxRejected,
    ToolFailed,
    ToolSucceeded,
}

impl ToolRuntimeContractKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalDenied => "approval_denied",
            Self::PolicyRejected => "policy_rejected",
            Self::SandboxRejected => "sandbox_rejected",
            Self::ToolFailed => "tool_failed",
            Self::ToolSucceeded => "tool_succeeded",
        }
    }
}
```

In `crates/zen-agent-domain/src/lib.rs`, export:

```rust
pub use tool_call::{
    ToolCallId, ToolCallLifecycleState, ToolCallRecord, ToolRuntimeContractKind,
    ToolRuntimeOutcome,
};
```

**Step 4: Run the test to verify it passes**

Run:

```bash
cargo test -p zen-agent-domain tool_runtime_outcome_contract_names_are_stable -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/tool_call.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs
git commit -m "feat: freeze tool runtime outcome vocabulary"
```

## Task 2: Add Runtime Event Output Contract Helper

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: Write failing output-shape assertions**

Extend `denied_policy_tool_approval_does_not_execute_tool_and_records_outcome` in `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
let events = service
    .list_runtime_events_after(started.session_id.clone(), 0)
    .await?;
let denied_event = events
    .iter()
    .find(|event| {
        event.event_kind == "ToolCallCompleted" && event.payload_json.contains("\"DENIED\"")
    })
    .expect("denied tool completion event");
let payload: serde_json::Value = serde_json::from_str(&denied_event.payload_json)?;
let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

assert_eq!(payload["outcome"], "DENIED");
assert_eq!(output["contract_kind"], "approval_denied");
assert_eq!(output["not_executed"], true);
assert_eq!(output["assistant_visible"], true);
assert_eq!(output["tool_visible"], true);
assert_eq!(output["transcript_visible"], true);
```

**Step 2: Run the test to verify it fails**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_policy_tool_approval_does_not_execute_tool_and_records_outcome -- --exact
```

Expected: FAIL because the output JSON does not contain the new contract fields.

**Step 3: Add a small local output helper**

In `crates/zen-agent-app/src/session_runtime.rs`, import the new domain names:

```rust
ToolRuntimeContractKind, ToolRuntimeOutcome,
```

Add near the existing helper functions at the bottom:

```rust
fn tool_runtime_contract_output_json(
    contract_kind: ToolRuntimeContractKind,
    error: impl Into<String>,
    message: impl Into<String>,
    reason: impl Into<String>,
    not_executed: bool,
) -> String {
    json!({
        "contract_kind": contract_kind.as_str(),
        "error": error.into(),
        "message": message.into(),
        "reason": reason.into(),
        "not_executed": not_executed,
        "tool_visible": true,
        "transcript_visible": true,
        "assistant_visible": true,
    })
    .to_string()
}
```

Then replace the approval-denied inline output JSON in `respond_approval_with_options` with:

```rust
outcome: ToolRuntimeOutcome::Denied.as_str().to_owned(),
output_json: tool_runtime_contract_output_json(
    ToolRuntimeContractKind::ApprovalDenied,
    "approval denied",
    "approval denied; tool not executed",
    approval.resolution_note.clone().unwrap_or_default(),
    true,
),
```

Do not change task state yet.

**Step 4: Run the test to verify it passes**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_policy_tool_approval_does_not_execute_tool_and_records_outcome -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "feat: standardize approval denied tool outcome"
```

## Task 3: Emit Tool Outcomes For Policy Rejection

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: Write failing policy rejection test**

Add this test to `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn policy_rejected_tool_records_non_executed_outcome_contract() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(started.session_id.clone(), "tool:echo hello world".to_owned())
        .await
        .expect_err("retired tool alias should be policy rejected");
    assert!(err.to_string().contains("tool:legacy.echo"));

    let events = service.list_runtime_events_after(started.session_id, 0).await?;
    let rejected = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"REJECTED\"")
                && event.payload_json.contains("policy_rejected")
        })
        .expect("policy rejected tool completion event");
    let payload: serde_json::Value = serde_json::from_str(&rejected.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["tool_name"], "echo");
    assert_eq!(payload["outcome"], "REJECTED");
    assert_eq!(output["contract_kind"], "policy_rejected");
    assert_eq!(output["not_executed"], true);

    Ok(())
}
```

**Step 2: Run the test to verify it fails**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke policy_rejected_tool_records_non_executed_outcome_contract -- --exact
```

Expected: FAIL because policy deny currently records `PolicyDecisionRecorded` and task failure but no `ToolCallCompleted` outcome event.

**Step 3: Add a helper to append non-executed tool completion**

In `crates/zen-agent-app/src/session_runtime.rs`, add:

```rust
async fn append_non_executed_tool_outcome(
    &self,
    session_id: &SessionId,
    next_sequence_no: &mut i64,
    task_id: &TaskId,
    tool_name: String,
    outcome: ToolRuntimeOutcome,
    contract_kind: ToolRuntimeContractKind,
    error: impl Into<String>,
    message: impl Into<String>,
    reason: impl Into<String>,
) -> Result<()> {
    self.append_runtime_event(
        session_id,
        next_sequence_no,
        RuntimeEventKind::ToolCallCompleted,
        serde_json::to_string(&ToolCallCompletedPayload {
            tool_call_id: format!(
                "{}-{}",
                contract_kind.as_str(),
                Uuid::new_v4()
            ),
            task_id: task_id.0.to_string(),
            tool_name,
            outcome: outcome.as_str().to_owned(),
            output_json: tool_runtime_contract_output_json(
                contract_kind,
                error,
                message,
                reason,
                true,
            ),
        })?,
    )
    .await
}
```

Use the existing `append_runtime_event` helper so sequence numbers remain service-owned.

**Step 4: Use it in policy deny path**

In `execute_registered_tool_request`, replace the policy deny block with logic that:

1. Creates `let mut next_sequence_no = sequence_start + 1;` because `sequence_start` was used for `PolicyDecisionRecorded`.
2. Appends a non-executed `ToolCallCompleted` event:

```rust
self.append_non_executed_tool_outcome(
    &session.session_id,
    &mut next_sequence_no,
    &executing_task.task_id,
    tool_prompt.requested_tool_name.clone(),
    ToolRuntimeOutcome::Rejected,
    ToolRuntimeContractKind::PolicyRejected,
    "policy rejected",
    format!("policy rejected tool: {}", tool_prompt.requested_tool_name),
    policy_decision.reason.clone(),
)
.await?;
```

3. Transitions the task to `FAILED` with reason `policy rejected tool`.
4. Preserves the current `tool:echo` migration error message.

**Step 5: Run the policy rejection test**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke policy_rejected_tool_records_non_executed_outcome_contract -- --exact
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "feat: record policy rejected tool outcomes"
```

## Task 4: Classify Sandbox Rejection And Executor Failure

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: Write failing executor failure contract test**

Add:

```rust
#[tokio::test]
async fn executor_failed_tool_records_failed_outcome_contract() -> Result<()> {
    let workspace = unique_workspace("executor-failed-contract")?;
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
    let err = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await
        .expect_err("write without create_dirs should fail");
    assert!(err.to_string().contains("parent directory does not exist"));

    let events = service.list_runtime_events_after(started.session_id, 0).await?;
    let failed = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"FAILED\"")
                && event.payload_json.contains("tool_failed")
        })
        .expect("failed tool completion event");
    let payload: serde_json::Value = serde_json::from_str(&failed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(payload["outcome"], "FAILED");
    assert_eq!(output["contract_kind"], "tool_failed");
    assert_eq!(output["not_executed"], false);

    Ok(())
}
```

**Step 2: Run it to verify it fails**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke executor_failed_tool_records_failed_outcome_contract -- --exact
```

Expected: FAIL because executor failure output only has `error`.

**Step 3: Add failure output helper**

In `session_runtime.rs`, add:

```rust
fn tool_failed_output_json(error: impl Into<String>) -> String {
    let error = error.into();
    tool_runtime_contract_output_json(
        ToolRuntimeContractKind::ToolFailed,
        error.clone(),
        "tool execution failed",
        error,
        false,
    )
}
```

In the `execute_allowed_tool_request` executor error branch, replace:

```rust
tool_call.output_json = Some(json!({ "error": error.to_string() }).to_string());
```

with:

```rust
tool_call.output_json = Some(tool_failed_output_json(error.to_string()));
```

Also use `ToolRuntimeOutcome::Failed.as_str()` when building the failed `ToolCallCompletedPayload`.

**Step 4: Run executor failure test**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke executor_failed_tool_records_failed_outcome_contract -- --exact
```

Expected: PASS.

**Step 5: Add sandbox rejected test only if a pre-execution sandbox rejection path exists**

Search:

```bash
rg "sandbox missing|SandboxProfileSelected|sandbox_profile" crates/zen-agent-app crates/zen-agent-adapters crates/zen-agent-domain
```

If the current runtime only discovers sandbox capability errors inside the executor, document that sandbox rejection is represented by `tool_failed` in M3 and deferred to `V0.3.1-M4` for a distinct pre-execution `sandbox_rejected` path. Do not invent a fake sandbox pre-check.

If there is already a service-owned pre-execution sandbox rejection branch, add a test named:

```rust
#[tokio::test]
async fn sandbox_rejected_tool_records_non_executed_outcome_contract() -> Result<()> {
    /* use the existing pre-execution sandbox rejection trigger */
}
```

Assert:

```rust
assert_eq!(payload["outcome"], "REJECTED");
assert_eq!(output["contract_kind"], "sandbox_rejected");
assert_eq!(output["not_executed"], true);
```

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "feat: classify tool failure outcomes"
```

## Task 5: Freeze Assistant Continuation Boundaries

**Files:**

- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs` only if the test exposes a bug
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: Write failing assistant-boundary test**

Add:

```rust
#[tokio::test]
async fn denied_model_requested_tool_does_not_continue_as_executed_result() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;
    let denied = service
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "operator denied".to_owned(),
        )
        .await?;
    let transcript = service.get_session_transcript(started.session_id).await?;

    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    assert!(transcript.items.iter().any(|item| {
        item.role == "tool"
            && item.text.contains("approval_denied")
            && item.text.contains("\"not_executed\":true")
    }));
    assert!(transcript.items.iter().any(|item| {
        item.role == "assistant" && item.text.contains("stub-approval-denied:")
    }));
    assert!(!transcript
        .items
        .iter()
        .any(|item| item.text.contains("approved-tool-finished: hello")));

    Ok(())
}
```

**Step 2: Run it**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_model_requested_tool_does_not_continue_as_executed_result -- --exact
```

Expected: PASS if Task 2 standardized the denied output. If it fails, fix only the denial branch so denied model-requested tools do not call `execute_model_turn_loop` with a fake successful tool result.

**Step 3: Add approved continuation regression**

Keep the existing `model_requested_tool_approval_can_resume_to_final_answer` test, but add assertions:

```rust
let events = service
    .list_runtime_events_after(started.session_id.clone(), 0)
    .await?;
assert!(events.iter().any(|event| {
    event.event_kind == "ToolCallCompleted" && event.payload_json.contains("\"SUCCEEDED\"")
}));
assert!(!events.iter().any(|event| {
    event.event_kind == "ToolCallCompleted" && event.payload_json.contains("\"not_executed\":true")
}));
```

**Step 4: Run focused tests**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke denied_model_requested_tool_does_not_continue_as_executed_result -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke model_requested_tool_approval_can_resume_to_final_answer -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "test: freeze assistant tool outcome boundaries"
```

## Task 6: Add gRPC Outcome Contract Evidence

**Files:**

- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write failing gRPC denial transcript test**

Add a test near the existing approval gRPC tests:

```rust
#[tokio::test]
async fn grpc_denied_tool_approval_returns_contract_visible_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut approval_client = ApprovalControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let waiting = session_client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"blocked\"}"
                .to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();

    let denied = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "deny".to_owned(),
            note: "not safe".to_owned(),
            remember_for_profile: false,
        })
        .await?
        .into_inner();
    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");

    let transcript = session_client
        .get_session_transcript(GetSessionTranscriptRequest {
            session_id: started.session_id,
        })
        .await?
        .into_inner();

    assert!(transcript.items.iter().any(|item| {
        item.role == "tool" && item.text.contains("approval_denied")
    }));
    assert!(transcript.items.iter().any(|item| {
        item.role == "assistant" && item.text.contains("stub-approval-denied:")
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run it**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_denied_tool_approval_returns_contract_visible_transcript -- --exact
```

Expected: PASS after Task 2. If it fails, inspect only the gRPC transcript mapping; do not move transcript projection to the client.

**Step 3: Add watch-event assertion if cheap**

If the test already has access to diagnostics or event streaming helpers, assert that a `ToolCallCompleted` event with `approval_denied` is visible through the service-owned event surface. Keep this in the same test only if it does not require large setup duplication.

**Step 4: Commit**

```bash
git add bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "test: cover grpc tool outcome contract"
```

## Task 7: Document M3 Contract And Run Acceptance Evidence

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Optional Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Test: no new test file

**Step 1: Update v0.3.1 milestone roadmap status**

Under `V0.3.1-M3`, add a short implementation-plan reference:

```markdown
**实施计划：**

- [2026-05-07-v0-3-1-m3-approval-tool-assistant-outcome-contract-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-07-v0-3-1-m3-approval-tool-assistant-outcome-contract-implementation-plan.md)
```

Do not mark `V0.3.1-M4` or `V0.3.1-M5` complete.

**Step 2: Update operator guide**

In the `Approval Safety` section, add:

```markdown
Denied or rejected high-risk tool outcomes should be read from service-owned diagnostics and transcript projection:

- `approval_denied`: operator denied a pending approval; tool was not executed.
- `policy_rejected`: policy rejected the tool before execution.
- `sandbox_rejected`: sandbox rejected the tool before execution when a pre-execution sandbox check exists.
- `tool_failed`: executor attempted the tool and failed.

For non-success tool outcomes, transcript includes a `tool` item with `contract_kind` and `not_executed` fields. CLI/TUI must display these service-owned fields rather than inferring execution state locally.
```

**Step 3: Update limitations only if needed**

If sandbox rejection remains executor-discovered in M3, add:

```markdown
- Distinct pre-execution `sandbox_rejected` outcome is reserved by the v0.3.1 contract, but paths that are only discoverable inside the current executor may still surface as `tool_failed` until v0.3.1-M4 failure-state hardening.
```

**Step 4: Run M3 acceptance evidence**

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 5: Run M2 regression evidence**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS. M3 must not regress memory/recovery explainability.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "docs: document v0.3.1 m3 outcome contract"
```

## Final M3 Verification

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: all PASS.

## M3 Completion Criteria

`V0.3.1-M3` is complete when all of the following are true:

- Domain exports stable `ToolRuntimeOutcome` and `ToolRuntimeContractKind` vocabulary.
- Approval denial emits a non-executed `DENIED` tool outcome with `contract_kind=approval_denied`.
- Policy rejection emits a non-executed `REJECTED` tool outcome with `contract_kind=policy_rejected`.
- Executor failure emits `FAILED` with `contract_kind=tool_failed` and `not_executed=false`.
- Assistant continuation never receives denied/rejected outcomes as successful tool results.
- Transcript projection shows non-success tool outcomes as tool items.
- gRPC transcript evidence proves the contract remains service-owned.
- M2 memory diagnostics tests still pass.

## Handoff To V0.3.1-M4

Leave these items explicitly for `V0.3.1-M4`:

- Timeout-specific outcome tests.
- Partial execution and partial output matrix.
- Post-approval failure matrix.
- CLI/TUI rendering checks for every failure state.
- Any deeper split between executor-discovered sandbox failures and true pre-execution `sandbox_rejected`.
