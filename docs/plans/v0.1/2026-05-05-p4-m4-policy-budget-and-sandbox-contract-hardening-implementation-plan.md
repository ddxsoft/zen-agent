# P4-M4 Policy Budget And Sandbox Contract Hardening Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 `P4-M3` tool registry / native tool / legacy compatibility baseline 之上，把个人级 tool policy、runtime budget 与 sandbox contract 正式化，使工具执行在进入 executor 之前具备可测试的 allow / approval / deny / budget / sandbox 决策边界。

**Architecture:** `P4-M4` 不引入企业级 policy engine、插件市场、真实 shell/filesystem/network 工具或多用户治理模型。实现路径是：先建立 domain/ports 的 personal policy、budget ledger 与 sandbox profile 合同，再用 adapter 提供静态个人策略和 SQLite budget ledger，最后把 `SubmitPrompt -> tool registry -> tool executor` 路径改成 `policy evaluation -> budget guard -> sandboxed tool execution`。Approval 复用 Phase 3 已有 `approval_requests` / `RespondApproval` 状态机；需要审批的 tool 不直接执行，而是在审批通过后由 service 继续执行原工具请求。

**Tech Stack:** Rust workspace, tokio, serde, serde_json, async-trait, anyhow, SQLite/sqlx, tonic, cargo test

## 当前代码基线

截至 `P4-M3` 已落地状态：

- phase marker 当前是 `p4-m3`
- `ToolSpec` / `ToolRegistryPort` / context-aware `ToolExecutorPort` 已成立
- `native.echo` 是唯一正式 native 高频工具
- `legacy.echo` / `echo` 通过 compatibility adapter 承接旧路径
- `SubmitPrompt` 当前在 `execute_tool_prompt()` 中只做 registry 存在性校验，然后立即创建 `ToolCallRecord` 并执行 tool
- `ApprovalRequestRecord`、`RespondApproval`、`WAITING_APPROVAL` 已成立，但还没有由 policy 自动触发的 tool approval
- 当前没有 policy / budget / sandbox domain model，也没有 budget ledger persistence
- 当前 executor context 只有 `workspace_id`、`session_id`、`task_id`，不能表达 sandbox capability boundary

因此，`P4-M4` 的真实缺口是：

1. 工具执行前没有 formal policy decision
2. 高频工具没有 session/workspace 级 budget guard
3. legacy compatibility tool 没有自动走 approval policy
4. approval 通过后没有恢复并执行原始 tool request 的 contract
5. executor context 没有 sandbox profile，无法冻结无网络、无文件系统、无 shell 的 personal baseline
6. policy/budget/sandbox 的 runtime event observability 还不存在
7. P4-M4 phase marker、baseline 文档和回归证据尚未冻结

## P4-M4 约束摘要

- 只做个人级 policy / budget / sandbox contract，不做企业级 RBAC、租户、组织审批链或 central governance
- 不新增 tool management gRPC / CLI / TUI surface
- 不引入真实 destructive filesystem、shell、network、browser、git 或 package-manager 工具
- 不引入 plugin marketplace、dynamic loading、WASM、MCP server 或 skills/context files
- 不替换 Phase 3 approval state machine，只复用既有 approval request / response path
- 不把 budget 做成计费系统；`P4-M4` 只冻结 deterministic personal execution budget
- 不做复杂 quota windows、分布式 lease、fairness scheduler 或 priority policy

## 推荐切片

推荐把 `P4-M4` 落成 6 个窄任务：

1. 用失败测试冻结 policy、budget、sandbox 的外显 contract
2. 在 domain / ports 建立 personal policy、budget ledger 与 sandbox profile 合同
3. 在 adapters 实现静态个人策略、SQLite budget ledger 和 sandbox profile catalog
4. 在 app runtime 接入 policy / budget / sandbox，并让 approval 通过后恢复 tool execution
5. 更新 phase marker、baseline 文档和 Phase 4 milestone 链接
6. 跑统一回归并确认没有提前混入 P5 或企业级治理问题域

额外执行约束：

- 每个 task 的提交都必须保持 workspace 可编译、可测试，不能把 enum 穷举 `match`、新增 struct 字段或测试构造器的编译补丁延后到下一个 task。
- 因此，一旦在 Task 2 引入新的 `RuntimeEventKind` 或 `ToolExecutionContext` 字段，必须在同一个 task 内同步更新 app 侧 exhaustive match、所有测试构造器，以及当前 `session_runtime` 中的兼容占位调用点。

### Task 1: 冻结 P4-M4 policy / budget / sandbox 失败测试

**Files:**
- Create: `crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs`
- Create: `crates/zen-agent-ports/tests/policy_budget_sandbox_ports_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_budget_ledger_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs`
- Create: `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/transcript_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 写 domain 失败测试**

Create `crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs`:

```rust
use zen_agent_domain::{
    BudgetScope, PersonalBudgetLimit, PolicyDecision, PolicyDecisionOutcome, SandboxCapability,
    SandboxProfile, ToolPolicyRequest,
};

#[test]
fn policy_decision_freezes_allow_approval_and_deny_contract() {
    let allowed = PolicyDecision::allow("native.echo", "native high-frequency tool");
    let approval = PolicyDecision::require_approval("legacy.echo", "legacy compatibility tool");
    let denied = PolicyDecision::deny("unknown.tool", "tool is not allowlisted");

    assert_eq!(allowed.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(approval.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(denied.outcome, PolicyDecisionOutcome::Deny);
    assert!(approval.reason.contains("legacy compatibility"));
}

#[test]
fn personal_budget_limit_tracks_session_tool_units() {
    let limit = PersonalBudgetLimit::session_tool_units(3);

    assert_eq!(limit.scope, BudgetScope::Session);
    assert_eq!(limit.max_tool_units, 3);
    assert!(limit.allows(2, 1));
    assert!(!limit.allows(3, 1));
}

#[test]
fn sandbox_profile_defaults_to_no_external_access() {
    let profile = SandboxProfile::no_external_access();

    assert_eq!(profile.name, "NO_EXTERNAL_ACCESS");
    assert!(!profile.allows(SandboxCapability::Network));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::Shell));
}

