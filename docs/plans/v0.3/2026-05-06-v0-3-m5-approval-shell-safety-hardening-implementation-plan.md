# V0.3-M5 Approval Shell Safety Hardening Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Harden approval and native shell/write safety so high-risk tool execution is explainable, secret-safe, auditable, and optionally reusable only inside the current personal profile.

**Architecture:** Keep `zen-agent-service` as the owner of approval truth, tool execution, policy, sandbox, budget, diagnostics, and remembered decisions. CLI/TUI remain thin clients that render service-owned approval snapshots and call gRPC control-plane methods. Shell secret redaction belongs in `NativeToolExecutor`, while remembered approval matching belongs in app/service state before execution and must fall back to manual approval on ambiguity.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `prost`, `sqlx` SQLite, `serde_json`, existing `SessionRuntimeAppService`, existing native tool executor, existing CLI/TUI gRPC clients.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m1-streaming-runtime-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m2-interactive-tui-cli-local-console-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md`

## Current Code Baseline

M5 starts from this actual code state:

- `crates/zen-agent-domain/src/approval.rs` has `ApprovalRequestRecord` with `requested_action`, `reason`, state, and `resolution_note`, but no structured safety fields or remembered decision metadata.
- `crates/zen-agent-domain/src/policy.rs` has `PolicyDecision` with `reason`, `sandbox_profile_name`, and `estimated_tool_units`, but no risk category, workspace root, or approval pattern key.
- `crates/zen-agent-domain/src/runtime_event.rs` has `ApprovalRequiredPayload` and `ApprovalResolvedPayload`, but the approval required event does not include command/path/workspace/sandbox/budget/risk details.
- `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` executes `native.shell.run` through the process environment without explicit provider/API secret redaction.
- `crates/zen-agent-adapters/src/sqlite/approval_request_store.rs` persists approval requests but has no remembered approval table/store.
- `crates/zen-agent-app/src/session_runtime.rs` already persists policy-gated approvals, denial outcomes, and assistant-visible `stub-approval-denied` transcript items.
- M4 diagnostics and client snapshots already expose provider fields; M5 should add approval safety fields without regressing those diagnostics.

## M5 Scope

In scope:

- Approval request and event payloads include command/path, workspace root, sandbox profile, estimated budget cost, risk reason, and deterministic pattern key.
- Shell subprocess execution redacts provider/API secret-like environment variables before command execution.
- Approval decisions record operator-visible explanation and pattern key.
- Remembered approvals are local personal-profile decisions with list/revoke/diagnostics surfaces.
- Remembered approval matching is exact and deterministic; collisions or uncertain matches fall back to manual approval.
- Denied tool result remains assistant-visible and includes enough reason text to prevent the model assuming execution happened.
- CLI/TUI render approval safety context and remembered decision status.

Out of scope:

- No enterprise approval chain.
- No multi-user or team policy.
- No remote approval service.
- No persistent shell backend.
- No SSH/Docker/Modal/Daytona terminal backend.
- No broad command-risk static analyzer beyond deterministic M5 risk labels and pattern keys.

## Task 1: Extend Approval Safety Domain Contract

**Files:**

- Modify: `crates/zen-agent-domain/src/approval.rs`
- Modify: `crates/zen-agent-domain/src/policy.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`
- Modify: `crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`

**Step 1: Write failing approval safety metadata test**

Add to `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`:

```rust
#[test]
fn approval_request_carries_operator_visible_safety_context() {
    let context = zen_agent_domain::ApprovalSafetyContext {
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "workspace shell command requires approval".to_owned(),
        pattern_key: "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q".to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
    };

    assert_eq!(context.sandbox_profile_name, "WORKSPACE_SHELL");
    assert!(context.pattern_key.contains("native.shell.run"));
    assert!(context.operator_explanation.contains("workspace"));
}
```

**Step 2: Write failing policy pattern key test**

Add to `crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs`:

```rust
#[test]
fn policy_decision_can_explain_approval_pattern_and_risk() {
    let decision = PolicyDecision::require_approval_with_sandbox(
        "native.shell.run",
        "workspace shell command",
        "WORKSPACE_SHELL",
    )
    .with_risk("shell command can read workspace state")
    .with_pattern_key("profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q");

    assert_eq!(decision.risk_reason.as_deref(), Some("shell command can read workspace state"));
    assert!(decision.approval_pattern_key.as_deref().unwrap().contains("native.shell.run"));
}
```

**Step 3: Write failing runtime event payload test**

Add to `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`:

```rust
#[test]
fn approval_required_event_carries_safety_context() {
    let payload = ApprovalRequiredPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        requested_action: "native.shell.run".to_owned(),
        reason: "workspace shell command".to_owned(),
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can read workspace state".to_owned(),
        pattern_key: "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q".to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
    };

    assert_eq!(payload.command.as_deref(), Some("cargo test -q"));
    assert_eq!(payload.estimated_tool_units, 3);
}
```

**Step 4: Run tests to verify failure**

Run:

```bash
cargo test -p zen-agent-domain approval_request_carries_operator_visible_safety_context -q
cargo test -p zen-agent-domain policy_decision_can_explain_approval_pattern_and_risk -q
cargo test -p zen-agent-domain approval_required_event_carries_safety_context -q
```

Expected: FAIL because the new safety structs/fields do not exist.

**Step 5: Add domain structs and fields**

In `crates/zen-agent-domain/src/approval.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalSafetyContext {
    pub command: Option<String>,
    pub path: Option<String>,
    pub workspace_root: Option<String>,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
    pub risk_reason: String,
    pub pattern_key: String,
    pub operator_explanation: String,
}
```

Extend `ApprovalRequestRecord`:

```rust
pub safety_context: Option<ApprovalSafetyContext>,
pub approval_pattern_key: Option<String>,
pub operator_explanation: Option<String>,
```

In `crates/zen-agent-domain/src/policy.rs`, extend `PolicyDecision`:

```rust
pub risk_reason: Option<String>,
pub approval_pattern_key: Option<String>,
```

Add helpers:

```rust
pub fn with_risk(mut self, risk_reason: impl Into<String>) -> Self {
    self.risk_reason = Some(risk_reason.into());
    self
}

pub fn with_pattern_key(mut self, pattern_key: impl Into<String>) -> Self {
    self.approval_pattern_key = Some(pattern_key.into());
    self
}
```

In `crates/zen-agent-domain/src/runtime_event.rs`, extend `ApprovalRequiredPayload` with the fields from the test.

**Step 6: Re-export new types**

In `crates/zen-agent-domain/src/lib.rs`, export `ApprovalSafetyContext`.

**Step 7: Run domain tests**

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-domain --test policy_budget_sandbox_domain_smoke -q
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-domain/src/approval.rs crates/zen-agent-domain/src/policy.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs
git commit -m "feat: add approval safety domain context"
```

## Task 2: Persist Approval Safety Context And Remembered Decisions

**Files:**

- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/approval_request_store.rs`
- Modify: `crates/zen-agent-ports/src/approval_request_store.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs`

**Step 1: Write failing SQLite persistence test**

Add to `crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn sqlite_store_persists_approval_safety_context_and_remembered_decision() -> Result<()> {
    let store = open_temp_store("approval-safety").await?;
    let approval = approval_record_for_test().with_safety_context(
        zen_agent_domain::ApprovalSafetyContext {
            command: Some("cargo test -q".to_owned()),
            path: None,
            workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
            sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
            estimated_tool_units: 3,
            risk_reason: "shell command can read workspace state".to_owned(),
            pattern_key: "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q".to_owned(),
            operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
        },
    );

    let created = store.create_approval_request(approval).await?;
    let reloaded = store
        .get_approval_request(&created.approval_request_id)
        .await?
        .expect("approval");
    assert_eq!(reloaded.safety_context.as_ref().unwrap().estimated_tool_units, 3);

    store
        .remember_approval_decision(zen_agent_domain::RememberedApprovalDecision {
            remembered_approval_id: uuid::Uuid::new_v4().to_string(),
            profile_id: "local".to_owned(),
            pattern_key: reloaded.approval_pattern_key.clone().expect("pattern"),
            decision: "APPROVED".to_owned(),
            note: "approved for local test".to_owned(),
            created_at: time::OffsetDateTime::now_utc(),
        })
        .await?;

    let remembered = store
        .list_remembered_approval_decisions("local")
        .await?;
    assert_eq!(remembered.len(), 1);
    assert_eq!(remembered[0].decision, "APPROVED");
    Ok(())
}
```

Adjust helper names to match the existing test helper style in this file.

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-adapters sqlite_store_persists_approval_safety_context_and_remembered_decision -q
```