#[test]
fn tool_policy_request_carries_context_and_estimated_budget() {
    let request = ToolPolicyRequest::for_tool(
        "workspace-1",
        "session-1",
        "task-1",
        "native.echo",
        1,
    );

    assert_eq!(request.tool_name, "native.echo");
    assert_eq!(request.estimated_tool_units, 1);
}
```

**Step 2: 写 ports 失败测试**

Create `crates/zen-agent-ports/tests/policy_budget_sandbox_ports_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_domain::{BudgetChargeRecord, PolicyDecisionOutcome, ToolPolicyRequest};
use zen_agent_ports::{
    BudgetLedgerPort, BudgetUsageQuery, PolicyEvaluatorPort, SandboxProfileCatalogPort,
};

#[tokio::test]
async fn policy_evaluator_returns_allow_approval_or_deny() -> Result<()> {
    let evaluator = fake_policy_evaluator();

    let native = evaluator
        .evaluate_tool_request(ToolPolicyRequest::test_tool("native.echo"))
        .await?;
    let legacy = evaluator
        .evaluate_tool_request(ToolPolicyRequest::test_tool("legacy.echo"))
        .await?;
    let unknown = evaluator
        .evaluate_tool_request(ToolPolicyRequest::test_tool("unknown.tool"))
        .await?;

    assert_eq!(native.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(legacy.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(unknown.outcome, PolicyDecisionOutcome::Deny);
    Ok(())
}

#[tokio::test]
async fn budget_ledger_records_session_usage() -> Result<()> {
    let ledger = fake_budget_ledger();

    ledger
        .record_budget_charge(BudgetChargeRecord::test_session_tool_charge("session-1", 1))
        .await?;
    let usage = ledger
        .get_budget_usage(BudgetUsageQuery::session("session-1"))
        .await?;

    assert_eq!(usage.consumed_tool_units, 1);
    Ok(())
}

#[tokio::test]
async fn sandbox_catalog_resolves_no_external_access_profile() -> Result<()> {
    let catalog = fake_sandbox_catalog();
    let profile = catalog.get_sandbox_profile("NO_EXTERNAL_ACCESS").await?;

    assert_eq!(profile.name, "NO_EXTERNAL_ACCESS");
    assert!(profile.capabilities.is_empty());
    Ok(())
}
```

Add local fake structs in the same test file. They only need to implement the three new ports and can keep state in a `Mutex<Vec<BudgetChargeRecord>>`; do not add production fake adapters just for this ports smoke.

**Step 3: 写 adapters 失败测试**

Create `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_adapters::StaticPersonalPolicyEvaluator;
use zen_agent_domain::PolicyDecisionOutcome;
use zen_agent_ports::PolicyEvaluatorPort;

#[tokio::test]
async fn static_personal_policy_allows_native_echo_and_requires_legacy_approval() -> Result<()> {
    let evaluator = StaticPersonalPolicyEvaluator::for_p4_m4();

    let native = evaluator.evaluate_tool_request(test_request("native.echo")).await?;
    let legacy = evaluator.evaluate_tool_request(test_request("legacy.echo")).await?;
    let alias = evaluator.evaluate_tool_request(test_request("echo")).await?;
    let unknown = evaluator.evaluate_tool_request(test_request("unknown.tool")).await?;

    assert_eq!(native.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(legacy.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(alias.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(unknown.outcome, PolicyDecisionOutcome::Deny);
    assert_eq!(native.sandbox_profile_name, "NO_EXTERNAL_ACCESS");
    Ok(())
}
```

Add a local helper in the same test file:

```rust
fn test_request(tool_name: &str) -> zen_agent_domain::ToolPolicyRequest {
    zen_agent_domain::ToolPolicyRequest::for_tool(
        "workspace-1",
        "session-1",
        "task-1",
        tool_name,
        1,
    )
}
```

Create `crates/zen-agent-adapters/tests/sqlite_budget_ledger_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::BudgetChargeRecord;
use zen_agent_ports::{BudgetLedgerPort, BudgetUsageQuery};

#[tokio::test]
async fn sqlite_budget_ledger_persists_charges_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("budget-ledger");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    first
        .record_budget_charge(BudgetChargeRecord::test_session_tool_charge("session-1", 1))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let usage = reopened
        .get_budget_usage(BudgetUsageQuery::session("session-1"))
        .await?;

    assert_eq!(usage.consumed_tool_units, 1);
    Ok(())
}
```

Create `crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_adapters::StaticSandboxProfileCatalog;
use zen_agent_domain::SandboxCapability;
use zen_agent_ports::SandboxProfileCatalogPort;

#[tokio::test]
async fn p4_m4_sandbox_catalog_exposes_no_external_access_only() -> Result<()> {
    let catalog = StaticSandboxProfileCatalog::for_p4_m4();
    let profile = catalog.get_sandbox_profile("NO_EXTERNAL_ACCESS").await?;

    assert!(!profile.allows(SandboxCapability::Network));
    assert!(!profile.allows(SandboxCapability::FilesystemRead));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::Shell));
    Ok(())
}
```

Create `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`:

```rust
use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    BudgetChargedPayload, PolicyDecisionRecordedPayload, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SandboxProfileSelectedPayload, SessionId,
};
use zen_agent_ports::RuntimeEventStorePort;

#[tokio::test]
async fn sqlite_runtime_event_store_round_trips_policy_budget_and_sandbox_events() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime-events");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());

    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::PolicyDecisionRecorded,
            payload_json: serde_json::to_string(&PolicyDecisionRecordedPayload {
                task_id: "task-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                outcome: "ALLOW".to_owned(),
                reason: "allowlisted".to_owned(),
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 2,
            event_kind: RuntimeEventKind::SandboxProfileSelected,
            payload_json: serde_json::to_string(&SandboxProfileSelectedPayload {
                task_id: "task-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                sandbox_profile_name: "NO_EXTERNAL_ACCESS".to_owned(),
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 3,
            event_kind: RuntimeEventKind::BudgetCharged,
            payload_json: serde_json::to_string(&BudgetChargedPayload {
                task_id: "task-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                tool_units: 1,
                consumed_tool_units: 1,
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let events = reopened.list_session_events_after(&session_id, 0).await?;

    assert_eq!(events[0].event_kind, RuntimeEventKind::PolicyDecisionRecorded);
    assert_eq!(events[1].event_kind, RuntimeEventKind::SandboxProfileSelected);
    assert_eq!(events[2].event_kind, RuntimeEventKind::BudgetCharged);
    Ok(())
}
```

**Step 4: 写 app runtime 失败测试**

Create `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn native_tool_executes_after_policy_budget_and_sandbox_checks() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;
    let budget = service.get_session_budget_usage(started.session_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert!(tool_calls[0].output_json.as_deref().unwrap().contains("\"sandbox_profile\":\"NO_EXTERNAL_ACCESS\""));
    assert_eq!(budget.consumed_tool_units, 1);
    Ok(())
}

#[tokio::test]
async fn legacy_tool_requires_policy_approval_before_execution() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(started.session_id.clone(), "tool:legacy.echo hello".to_owned())
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state.as_deref(), Some("PENDING"));
    assert_eq!(service.list_task_tool_calls(submitted.task_id.clone()).await?.len(), 0);

    let approval_id = submitted.approval_request_id.expect("approval request id");
    let approved = service
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    let tool_calls = service.list_task_tool_calls(approved.task_id.clone()).await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "legacy.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"compatibility_adapter\":\"p4-m3\""));
    Ok(())
}

#[tokio::test]
async fn denied_policy_fails_before_tool_call_is_persisted() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(started.session_id.clone(), "tool:unknown.tool {}".to_owned())
        .await
        .expect_err("unknown tool should be denied by policy");

    assert!(err.to_string().contains("policy denied tool: unknown.tool"));
    let session = service.get_session(started.session_id.clone()).await?.unwrap();
    let task_id = session.latest_task_id.expect("failed task id");
    let task = service.get_task(task_id.clone()).await?.unwrap();

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(service.list_task_tool_calls(task_id).await?.len(), 0);
    Ok(())
}

#[tokio::test]
async fn budget_exhaustion_fails_before_tool_execution() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service_with_session_tool_budget(1).await?;
    let started = service.start_session().await?;

    service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"first\"}".to_owned(),
        )
        .await?;
    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"second\"}".to_owned(),
        )
        .await
        .expect_err("second tool call should exceed budget");

    assert!(err.to_string().contains("budget exceeded"));
    Ok(())
}
```

**Step 5: 写 gRPC smoke 失败测试**

Modify `bins/zen-agent-service/tests/grpc_smoke.rs` with one thin outer assertion:

```rust
#[tokio::test]
async fn grpc_legacy_tool_requires_policy_approval_then_executes_after_approval() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session_client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let submitted = session_client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "tool:legacy.echo hello".to_owned(),
        })
        .await?
        .into_inner();

    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state, "PENDING");

    let mut approval_client = ApprovalControlClient::connect(endpoint.clone()).await?;
    let approved = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: submitted.approval_request_id,
            decision: "approve".to_owned(),
            note: "ok".to_owned(),
        })
        .await?
        .into_inner();

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Also update the existing tool event stream expectations in `bins/zen-agent-service/tests/grpc_smoke.rs` and `crates/zen-agent-app/tests/transcript_smoke.rs` so the failing tests already describe the future `P4-M4` observability contract:

- tool event streams must grow from pure tool lifecycle events to `PolicyDecisionRecorded`, `SandboxProfileSelected`, `ToolCallRequested`, `ToolCallStarted`, `ToolCallCompleted`, `BudgetCharged`, `AssistantTurnCompleted`
- transcript projection must continue to render only user / assistant turns even after the new runtime events are stored

**Step 6: 运行测试确认当前 contract 不存在**

Run: `cargo test -p zen-agent-domain --test policy_budget_sandbox_domain_smoke`  
Expected: FAIL because policy / budget / sandbox domain types do not exist.

Run: `cargo test -p zen-agent-ports --test policy_budget_sandbox_ports_smoke`  
Expected: FAIL because policy evaluator, budget ledger, and sandbox catalog ports do not exist.

Run: `cargo test -p zen-agent-adapters --test static_personal_policy_smoke`  
Expected: FAIL because `StaticPersonalPolicyEvaluator` does not exist.

Run: `cargo test -p zen-agent-adapters --test sqlite_budget_ledger_smoke`  
Expected: FAIL because budget ledger persistence does not exist.

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke`  
Expected: FAIL because the new runtime event kinds and payloads do not exist yet.

Run: `cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke`  
Expected: FAIL because `SubmitPrompt` does not yet evaluate policy, budget, or sandbox before tool execution.

**Step 7: Commit**

```bash
git add crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs crates/zen-agent-ports/tests/policy_budget_sandbox_ports_smoke.rs crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs crates/zen-agent-adapters/tests/sqlite_budget_ledger_smoke.rs crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs crates/zen-agent-app/tests/transcript_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "test: freeze p4 m4 policy budget sandbox contract"
```

### Task 2: 建立 personal policy、budget 与 sandbox domain / ports 合同

**Files:**
- Create: `crates/zen-agent-domain/src/policy.rs`
- Create: `crates/zen-agent-domain/src/budget.rs`
- Create: `crates/zen-agent-domain/src/sandbox.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs`
- Create: `crates/zen-agent-ports/src/policy.rs`
- Create: `crates/zen-agent-ports/src/budget.rs`
- Create: `crates/zen-agent-ports/src/sandbox.rs`
- Modify: `crates/zen-agent-ports/src/tool_executor.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/transcript_projection.rs`
- Create: `crates/zen-agent-ports/tests/policy_budget_sandbox_ports_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs`
- Modify: `crates/zen-agent-ports/tests/tool_approval_ports_smoke.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