Expected: FAIL because safety columns and remembered decision APIs do not exist.

**Step 3: Add remembered approval domain record**

In `crates/zen-agent-domain/src/approval.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedApprovalDecision {
    pub remembered_approval_id: String,
    pub profile_id: String,
    pub pattern_key: String,
    pub decision: String,
    pub note: String,
    pub created_at: OffsetDateTime,
}
```

Export it from `crates/zen-agent-domain/src/lib.rs`.

**Step 4: Extend approval store port**

In `crates/zen-agent-ports/src/approval_request_store.rs`, add:

```rust
async fn remember_approval_decision(
    &self,
    decision: RememberedApprovalDecision,
) -> Result<RememberedApprovalDecision>;

async fn find_remembered_approval_decision(
    &self,
    profile_id: &str,
    pattern_key: &str,
) -> Result<Vec<RememberedApprovalDecision>>;

async fn list_remembered_approval_decisions(
    &self,
    profile_id: &str,
) -> Result<Vec<RememberedApprovalDecision>>;

async fn revoke_remembered_approval_decision(
    &self,
    profile_id: &str,
    remembered_approval_id: &str,
) -> Result<bool>;
```

Use `Vec` for lookup so collision detection is explicit.

**Step 5: Extend SQLite schema**

In `crates/zen-agent-adapters/src/sqlite/schema.rs`, use `ensure_column` for backward compatibility:

```rust
ensure_column(pool, "approval_requests", "safety_context_json", "TEXT").await?;
ensure_column(pool, "approval_requests", "approval_pattern_key", "TEXT").await?;
ensure_column(pool, "approval_requests", "operator_explanation", "TEXT").await?;
```

Add table:

```sql
CREATE TABLE IF NOT EXISTS remembered_approval_decisions (
    remembered_approval_id TEXT PRIMARY KEY,
    profile_id TEXT NOT NULL,
    pattern_key TEXT NOT NULL,
    decision TEXT NOT NULL,
    note TEXT NOT NULL,
    created_at TEXT NOT NULL
);
```

Add indexes:

```sql
CREATE INDEX IF NOT EXISTS idx_remembered_approval_profile_pattern
ON remembered_approval_decisions(profile_id, pattern_key, remembered_approval_id);

CREATE INDEX IF NOT EXISTS idx_remembered_approval_profile_created
ON remembered_approval_decisions(profile_id, created_at DESC, remembered_approval_id DESC);
```

Do not add a uniqueness constraint on `(profile_id, pattern_key)` in M5; collisions must be detectable and must force manual approval.

**Step 6: Map new fields in SQLite store**

In `crates/zen-agent-adapters/src/sqlite/approval_request_store.rs`:

- Serialize `ApprovalSafetyContext` to `safety_context_json`.
- Read `safety_context_json` with `serde_json::from_str`.
- Persist `approval_pattern_key`.
- Persist `operator_explanation`.
- Implement the remembered decision port methods.