**Step 1: 新增 policy domain**

Recommended shape for `crates/zen-agent-domain/src/policy.rs`:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyDecisionOutcome {
    Allow,
    RequireApproval,
    Deny,
}

impl PolicyDecisionOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::RequireApproval => "REQUIRE_APPROVAL",
            Self::Deny => "DENY",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPolicyRequest {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub estimated_tool_units: u32,
}

impl ToolPolicyRequest {
    pub fn for_tool(
        workspace_id: impl Into<String>,
        session_id: impl Into<String>,
        task_id: impl Into<String>,
        tool_name: impl Into<String>,
        estimated_tool_units: u32,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            session_id: session_id.into(),
            task_id: task_id.into(),
            tool_name: tool_name.into(),
            estimated_tool_units,
        }
    }

    pub fn test_tool(tool_name: impl Into<String>) -> Self {
        Self::for_tool("workspace-1", "session-1", "task-1", tool_name, 1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecision {
    pub tool_name: String,
    pub outcome: PolicyDecisionOutcome,
    pub reason: String,
    pub sandbox_profile_name: String,
    pub estimated_tool_units: u32,
}

impl PolicyDecision {
    pub fn allow(tool_name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(tool_name, PolicyDecisionOutcome::Allow, reason)
    }

    pub fn require_approval(tool_name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(tool_name, PolicyDecisionOutcome::RequireApproval, reason)
    }

    pub fn deny(tool_name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::new(tool_name, PolicyDecisionOutcome::Deny, reason)
    }

    fn new(
        tool_name: impl Into<String>,
        outcome: PolicyDecisionOutcome,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            tool_name: tool_name.into(),
            outcome,
            reason: reason.into(),
            sandbox_profile_name: "NO_EXTERNAL_ACCESS".to_owned(),
            estimated_tool_units: 1,
        }
    }
}
```

**Step 2: 新增 budget domain**

Recommended shape for `crates/zen-agent-domain/src/budget.rs`:

```rust
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BudgetChargeId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BudgetScope {
    Session,
    Workspace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonalBudgetLimit {
    pub scope: BudgetScope,
    pub max_tool_units: u32,
}

impl PersonalBudgetLimit {
    pub fn session_tool_units(max_tool_units: u32) -> Self {
        Self {
            scope: BudgetScope::Session,
            max_tool_units,
        }
    }

    pub fn allows(&self, consumed_tool_units: u32, requested_tool_units: u32) -> bool {
        consumed_tool_units.saturating_add(requested_tool_units) <= self.max_tool_units
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetChargeRecord {
    pub budget_charge_id: BudgetChargeId,
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub tool_units: u32,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetUsageSnapshot {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub consumed_tool_units: u32,
}
```

**Step 3: 新增 sandbox domain**

Recommended shape for `crates/zen-agent-domain/src/sandbox.rs`:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SandboxCapability {
    Network,
    FilesystemRead,
    FilesystemWrite,
    Shell,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfile {
    pub name: String,
    pub capabilities: Vec<SandboxCapability>,
}

impl SandboxProfile {
    pub fn no_external_access() -> Self {
        Self {
            name: "NO_EXTERNAL_ACCESS".to_owned(),
            capabilities: Vec::new(),
        }
    }

    pub fn allows(&self, capability: SandboxCapability) -> bool {
        self.capabilities.contains(&capability)
    }
}
```

**Step 4: 扩展 runtime event kind**

Modify `crates/zen-agent-domain/src/runtime_event.rs`:

```rust
pub enum RuntimeEventKind {
    // existing variants...
    PolicyDecisionRecorded,
    BudgetCharged,
    SandboxProfileSelected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecisionRecordedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub outcome: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetChargedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub tool_units: u32,
    pub consumed_tool_units: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxProfileSelectedPayload {
    pub task_id: String,
    pub tool_name: String,
    pub sandbox_profile_name: String,
}
```

Do not add periodic budget heartbeat events. Only record decisions and charges caused by tool requests.

Because `RuntimeEventKind` is matched exhaustively in app prompt assembly and transcript projection, update those matches in this same task so the workspace still compiles. The new variants should be ignored for transcript/prompt reconstruction until Task 4 starts producing them.

**Step 5: 新增 ports**

Create `crates/zen-agent-ports/src/policy.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{PolicyDecision, ToolPolicyRequest};

#[async_trait]
pub trait PolicyEvaluatorPort: Send + Sync {
    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision>;
}
```

Create `crates/zen-agent-ports/src/budget.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{BudgetChargeRecord, BudgetUsageSnapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetUsageQuery {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
}

impl BudgetUsageQuery {
    pub fn session(session_id: impl Into<String>) -> Self {
        Self {
            workspace_id: None,
            session_id: Some(session_id.into()),
        }
    }
}

#[async_trait]
pub trait BudgetLedgerPort: Send + Sync {
    async fn record_budget_charge(&self, charge: BudgetChargeRecord) -> Result<BudgetChargeRecord>;
    async fn get_budget_usage(&self, query: BudgetUsageQuery) -> Result<BudgetUsageSnapshot>;
}
```

Create `crates/zen-agent-ports/src/sandbox.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::SandboxProfile;

#[async_trait]
pub trait SandboxProfileCatalogPort: Send + Sync {
    async fn get_sandbox_profile(&self, profile_name: &str) -> Result<SandboxProfile>;
}
```

**Step 6: 扩展 tool executor context**

Modify `crates/zen-agent-ports/src/tool_executor.rs`:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub sandbox_profile: SandboxProfile,
}
```

Update `ToolExecutionContext::test_default()` to use `SandboxProfile::no_external_access()`.

In the same task, update every existing constructor site that builds `ToolExecutionRequest` or `ToolExecutionContext`, including:

- `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- `crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs`
- `crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs`
- `crates/zen-agent-ports/tests/tool_approval_ports_smoke.rs`

Also update the current direct app call site in `crates/zen-agent-app/src/session_runtime.rs` to pass a temporary compatibility default:

```rust
sandbox_profile: SandboxProfile::no_external_access(),
```

This is only a compile-safe placeholder so Task 2 can commit green. Task 4 must replace that temporary default with policy-selected sandbox resolution.

**Step 7: 跑 domain / ports / existing executor tests**

Run: `cargo test -p zen-agent-domain --test policy_budget_sandbox_domain_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-ports --test policy_budget_sandbox_ports_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`  
Expected: PASS after adding `sandbox_profile` to test request context.

Run: `cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke`  
Expected: PASS after adding `sandbox_profile` to test request context.

Run: `cargo test -p zen-agent-adapters --test stub_tool_executor_smoke`  
Expected: PASS after adding `sandbox_profile` to test request context.

Run: `cargo test -p zen-agent-ports --test tool_approval_ports_smoke`  
Expected: PASS after adding `sandbox_profile` to test request context.

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`  
Expected: PASS with the temporary `NO_EXTERNAL_ACCESS` compatibility default in the direct executor call path.

**Step 8: Commit**

```bash
git add crates/zen-agent-domain/src/policy.rs crates/zen-agent-domain/src/budget.rs crates/zen-agent-domain/src/sandbox.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/policy_budget_sandbox_domain_smoke.rs crates/zen-agent-ports/src/policy.rs crates/zen-agent-ports/src/budget.rs crates/zen-agent-ports/src/sandbox.rs crates/zen-agent-ports/src/tool_executor.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/policy_budget_sandbox_ports_smoke.rs crates/zen-agent-ports/tests/tool_approval_ports_smoke.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/transcript_projection.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs
git commit -m "feat: add personal policy budget sandbox contracts"
```

### Task 3: 实现静态个人策略、SQLite budget ledger 和 sandbox catalog

**Files:**
- Create: `crates/zen-agent-adapters/src/policy/mod.rs`
- Create: `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`
- Create: `crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/budget_ledger.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Modify: `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_budget_ledger_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs`

**Step 1: 实现静态个人策略 evaluator**

Create `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{PolicyDecision, ToolPolicyRequest};
use zen_agent_ports::PolicyEvaluatorPort;

#[derive(Debug, Default, Clone)]
pub struct StaticPersonalPolicyEvaluator;

impl StaticPersonalPolicyEvaluator {
    pub fn for_p4_m4() -> Self {
        Self
    }
}

#[async_trait]
impl PolicyEvaluatorPort for StaticPersonalPolicyEvaluator {
    async fn evaluate_tool_request(&self, request: ToolPolicyRequest) -> Result<PolicyDecision> {
        let decision = match request.tool_name.as_str() {
            "native.echo" => PolicyDecision::allow(
                request.tool_name,
                "native high-frequency tool is allowlisted",
            ),
            "legacy.echo" | "echo" => PolicyDecision::require_approval(
                request.tool_name,
                "legacy compatibility tool requires explicit approval",
            ),
            other => PolicyDecision::deny(other, "tool is not allowlisted by personal policy"),
        };

        Ok(PolicyDecision {
            estimated_tool_units: request.estimated_tool_units,
            ..decision
        })
    }
}
```

This is intentionally static. Do not add config files, remote policy loading, dynamic rules, plugins, or enterprise ownership scopes in `P4-M4`.

**Step 2: 实现 sandbox profile catalog**

Create `crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs`:

```rust
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::SandboxProfile;
use zen_agent_ports::SandboxProfileCatalogPort;

#[derive(Debug, Default, Clone)]
pub struct StaticSandboxProfileCatalog;

impl StaticSandboxProfileCatalog {
    pub fn for_p4_m4() -> Self {
        Self
    }
}

#[async_trait]
impl SandboxProfileCatalogPort for StaticSandboxProfileCatalog {
    async fn get_sandbox_profile(&self, profile_name: &str) -> Result<SandboxProfile> {
        match profile_name {
            "NO_EXTERNAL_ACCESS" => Ok(SandboxProfile::no_external_access()),
            other => Err(anyhow!("unknown sandbox profile: {other}")),
        }
    }
}
```

**Step 3: 扩展 SQLite schema**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs`:

```sql
CREATE TABLE IF NOT EXISTS budget_charges (
    budget_charge_id TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    task_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    tool_units INTEGER NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_budget_charges_session_created
    ON budget_charges(session_id, created_at);

CREATE INDEX IF NOT EXISTS idx_budget_charges_workspace_created
    ON budget_charges(workspace_id, created_at);
```

Do not create budget windows, billing accounts, pricing tables, or quota history tables yet.

**Step 4: 实现 SQLite budget ledger**

Create `crates/zen-agent-adapters/src/sqlite/budget_ledger.rs` implementing `BudgetLedgerPort` for `SqliteRuntimeStateStore`.

Implementation requirements:

- `record_budget_charge()` inserts a single immutable charge row
- `get_budget_usage(BudgetUsageQuery::session(...))` sums `tool_units` by `session_id`
- workspace query can sum by `workspace_id`, but app runtime only needs session scope in `P4-M4`
- unsupported empty query returns an error
- `tool_units` must round-trip as `u32`

**Step 4.5: 更新 runtime event SQLite 解析**

Before Task 4 starts appending policy/budget/sandbox events, extend `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs` so `parse_event_kind()` understands:

- `PolicyDecisionRecorded`
- `SandboxProfileSelected`
- `BudgetCharged`

`crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs` should reopen the database and verify these event kinds round-trip through `append_event()` plus `list_session_events_after(...)`. Do not defer this to app runtime work; otherwise reopened sessions will fail on unknown event kinds after the first persisted tool decision flow.

**Step 5: Include sandbox profile in executor output**

Modify `NativeToolExecutor` output for `native.echo`:

```rust
"sandbox_profile": request.context.sandbox_profile.name,
```

Modify `LegacyToolCompatibilityExecutor` output similarly:

```rust
"sandbox_profile": request.context.sandbox_profile.name,
```

These output fields make sandbox selection observable in smoke tests without adding a new control-plane surface.

**Step 6: 跑 adapters tests**

Run: `cargo test -p zen-agent-adapters --test static_personal_policy_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test sqlite_budget_ledger_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test sandbox_profile_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`  
Expected: PASS with output containing `NO_EXTERNAL_ACCESS`.

Run: `cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke`  
Expected: PASS with output containing `NO_EXTERNAL_ACCESS`.

**Step 7: Commit**

```bash
git add crates/zen-agent-adapters/src/policy/mod.rs crates/zen-agent-adapters/src/policy/static_personal_policy.rs crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/budget_ledger.rs crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/src/tools/native_tool_executor.rs crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs crates/zen-agent-adapters/tests/sqlite_budget_ledger_smoke.rs crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs
git commit -m "feat: add personal policy adapters and budget ledger"
```

### Task 4: 接入 policy / budget / sandbox 到 app runtime

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Modify: `crates/zen-agent-app/tests/transcript_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 扩展 app service dependencies**

Add generic dependencies to `SessionRuntimeAppService`:

```rust
policy_evaluator: Y,
budget_ledger: Z,
sandbox_profile_catalog: Q,
session_tool_budget_limit: PersonalBudgetLimit,
```

Bounds:

```rust
Y: PolicyEvaluatorPort,
Z: BudgetLedgerPort,
Q: SandboxProfileCatalogPort,
```

Default builders in `crates/zen-agent-app/src/lib.rs` should use:

```rust
StaticPersonalPolicyEvaluator::for_p4_m4()
StaticSandboxProfileCatalog::for_p4_m4()
PersonalBudgetLimit::session_tool_units(16)
```

Add a test builder:

```rust
pub async fn build_sqlite_backed_app_service_with_session_tool_budget(
    max_tool_units: u32,
) -> Result<...>
```

**Step 2: Add budget usage app method**

Add a snapshot:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetUsageAppSnapshot {
    pub session_id: String,
    pub consumed_tool_units: u32,
    pub max_tool_units: u32,
}
```

Add method:

```rust
pub async fn get_session_budget_usage(&self, session_id: String) -> Result<BudgetUsageAppSnapshot>
```

This is app-level only. Do not add gRPC / CLI / TUI budget management surface in `P4-M4`.

**Step 3: Evaluate policy before registry lookup and ToolCallRecord creation**

Inside `execute_tool_prompt()` before `create_tool_call()`:

1. Build `ToolPolicyRequest` from workspace/session/task/tool.
2. Call `policy_evaluator.evaluate_tool_request(...)`.
3. Append `PolicyDecisionRecorded`.
4. If `Deny`, transition task to `FAILED`, persist no `ToolCallRecord`, return `policy denied tool: <tool>`.
5. If `Allow` or `RequireApproval`, then verify `tool_registry.get_tool(...)` resolves the requested tool or legacy alias.
6. If registry lookup fails after policy allow/approval, transition task to `FAILED`, persist no `ToolCallRecord`, return `registered policy allowed unsupported tool: <tool>`.
7. If `RequireApproval`, create an approval request and transition task to `WAITING_APPROVAL`, persist no `ToolCallRecord`, return `SubmitPromptResult` with approval fields.
8. If `Allow`, check budget and continue.

Persist the originally requested tool name on `ToolCallRecord`, even when the registry resolves an alias through `legacy.echo`. Registry lookup is for policy-approved resolution and executor selection; preserving the requested name keeps current `tool:echo` compatibility snapshots stable.

Approval `requested_action` must encode the pending tool request in a stable, parseable shape:

```rust
serde_json::json!({
    "kind": "policy_tool_approval",
    "tool_name": tool_prompt.requested_tool_name,
    "input_json": tool_prompt.input_json,
    "estimated_tool_units": decision.estimated_tool_units,
    "sandbox_profile_name": decision.sandbox_profile_name,
})
.to_string()
```

**Step 4: Enforce budget before tool execution**

Before `ToolCallRecord` creation for `Allow`:

1. Read usage with `BudgetUsageQuery::session(session_id)`.
2. Check `session_tool_budget_limit.allows(usage.consumed_tool_units, decision.estimated_tool_units)`.
3. If false, transition task to `FAILED`, append `PolicyDecisionRecorded` with budget reason or return `budget exceeded for session`.
4. If true, resolve sandbox profile and continue.

After successful tool execution, record budget charge:

```rust
BudgetChargeRecord {
    budget_charge_id: BudgetChargeId(Uuid::new_v4()),
    workspace_id: session.workspace_id.clone(),
    session_id: session.session_id.0.to_string(),
    task_id: completed_task.task_id.0.to_string(),
    tool_name: tool_call.tool_name.clone(),
    tool_units: decision.estimated_tool_units,
    created_at: OffsetDateTime::now_utc(),
}
```

Append `BudgetCharged` after the charge is persisted.

Do not charge budget for denied tools, rejected tools, or approval requests that are still pending.

**Step 5: Pass sandbox profile into ToolExecutionContext**

Resolve sandbox profile before calling executor:

```rust
let sandbox_profile = self
    .sandbox_profile_catalog
    .get_sandbox_profile(&decision.sandbox_profile_name)
    .await?;
```

Then pass it:

```rust
context: ToolExecutionContext {
    workspace_id: session.workspace_id.clone(),
    session_id: session.session_id.0.to_string(),
    task_id: waiting_task.task_id.0.to_string(),
    sandbox_profile,
}
```

Append `SandboxProfileSelected` before `ToolCallRequested`.

**Step 6: Resume tool execution after policy approval**

Modify `respond_approval()`:

1. If approved approval `requested_action` parses as `policy_tool_approval`, resume the original tool request.
2. Transition task `WAITING_APPROVAL -> Executing`.
3. Re-run budget check using current usage.
4. Resolve sandbox profile.
5. Execute the tool through the same helper used by direct allowed tools.
6. Persist `ToolCallRecord`, runtime events, budget charge, and completed task.
7. If approval is denied, keep existing `WAITING_APPROVAL -> CANCELED` behavior.

Do not make normal `approval:<text>` prompts execute tools. They should keep existing stub approval behavior.

**Step 7: Extract a helper to avoid duplicating tool execution**

Extract the existing success path into a helper similar to:

```rust
async fn execute_allowed_tool_request(
    &self,
    session: SessionRecord,
    task: TaskRecord,
    task_events: Vec<TaskEventRecord>,
    runtime_sequence_start: i64,
    tool_prompt: ParsedToolPrompt,
    policy_decision: PolicyDecision,
) -> Result<ToolExecutionAppOutcome>
```

The helper owns:

- registry verification for policy-approved tool names
- budget check
- sandbox profile resolution
- `ToolCallRecord` creation and updates
- `ToolCallRequested` / `ToolCallStarted` / `ToolCallCompleted`
- executor call
- budget charge
- assistant result event
- task completion

Keep registry absence separate from policy denial: unknown tools should usually be denied by policy first; a policy-allowed tool missing from the registry is a configuration error and should fail before approval or executor invocation.

**Step 8: Update runtime tests**

Strengthen the runtime assertions so `P4-M4` freezes observability, not just final task state:

- In `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`, assert the native allow path emits `PolicyDecisionRecorded -> SandboxProfileSelected -> ToolCallRequested -> ToolCallStarted -> ToolCallCompleted -> BudgetCharged -> AssistantTurnCompleted`.
- In the same file, assert the approval path emits `PolicyDecisionRecorded -> ApprovalRequired` before approval, then after `respond_approval()` emits `ApprovalResolved -> SandboxProfileSelected -> ToolCallRequested -> ToolCallStarted -> ToolCallCompleted -> BudgetCharged -> AssistantTurnCompleted`.
- In `crates/zen-agent-app/tests/transcript_smoke.rs`, verify `list_runtime_events_after(...)` includes the new policy/budget/sandbox event kinds while transcript projection still only surfaces user/assistant turns.
- In `bins/zen-agent-service/tests/grpc_smoke.rs`, update the tool event stream test so it covers the new event order instead of only `ToolCallRequested/Started/Completed`.

Run: `cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke`  
Expected: PASS.

Run: `cargo test -p zen-agent-app --test tool_registry_runtime_smoke`  
Expected: PASS after updating legacy tool expectations to require approval before execution.

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: PASS with existing `approval:*` behavior preserved.

Run: `cargo test -p zen-agent-app --test compression_recovery_smoke`  
Expected: PASS with tool turns still visible through transcript/projection.

Run: `cargo test -p zen-agent-app --test transcript_smoke`  
Expected: PASS with new runtime event kinds visible through event listing and ignored by transcript projection.

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_submit_prompt_streams_tool_activity_for_tool_prompt -- --exact`  
Expected: PASS with policy/budget/sandbox plus tool lifecycle events in order.

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_legacy_tool_requires_policy_approval_then_executes_after_approval -- --exact`  
Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs crates/zen-agent-app/tests/transcript_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: enforce personal policy budget and sandbox for tools"
```

### Task 5: 冻结 P4-M4 phase marker 与 baseline 文档

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 把 service phase marker 从 `p4-m3` 升到 `p4-m4`**

Update `ServiceShellAppService::version()` and `session_shell()`:

```rust
phase: "p4-m4".to_owned()
```

Do not add budget/policy/sandbox management RPCs in this task. `P4-M4` freezes runtime contracts, not operator control surfaces.

**Step 2: Update outer smoke tests**

Update assertions in:

- `crates/zen-agent-app/tests/service_shell_smoke.rs`
- `bins/zen-agent-service/tests/grpc_smoke.rs`
- `bins/zen-agent-cli/tests/cli_smoke.rs`
- `bins/zen-agent-tui/tests/tui_smoke.rs`

Representative assertion:

```rust
assert_eq!(reply.phase, "p4-m4");
assert!(output.contains("p4-m4"));
```

Keep `supported_rpcs` stable unless an existing test needs the phase text only.

**Step 3: Create baseline document**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md`:

```markdown
# Zen Agent Policy Budget And Sandbox Contract Baseline

## 目的

冻结 `P4-M4` 已成立的 personal policy、budget 与 sandbox contract，使后续 `P4-M5` 可以在稳定的长期使用约束上做 Phase 4 收口。

## P4-M4 已成立范围

- tool execution 前置 policy evaluation
- native 高频工具 allowlist
- legacy compatibility tool approval policy
- unknown tool deny policy
- session-scoped deterministic tool-unit budget
- SQLite budget charge ledger
- `NO_EXTERNAL_ACCESS` sandbox profile
- approval 通过后恢复并执行原始 tool request

## 执行合同

- policy decision 必须发生在 `ToolCallRecord` 创建之前
- denied tool 不创建 `ToolCallRecord`
- require-approval tool 在审批通过前不执行 executor
- budget charge 只在 tool execution 成功后记录
- executor context 必须携带 sandbox profile
- `P4-M4` 不开放真实 shell/filesystem/network 工具

## 明确延后项

- policy config files / UI
- budget management RPC / CLI / TUI
- real filesystem / shell / network tools
- plugin marketplace / MCP / WASM / dynamic loading
- enterprise RBAC / tenant / organization policy
- distributed budget windows and billing semantics
```

**Step 4: Link plan and baseline from Phase 4 milestones**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md`, update `P4-M4` with:

- implementation plan link: `docs/plans/v0.1/2026-05-05-p4-m4-policy-budget-and-sandbox-contract-hardening-implementation-plan.md`
- baseline link: `docs/architecture/v0.1/2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md`
- acceptance evidence noting policy/budget/sandbox tests and approval/limit regressions

**Step 5: Link baseline from project roadmap**

In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`, under Phase 4 key milestone documents, add:

- `2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md`

**Step 6: Run outer tests**

Run: `cargo test -p zen-agent-app --test service_shell_smoke`  
Expected: PASS with `p4-m4`.

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_version_reports_workspace_version -- --exact`  
Expected: PASS with `p4-m4`.

Run: `cargo test -p zen-agent-cli --test cli_smoke status_command_reports_runtime_snapshot -- --exact`  
Expected: PASS with `p4-m4`.

Run: `cargo test -p zen-agent-tui --test tui_smoke status_screen_renders_control_plane_snapshot -- --exact`  
Expected: PASS with `p4-m4`.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p4 m4 policy budget sandbox baseline"
```

### Task 6: 跑统一回归并确认未提前混入 P5 / 企业级治理

**Files:**
- Modify: `docs/plans/v0.1/2026-05-05-p4-m4-policy-budget-and-sandbox-contract-hardening-implementation-plan.md`

**Step 1: 跑格式和编译检查**

Run:

```bash
cargo fmt --check
cargo check --workspace
```

Expected: PASS.

**Step 2: 跑定向回归**

Run:

```bash
cargo test -p zen-agent-domain --test policy_budget_sandbox_domain_smoke
cargo test -p zen-agent-ports --test policy_budget_sandbox_ports_smoke
cargo test -p zen-agent-adapters --test static_personal_policy_smoke
cargo test -p zen-agent-adapters --test sqlite_budget_ledger_smoke
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke
cargo test -p zen-agent-adapters --test sandbox_profile_smoke
cargo test -p zen-agent-adapters --test native_tool_executor_smoke
cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke
cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke
cargo test -p zen-agent-app --test tool_registry_runtime_smoke
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
cargo test -p zen-agent-app --test compression_recovery_smoke
cargo test -p zen-agent-app --test transcript_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```

Expected: PASS with allow / approval / deny / budget / sandbox paths covered.

**Step 3: 跑全量回归**

Run: `cargo test --workspace`  
Expected: PASS.

**Step 4: grep 自检没有提前混入后续阶段问题域**

Run:

```bash
rg -n "rbac|tenant|organization|billing|pricing|marketplace|plugin|mcp|wasm|dynamic loading|real shell|real filesystem|real network" crates bins
rg -n "TaskPolicyControl|BudgetControl|SandboxControl|PolicyManagement|BudgetManagement" crates bins
```

Expected:

- no enterprise RBAC / tenant / organization implementation
- no billing / pricing implementation
- no plugin / MCP / WASM / dynamic loading implementation
- no new policy/budget/sandbox management RPC surface
- no real shell/filesystem/network tool implementation

**Step 5: 回写计划文档中的实际差异**

If implementation differs, update this plan with actual file paths, helper names, test commands, and deferred items before final commit.

Examples of differences that must be recorded:

- app service helper names differ from `execute_allowed_tool_request`
- approved tool request payload shape differs from the recommended JSON
- budget limit default differs from `session_tool_units(16)`
- sandbox profile event shape changes
- SQLite table or index names differ

**Step 6: Commit**

```bash
git add docs/plans/v0.1/2026-05-05-p4-m4-policy-budget-and-sandbox-contract-hardening-implementation-plan.md
git commit -m "docs: finalize p4 m4 implementation plan"
```

## 完成定义

`P4-M4` 完成时，应同时满足：

- tool execution 前有正式 policy decision
- `native.echo` allowlisted 并可在 budget/sandbox 检查后执行
- `legacy.echo` / `echo` 需要 approval，审批通过后再执行原工具请求
- unknown tool 由 policy deny，且不创建 `ToolCallRecord`
- session-scoped deterministic budget 可以阻止超额工具执行
- successful tool execution 会记录 budget charge
- executor context 携带 `NO_EXTERNAL_ACCESS` sandbox profile
- policy / budget / sandbox runtime events 可通过既有 event stream 观察
- P4-M3 tool registry、P4-M2 compression/recovery、Phase 3 approval/task 回归不退化
- `p4-m4` phase marker、baseline 文档和回归证据齐备

## 明确不在本计划中实现

- policy config files / editable rules UI
- budget management gRPC / CLI / TUI surface
- real filesystem、shell、network、browser、git、package-manager tools
- plugin marketplace、dynamic loading、WASM、MCP server
- enterprise RBAC、tenant、organization policy、approval chain
- billing / pricing / cost accounting
- distributed budget windows、lease、priority、fairness scheduler
- full Hermes policy migration

## 实际落地差异

- `crates/zen-agent-app/src/session_runtime.rs` 最终使用了两个 helper：
  - `create_policy_tool_approval(...)`
  - `execute_allowed_tool_request(...)`
- policy approval 的 `requested_action` 实际保持了推荐的 JSON 结构：
  - `kind`
  - `tool_name`
  - `input_json`
  - `estimated_tool_units`
  - `sandbox_profile_name`
- 默认 session tool budget 实际按计划落为 `PersonalBudgetLimit::session_tool_units(16)`。
- sandbox profile runtime event 形状保持推荐字段：
  - `task_id`
  - `tool_name`
  - `sandbox_profile_name`
- SQLite budget ledger 实际表名为 `budget_charges`，索引名为 `idx_budget_charges_session_created`。
- `bins/zen-agent-service/src/grpc.rs` 在 `P4-M4` 没有新增 policy/budget/sandbox 管理面；phase marker 变化由 `ServiceShellAppService` 输出，gRPC 仅通过既有 version/session shell surface 暴露 `p4-m4`。
- `rg -n "rbac|tenant|organization|billing|pricing|marketplace|plugin|mcp|wasm|dynamic loading|real shell|real filesystem|real network" crates bins` 未返回匹配，确认未提前混入企业治理、计费、插件生态或真实外部工具实现。
- `rg -n "TaskPolicyControl|BudgetControl|SandboxControl|PolicyManagement|BudgetManagement" crates bins` 未返回匹配，确认未新增 policy/budget/sandbox 管理 RPC surface。