**Step 7: Run adapter tests**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_tool_approval_runtime_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-domain/src/approval.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-ports/src/approval_request_store.rs crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/approval_request_store.rs crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs
git commit -m "feat: persist approval safety and remembered decisions"
```

## Task 3: Redact Provider And API Secrets From Native Shell Environment

**Files:**

- Modify: `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`

**Step 1: Write failing secret redaction test**

Add to `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`:

```rust
#[tokio::test]
async fn native_shell_run_redacts_provider_and_api_secret_environment() -> Result<()> {
    std::env::set_var("OPENAI_API_KEY", "should-not-leak");
    std::env::set_var("ZEN_AGENT_TEST_TOKEN", "should-not-leak");
    std::env::set_var("ZEN_AGENT_TEST_SAFE_VALUE", "visible");
    let workspace = unique_workspace("shell-redaction")?;
    let command = if cfg!(windows) {
        "[Console]::Out.WriteLine($env:OPENAI_API_KEY); [Console]::Out.WriteLine($env:ZEN_AGENT_TEST_TOKEN); [Console]::Out.WriteLine($env:ZEN_AGENT_TEST_SAFE_VALUE)"
    } else {
        "printf '%s\\n' \"$OPENAI_API_KEY\" \"$ZEN_AGENT_TEST_TOKEN\" \"$ZEN_AGENT_TEST_SAFE_VALUE\""
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({ "command": command }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::workspace_shell()),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    let stdout = output["stdout"].as_str().expect("stdout");
    assert!(!stdout.contains("should-not-leak"));
    assert!(stdout.contains("visible"));

    std::env::remove_var("OPENAI_API_KEY");
    std::env::remove_var("ZEN_AGENT_TEST_TOKEN");
    std::env::remove_var("ZEN_AGENT_TEST_SAFE_VALUE");
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-adapters native_shell_run_redacts_provider_and_api_secret_environment -q
```

Expected: FAIL because shell subprocess inherits the current process environment.

**Step 3: Implement redaction helper**

In `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`, add:

```rust
fn should_redact_env_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("API_KEY")
        || upper.contains("ACCESS_TOKEN")
        || upper.ends_with("_TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PRIVATE_KEY")
        || upper.contains("AUTHORIZATION")
        || upper.contains("BEARER")
}
```

Before `command.output()`, call:

```rust
for (name, _) in std::env::vars() {
    if should_redact_env_var(&name) {
        command.env_remove(name);
    }
}
```

Do not call `env_clear()` in M5 because platform-critical variables like `PATH`, `SystemRoot`, `HOME`, and locale values may be required to run commands.

**Step 4: Include redaction metadata in shell output**

Add `redacted_env_count` to the shell output JSON. Do not include redacted variable names in command output for M5; counts are enough for operator diagnostics without leaking names.

**Step 5: Run native executor tests**

Run:

```bash
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/tools/native_tool_executor.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs
git commit -m "feat: redact secrets from native shell environment"
```

## Task 4: Generate Approval Safety Context In Runtime And Preserve Denied Tool Outcome

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Write failing runtime approval safety test**

Add to `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn native_shell_approval_contains_safety_context() -> Result<()> {
    let workspace = unique_workspace("approval-shell-safety")?;
    let service = test_runtime_with_workspace(workspace.clone())?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.shell.run {\"command\":\"cargo test -q\"}".to_owned(),
        )
        .await?;

    let approval = service
        .get_approval_request(waiting.approval_request_id.expect("approval id"))
        .await?
        .expect("approval");
    let safety = approval.safety_context.expect("safety context");

    assert_eq!(safety.command.as_deref(), Some("cargo test -q"));
    assert_eq!(safety.sandbox_profile_name, "WORKSPACE_SHELL");
    assert_eq!(safety.workspace_root.as_deref(), Some(workspace.to_string_lossy().as_ref()));
    assert!(safety.risk_reason.contains("shell"));
    assert!(safety.pattern_key.contains("native.shell.run"));
    Ok(())
}
```

Adjust helper names to match existing `tool_approval_runtime_smoke.rs`.

**Step 2: Write failing denied outcome assertion**

Extend `denied_policy_tool_approval_does_not_execute_tool_and_records_outcome` to assert:

```rust
assert!(transcript.items.iter().any(|item| {
    item.role == "tool"
        && item.text.contains("approval denied")
        && item.text.contains("not executed")
}));
```

If the current transcript projection only stores assistant denial text, update the test expectation to require a tool-result-visible item or structured assistant-visible tool result. M5's requirement is that the model-visible continuation cannot confuse denial with execution.

**Step 3: Run tests to verify failure**

Run:

```bash
cargo test -p zen-agent-app native_shell_approval_contains_safety_context -q
cargo test -p zen-agent-app denied_policy_tool_approval_does_not_execute_tool_and_records_outcome -q
```

Expected: FAIL until runtime builds and persists safety context and denied tool outcome is explicit.

**Step 4: Build deterministic pattern keys**

In `crates/zen-agent-app/src/session_runtime.rs`, add helper:

```rust
fn build_approval_pattern_key(
    profile_id: &str,
    tool_name: &str,
    sandbox_profile_name: &str,
    input_json: &str,
) -> String {
    let value = serde_json::from_str::<serde_json::Value>(input_json).unwrap_or(serde_json::Value::Null);
    let command = value.get("command").and_then(|v| v.as_str()).unwrap_or("");
    let path = value.get("path").and_then(|v| v.as_str()).unwrap_or("");
    format!(
        "profile:{profile_id}|tool:{tool_name}|sandbox:{sandbox_profile_name}|command:{command}|path:{path}"
    )
}
```

Use a stable personal profile id. If no explicit profile id exists in app configuration yet, use `"local"` and document that M6 may rename it once profile identity is formalized.

**Step 5: Build `ApprovalSafetyContext` from policy action**

When creating policy tool approval:

- Parse `command` for `native.shell.run`.
- Parse `path` for `native.fs.write`.
- Include workspace root from `ToolExecutionContext`.
- Include `sandbox_profile_name` from policy decision.
- Include `estimated_tool_units`.
- Use policy `reason` plus `risk_reason`.
- Store `approval_pattern_key`.
- Store operator explanation.
- Emit these fields in `ApprovalRequiredPayload`.

**Step 6: Preserve explicit denied tool result**

When approval is denied for a policy tool action:

- Do not execute the tool.
- Mark the task canceled as today.
- Append model-visible output that states the tool was not executed.
- Ensure transcript projection includes the denial outcome.
- Keep existing assistant-visible `stub-approval-denied` behavior if tests depend on it, but add the more explicit tool-result outcome.

**Step 7: Run app tests**

Run:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: attach approval safety context at runtime"
```

## Task 5: Apply Remembered Approval Decisions With Collision Fallback

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`

**Step 1: Write failing remembered approval reuse test**

Add to `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn remembered_approval_reuses_exact_pattern_without_prompting() -> Result<()> {
    let workspace = unique_workspace("remembered-approval")?;
    let service = test_runtime_with_workspace(workspace)?;
    let started = service.start_session().await?;
    let prompt = "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned();

    let waiting = service.submit_prompt(started.session_id.clone(), prompt.clone()).await?;
    let approval_id = waiting.approval_request_id.expect("approval id");
    let approved = service
        .respond_approval_with_options(
            approval_id,
            "approve".to_owned(),
            "remember this exact shell command".to_owned(),
            true,
        )
        .await?;
    assert_eq!(approved.approval_state, "APPROVED");

    let reused = service.submit_prompt(started.session_id, prompt).await?;
    assert_eq!(reused.approval_request_state.as_deref(), None);
    assert_eq!(reused.task_lifecycle_state, "COMPLETED");
    Ok(())
}
```

Use the actual service test helper names; if `respond_approval_with_options` does not exist, this task creates it.

**Step 2: Write failing collision fallback test**

Add:

```rust
#[tokio::test]
async fn remembered_approval_collision_falls_back_to_manual_approval() -> Result<()> {
    let workspace = unique_workspace("remembered-collision")?;
    let service = test_runtime_with_workspace(workspace)?;
    seed_two_remembered_decisions_with_same_pattern(&service).await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id,
            "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
        )
        .await?;

    assert_eq!(waiting.approval_request_state.as_deref(), Some("PENDING"));
    let events = service.list_session_runtime_events(waiting.session_id).await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "ApprovalRememberedDecisionRejected"
            && event.payload_json.contains("collision")
    }));
    Ok(())
}
```

**Step 3: Add runtime event for remembered decision rejection**

In `crates/zen-agent-domain/src/runtime_event.rs`, add:

- `RuntimeEventKind::ApprovalRememberedDecisionApplied`
- `RuntimeEventKind::ApprovalRememberedDecisionRejected`
- payloads with `task_id`, `pattern_key`, `reason`

**Step 4: Extend approval response API at app layer**

Add an app-layer option:

```rust
pub struct RespondApprovalOptions {
    pub remember_for_profile: bool,
}
```

Keep existing `respond_approval(...)` behavior equivalent to `remember_for_profile = false` so current callers and tests continue to pass.

**Step 5: Store remembered decisions only on explicit approve**

When an approval is approved and `remember_for_profile = true`:

- Require `approval.approval_pattern_key`.
- Store `RememberedApprovalDecision` for `profile_id = "local"`.
- Do not remember denied decisions in M5.
- Do not remember approvals missing a pattern key.

**Step 6: Check remembered decisions before creating a new approval**

Before `create_policy_tool_approval(...)`:

- Build the pattern key.
- Query `find_remembered_approval_decision("local", &pattern_key)`.
- If zero matches: create manual approval.
- If one approved match: execute the tool and append `ApprovalRememberedDecisionApplied`.
- If more than one match or non-approved content: append `ApprovalRememberedDecisionRejected` and create manual approval.

**Step 7: Run app and domain tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "feat: apply remembered approval decisions"
```

## Task 6: Add gRPC Surfaces For Approval Safety And Remembered Decisions

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write failing proto smoke test**

Add to `crates/zen-agent-proto/tests/proto_smoke.rs`:

```rust
#[test]
fn proto_exposes_m5_approval_safety_contract() {
    let approval = ApprovalRequestSnapshot {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: "native.shell.run".to_owned(),
        reason: "workspace shell command".to_owned(),
        resolution_note: String::new(),
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can read workspace state".to_owned(),
        pattern_key: "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q".to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
        remembered_decision_state: "NONE".to_owned(),
    };

    let remember = RespondApprovalRequest {
        approval_request_id: "approval-1".to_owned(),
        decision: "approve".to_owned(),
        note: "ok".to_owned(),
        remember_for_profile: true,
    };

    assert_eq!(approval.estimated_tool_units, 3);
    assert!(remember.remember_for_profile);
}
```

**Step 2: Run proto test to verify failure**

Run:

```bash
cargo test -p zen-agent-proto proto_exposes_m5_approval_safety_contract -q
```

Expected: FAIL because fields do not exist.

**Step 3: Extend proto messages**

In `control_plane.proto`, extend `RespondApprovalRequest`:

```proto
bool remember_for_profile = 4;
```

Extend `ApprovalRequestSnapshot`:

```proto
optional string command = 7;
optional string path = 8;
optional string workspace_root = 9;
string sandbox_profile_name = 10;
uint32 estimated_tool_units = 11;
string risk_reason = 12;
string pattern_key = 13;
string operator_explanation = 14;
string remembered_decision_state = 15;
```

Add messages:

```proto
message RememberedApprovalDecisionSnapshot {
  string remembered_approval_id = 1;
  string profile_id = 2;
  string pattern_key = 3;
  string decision = 4;
  string note = 5;
  string created_at = 6;
}

message ListRememberedApprovalsRequest {}
message ListRememberedApprovalsReply {
  repeated RememberedApprovalDecisionSnapshot decisions = 1;
}

message RevokeRememberedApprovalRequest {
  string remembered_approval_id = 1;
}

message RevokeRememberedApprovalReply {
  bool revoked = 1;
}
```

Extend `ApprovalControl`:

```proto
rpc ListRememberedApprovals(ListRememberedApprovalsRequest) returns (ListRememberedApprovalsReply);
rpc RevokeRememberedApproval(RevokeRememberedApprovalRequest) returns (RevokeRememberedApprovalReply);
```

**Step 4: Map service fields**

In `bins/zen-agent-service/src/grpc.rs`:

- Map `remember_for_profile` into app-layer `RespondApprovalOptions`.
- Map `ApprovalSafetyContext` into `ApprovalRequestSnapshot`.
- Compute `remembered_decision_state` as `NONE`, `AVAILABLE`, `APPLIED`, or `COLLISION` where information is available.
- Implement list/revoke remembered approval RPCs from the service-owned store.

**Step 5: Add gRPC smoke test**

In `bins/zen-agent-service/tests/grpc_smoke.rs`, add a test that:

- Submits `native.shell.run` prompt.
- Gets diagnostics.
- Asserts latest approval includes command, workspace root, sandbox, budget, risk, pattern key.
- Approves with `remember_for_profile = true`.
- Lists remembered approvals.
- Revokes the remembered approval.

**Step 6: Run proto and service tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose approval safety control plane"
```

## Task 7: Add CLI Approval Safety And Remembered Approval Commands

**Files:**

- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI parser test**

In `bins/zen-agent-cli/src/main.rs` tests, extend the existing parser test:

```rust
let cli = Cli::parse_from(["zen-agent-cli", "approve", "approval-1", "--note", "ok", "--remember"]);
match cli.command {
    Command::Approve { approval_request_id, note, remember } => {
        assert_eq!(approval_request_id, "approval-1");
        assert_eq!(note, "ok");
        assert!(remember);
    }
    other => panic!("unexpected command: {other:?}"),
}

let cli = Cli::parse_from(["zen-agent-cli", "remembered-approvals"]);
assert!(matches!(cli.command, Command::RememberedApprovals));

let cli = Cli::parse_from(["zen-agent-cli", "revoke-remembered-approval", "remembered-1"]);
match cli.command {
    Command::RevokeRememberedApproval { remembered_approval_id } => {
        assert_eq!(remembered_approval_id, "remembered-1");
    }
    other => panic!("unexpected command: {other:?}"),
}
```

**Step 2: Run parser test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli cli_parser_accepts_chat_workflow_commands -q
```

Expected: FAIL because the new flag/commands do not exist.

**Step 3: Extend CLI snapshots and client calls**

In `bins/zen-agent-cli/src/client.rs`:

- Add approval safety fields to `ApprovalRequestSnapshot`.
- Add `remember_for_profile` to `respond_approval`.
- Add `RememberedApprovalDecisionSnapshot`.
- Add `list_remembered_approvals(endpoint)`.
- Add `revoke_remembered_approval(endpoint, remembered_approval_id)`.

**Step 4: Extend CLI formatters**

In `bins/zen-agent-cli/src/lib.rs`:

- Include command/path/workspace/sandbox/budget/risk/pattern/explanation in `run_inspect_session_command` and `run_inspect_task_command` output when `latest_approval` exists.
- Include `remembered_decision_state`.
- Add `run_remembered_approvals_command`.
- Add `run_revoke_remembered_approval_command`.
- Add `remember` option to `run_approve_command`; keep `run_approve_command(endpoint, id, note)` as a wrapper that passes `false` for existing tests.

**Step 5: Add CLI smoke test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[tokio::test]
async fn cli_approval_safety_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_cli_smoke_service().await?;
    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");

    let inspected = zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;
    assert!(inspected.contains("sandbox_profile: WORKSPACE_SHELL"));
    assert!(inspected.contains("risk_reason:"));
    assert!(inspected.contains("pattern_key:"));

    let approved = zen_agent_cli::run_approve_command_with_remember(
        endpoint.clone(),
        approval_id,
        "ok".to_owned(),
        true,
    )
    .await?;
    assert!(approved.contains("approval_state: APPROVED"));

    let remembered = zen_agent_cli::run_remembered_approvals_command(endpoint.clone()).await?;
    assert!(remembered.contains("native.shell.run"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 6: Run CLI tests**

Run:

```bash
cargo test -p zen-agent-cli cli_approval_safety_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli approval safety controls"
```

## Task 8: Render Approval Safety In TUI

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI render test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_approval_safety_smoke() {
    let mut snapshot = chat_snapshot_with_transcript(vec![("user", "run shell")]);
    snapshot.latest_approval = Some(zen_agent_tui::client::ApprovalRequestSnapshot {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        approval_state: "PENDING".to_owned(),
        requested_action: "native.shell.run".to_owned(),
        reason: "workspace shell command".to_owned(),
        resolution_note: String::new(),
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "shell command can read workspace state".to_owned(),
        pattern_key: "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q".to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
        remembered_decision_state: "NONE".to_owned(),
    });

    let rendered = zen_agent_tui::ui::render_chat_screen_for_test(&snapshot);
    assert!(rendered.contains("WORKSPACE_SHELL"));
    assert!(rendered.contains("cargo test -q"));
    assert!(rendered.contains("risk"));
    assert!(rendered.contains("remembered"));
}
```

Adjust helper names to match existing `tui_smoke.rs`.

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui tui_approval_safety_smoke -q
```

Expected: FAIL because TUI snapshots/rendering lack approval safety fields.

**Step 3: Extend TUI client snapshot**

In `bins/zen-agent-tui/src/client.rs`, add the proto approval safety fields to `ApprovalRequestSnapshot` and map them from gRPC.

**Step 4: Render approval safety context**

In `bins/zen-agent-tui/src/ui.rs`, render:

- requested action
- command or path
- workspace root
- sandbox profile
- estimated tool units
- risk reason
- remembered decision state

Keep it compact in the existing approval/status area; do not add a new runtime owner or local approval cache.

**Step 5: Optional scripted approval remember action**

If `InteractiveChatTestAction` already has approval actions, add a test-only remembered approve variant that passes `remember_for_profile = true` through the client. If this makes the interaction model too broad for M5, keep remembering as CLI-only and render TUI remembered state only.

**Step 6: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui tui_approval_safety_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: render tui approval safety context"
```

## Task 9: M5 Acceptance Closure And Milestone Backlinks

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Modify: `docs/plans/v0.3/2026-05-06-v0-3-m5-approval-shell-safety-hardening-implementation-plan.md`
- Test: existing cargo tests listed below

**Step 1: Verify M5 acceptance commands**

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_approval_safety_smoke -q
cargo test -p zen-agent-tui --test tui_smoke tui_approval_safety_smoke -q
```

Expected: PASS.

**Step 2: Run regression guard tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 3: Update milestone backlinks**

Ensure `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md` under `V0.3-M5` contains:

```markdown
**实施计划：**

- `docs/plans/v0.3/2026-05-06-v0-3-m5-approval-shell-safety-hardening-implementation-plan.md`
```

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/plans/v0.3/2026-05-06-v0-3-m5-approval-shell-safety-hardening-implementation-plan.md
git commit -m "docs: plan v0.3 m5 approval safety"
```

## Acceptance Criteria

- Approval requests and events explain command/path, workspace root, sandbox profile, estimated budget, risk reason, pattern key, and operator explanation.
- Native shell subprocess execution redacts provider/API secret-like environment variables and test coverage proves secrets do not leak through stdout.
- Approval decisions can optionally be remembered only for the local personal profile.
- Remembered approval reuse requires exactly one deterministic matching pattern.
- Remembered approval collision or uncertainty creates a normal manual approval.
- Denied tool approvals remain assistant-visible as "not executed" outcomes.
- CLI can inspect approval safety context, approve with remember, list remembered approvals, and revoke remembered approvals.
- TUI can render approval safety context and remembered decision state.
- Existing provider/profile, diagnostics, streaming, tool turn loop, and approval workflows do not regress.

## Full M5 Verification

Run:

```bash
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-domain --test policy_budget_sandbox_domain_smoke -q
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
cargo test -p zen-agent-adapters --test sqlite_tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_approval_safety_smoke -q
cargo test -p zen-agent-tui --test tui_smoke tui_approval_safety_smoke -q
```

Plan complete and saved to `docs/plans/v0.3/2026-05-06-v0-3-m5-approval-shell-safety-hardening-implementation-plan.md`.
