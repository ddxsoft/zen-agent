# P3-M2 Tool Activity And Approval State Machine Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经落地的 `P3-M1` 显式 task lifecycle 基线之上，引入最小但正式的 tool activity lane、approval request persistence 和 approval response path，使 task 可以真实进入 `WaitingTool` / `WaitingApproval`，并在 interrupt / resume 后保持审批状态不丢失。

**Architecture:** 当前仓库的 `P3-M1` 已经具备 `TaskRecord`、`TaskEventRecord`、session -> task 关联、inline task-backed `SubmitPrompt` 和 `SessionControl` 上的最小 task association。`P3-M2` 不直接引入 `TaskControl`、background scheduler、真实 provider tool-calling 或 approval queue UI，而是在现有单轮同步 `SubmitPrompt` 路径上增加两条最小、可测试、可持久化的分支：`tool:*` prompt 走同步 tool activity lane，`approval:*` prompt 走持久化 approval waiting lane，并通过最小 `ApprovalControl.RespondApproval` 完成通过/拒绝路径。

**Tech Stack:** Rust workspace, tokio, tonic, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, cargo test

## 当前代码基线

截至当前仓库 `P3-M1` 已落地状态：

- `crates/zen-agent-domain` 已有 `TaskLifecycleState`，并允许 `Executing -> WaitingTool` 与 `Executing -> WaitingApproval`
- `crates/zen-agent-app/src/session_runtime.rs` 已在 `SubmitPrompt` 内创建 task、推进 `Queued -> Planned -> Executing -> Completed/Failed`
- `crates/zen-agent-adapters/src/sqlite/schema.rs` 只有 `sessions`、`runtime_events`、`tasks`、`task_events`
- `crates/zen-agent-ports` 只有 `SessionStorePort`、`RuntimeEventStorePort`、`TaskStorePort`、`TaskEventStorePort`、`ChatModelPort`
- `StubChatModel` 只会生成 deterministic final answer，不会返回 tool/approval 指令
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` 仍只有 `HealthControl`、`RuntimeControl`、`SessionControl`
- CLI/TUI 仍然只有 session-oriented surface，没有 task / approval 专用 UI

因此，`P3-M2` 的真实缺口不是多任务控制台，也不是后台 scheduler，而是：

1. 把 tool call 与 approval request 作为一等持久化对象引入 domain / ports / adapters
2. 让 `SubmitPrompt` 能真实进入并离开 `WaitingTool`
3. 让 `SubmitPrompt` 能创建持久化 approval request，并让 task 停在 `WaitingApproval`
4. 提供最小 approval response path，使通过/拒绝可以正式推进 task
5. 让现有 `interrupt / resume` 不会丢失 pending approval
6. 保持 `P3-M4` 之前不提前引入 `TaskControl`

## P3-M2 约束摘要

- tool call 必须是一等持久化对象，不能只记在 runtime event payload 中
- approval request 必须是一等持久化对象，不能只记在 task payload 中
- `P3-M2` 不实现 `TaskControl`、`ListTasks`、`GetTask`、`CancelTask`、`WatchTaskEvents`
- `P3-M2` 不实现 background job、scheduler、多任务 UI
- `P3-M2` 不实现真实 provider tool-calling；只用 deterministic stub route 冻结最小 runtime contract
- `P3-M2` 可以新增最小 `ApprovalControl.RespondApproval`，但不提前实现完整 approval queue API
- tool activity 的“可观察”优先通过持久化 store 和既有 `WatchSessionEvents` 达成，不强行提前引入 `WatchToolActivity`

## 推荐切片

推荐把 `P3-M2` 落成 6 个窄任务：

1. 先用失败测试冻结 tool activity 与 approval waiting 的最小外显 contract
2. 再补 domain / ports，把 tool call 与 approval request 变成一等对象
3. 再让 SQLite adapter 支持 `tool_calls` / `approval_requests`
4. 再把 app service 改成能同步推进 tool path，并持久化 approval waiting / response path
5. 最后再在 proto / gRPC 上增加最小 `ApprovalControl`，同时更新 phase smoke
6. 用文档和回归测试冻结 `P3-M2` 基线，为 `P3-M3` 的 background job / scheduler 提供稳定输入

### Task 1: 冻结 P3-M2 tool activity 与 approval waiting 的失败测试

**Files:**
- Create: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`
- Create: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 domain / app / proto / grpc 的失败测试**

Representative tests:

```rust
// crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs
use zen_agent_domain::{ApprovalRequestState, ToolCallLifecycleState};

#[test]
fn tool_and_approval_lifecycle_contracts_hold() {
    assert!(ToolCallLifecycleState::Requested.can_transition_to(ToolCallLifecycleState::Running));
    assert!(ToolCallLifecycleState::Running.can_transition_to(ToolCallLifecycleState::Succeeded));
    assert!(ToolCallLifecycleState::Running.can_transition_to(ToolCallLifecycleState::Failed));
    assert!(ApprovalRequestState::Pending.can_transition_to(ApprovalRequestState::Approved));
    assert!(ApprovalRequestState::Pending.can_transition_to(ApprovalRequestState::Denied));
    assert!(!ApprovalRequestState::Approved.can_transition_to(ApprovalRequestState::Pending));
}
```

```rust
// crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn tool_prompt_persists_tool_activity_and_completes_inline_task() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(started.session_id.clone(), "tool:echo hello world".to_owned())
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "echo");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    Ok(())
}

#[tokio::test]
async fn approval_prompt_persists_pending_request_and_waits_for_response() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(started.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let approval = service
        .get_approval_request(waiting.approval_request_id.clone().expect("approval id"))
        .await?
        .expect("approval should exist");

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(session.latest_task_lifecycle_state.as_deref(), Some("WAITING_APPROVAL"));
    assert_eq!(approval.approval_state, "PENDING");
    Ok(())
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
use zen_agent_proto::control::{RespondApprovalReply, SubmitPromptReply};

#[test]
fn proto_exposes_phase3_tool_activity_and_approval_contract() {
    let submit = SubmitPromptReply {
        approval_request_id: "approval-1".to_owned(),
        approval_request_state: "PENDING".to_owned(),
        task_lifecycle_state: "WAITING_APPROVAL".to_owned(),
        ..Default::default()
    };
    let approval = RespondApprovalReply {
        approval_request_id: "approval-1".to_owned(),
        approval_state: "APPROVED".to_owned(),
        task_lifecycle_state: "COMPLETED".to_owned(),
        ..Default::default()
    };

    assert_eq!(submit.approval_request_state, "PENDING");
    assert_eq!(approval.approval_state, "APPROVED");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m2-tool-approval");
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_respond_approval_completes_waiting_task() -> Result<()> {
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
            prompt_text: "approval:deploy prod".to_owned(),
        })
        .await?
        .into_inner();

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(!waiting.approval_request_id.is_empty());

    let resolved = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "approve".to_owned(),
            note: "ship it".to_owned(),
        })
        .await?
        .into_inner();

    assert_eq!(resolved.approval_state, "APPROVED");
    assert_eq!(resolved.task_lifecycle_state, "COMPLETED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-domain tool_and_approval_lifecycle_contracts_hold -- --exact`  
Expected: FAIL because `ToolCallLifecycleState` / `ApprovalRequestState` do not yet exist.

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: FAIL because app service does not yet expose tool call / approval request snapshots.

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_tool_activity_and_approval_contract -- --exact`  
Expected: FAIL because proto does not yet expose approval fields or `RespondApproval`.

Run: `cargo test -p zen-agent-service grpc_respond_approval_completes_waiting_task -- --exact`  
Expected: FAIL because gRPC does not yet expose `ApprovalControl`.

**Step 3: 记录 P3-M2 最小外显结果**

本任务结束前，测试中应当已经固定下面这些结果：

- `tool:echo ...` prompt 会留下可查询的 tool activity
- `approval:...` prompt 会停在 `WAITING_APPROVAL`
- approval request 是持久化对象，不是内存临时态
- 通过/拒绝 approval 可以正式推进 task
- `TaskControl` 仍未出现

**Step 4: Commit**

```bash
git add crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p3 m2 tool activity and approval contract"
```

### Task 2: 建立 tool call、approval request 与相关 runtime events 的 domain / ports 合同

**Files:**
- Create: `crates/zen-agent-domain/src/tool_call.rs`
- Create: `crates/zen-agent-domain/src/approval.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`
- Create: `crates/zen-agent-ports/src/tool_call_store.rs`
- Create: `crates/zen-agent-ports/src/approval_request_store.rs`
- Create: `crates/zen-agent-ports/src/tool_executor.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/tool_approval_ports_smoke.rs`

**Step 1: 为 domain 增加最小 tool call 与 approval request 状态机**

推荐新增：

```rust
pub enum ToolCallLifecycleState {
    Requested,
    Running,
    Succeeded,
    Failed,
    Denied,
}
```

```rust
pub enum ApprovalRequestState {
    Pending,
    Approved,
    Denied,
}
```

最小 transition contract：

```rust
impl ToolCallLifecycleState {
    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Requested, Self::Running)
                | (Self::Requested, Self::Denied)
                | (Self::Running, Self::Succeeded)
                | (Self::Running, Self::Failed)
        )
    }
}

impl ApprovalRequestState {
    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Pending, Self::Approved) | (Self::Pending, Self::Denied)
        )
    }
}
```

**Step 2: 为 tool call / approval request 增加最小聚合结构**

建议新增：

```rust
pub struct ToolCallRecord {
    pub tool_call_id: ToolCallId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub tool_name: String,
    pub input_json: String,
    pub lifecycle_state: ToolCallLifecycleState,
    pub output_json: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
```

```rust
pub struct ApprovalRequestRecord {
    pub approval_request_id: ApprovalRequestId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub requested_action: String,
    pub reason: String,
    pub approval_state: ApprovalRequestState,
    pub resolution_note: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
}
```

**Step 3: 扩展 runtime event kind，用于现有 `WatchSessionEvents` 观察工具与审批**

Add to `crates/zen-agent-domain/src/runtime_event.rs`:

```rust
pub enum RuntimeEventKind {
    SessionStarted,
    UserPromptSubmitted,
    AssistantTurnCompleted,
    SessionInterrupted,
    SessionResumed,
    ToolCallRequested,
    ToolCallStarted,
    ToolCallCompleted,
    ApprovalRequired,
    ApprovalResolved,
}
```

推荐 payload：

```rust
pub struct ToolCallRequestedPayload {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
}

pub struct ToolCallCompletedPayload {
    pub tool_call_id: String,
    pub outcome: String,
    pub output_json: String,
}

pub struct ApprovalRequiredPayload {
    pub approval_request_id: String,
    pub task_id: String,
    pub requested_action: String,
    pub reason: String,
}

pub struct ApprovalResolvedPayload {
    pub approval_request_id: String,
    pub decision: String,
    pub note: String,
}
```

**Step 4: 为 ports 增加 tool call store、approval request store 与 stub tool executor seam**

Add to `crates/zen-agent-ports/src/tool_call_store.rs`:

```rust
#[async_trait]
pub trait ToolCallStorePort: Send + Sync {
    async fn create_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord>;
    async fn get_tool_call(&self, tool_call_id: &ToolCallId) -> Result<Option<ToolCallRecord>>;
    async fn update_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord>;
    async fn list_task_tool_calls(&self, task_id: &TaskId) -> Result<Vec<ToolCallRecord>>;
}
```

Add to `crates/zen-agent-ports/src/approval_request_store.rs`:

```rust
#[async_trait]
pub trait ApprovalRequestStorePort: Send + Sync {
    async fn create_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord>;
    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>>;
    async fn update_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord>;
    async fn get_latest_approval_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>>;
}
```

Add to `crates/zen-agent-ports/src/tool_executor.rs`:

```rust
pub struct ToolExecutionRequest {
    pub tool_name: String,
    pub input_json: String,
}

pub struct ToolExecutionResult {
    pub output_json: String,
}

#[async_trait]
pub trait ToolExecutorPort: Send + Sync {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult>;
}
```

这里不新增 `ToolPlannerPort`。当前 repo 的 `P3-M1` app service 仍只有同步 `SubmitPrompt` 和 `StubChatModel`，因此 `P3-M2` 建议先用 deterministic prompt prefixes 冻结 runtime seam：

- `tool:echo hello world`
- `approval:deploy prod`

真实 provider tool-calling 留到后续阶段。

**Step 5: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain tool_and_approval_lifecycle_contracts_hold -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-ports tool_and_approval_ports_smoke -- --exact`  
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p3 m2 tool and approval domain contracts"
```

### Task 3: 在 SQLite adapter 中实现 `tool_calls` / `approval_requests` 持久化与 stub tool executor

**Files:**
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/tool_call_store.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/approval_request_store.rs`
- Create: `crates/zen-agent-adapters/src/tools/mod.rs`
- Create: `crates/zen-agent-adapters/src/tools/stub_tool_executor.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs`

**Step 1: 先写 adapter 的失败测试**

Representative test:

```rust
#[tokio::test]
async fn sqlite_store_persists_tool_calls_and_approval_requests_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("tool-approval-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_waiting_approval_task(session.session_id.clone());
    let tool_call = make_requested_tool_call(&task);
    let approval = make_pending_approval_request(&task);

    first.create_session(session.clone()).await?;
    first.create_task(task.clone()).await?;
    first.create_tool_call(tool_call.clone()).await?;
    first.create_approval_request(approval.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let tool_calls = reopened.list_task_tool_calls(&task.task_id).await?;
    let loaded_approval = reopened.get_approval_request(&approval.approval_request_id).await?;

    assert_eq!(tool_calls.len(), 1);
    assert!(loaded_approval.is_some());
    assert_eq!(loaded_approval.unwrap().approval_state, ApprovalRequestState::Pending);
    Ok(())
}
```

**Step 2: 扩展 SQLite schema**

Add to `schema.rs`:

```sql
CREATE TABLE IF NOT EXISTS tool_calls (
    tool_call_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    input_json TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    output_json TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(task_id) REFERENCES tasks(task_id),
    FOREIGN KEY(session_id) REFERENCES sessions(session_id)
);
```

```sql
CREATE TABLE IF NOT EXISTS approval_requests (
    approval_request_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    requested_action TEXT NOT NULL,
    reason TEXT NOT NULL,
    approval_state TEXT NOT NULL,
    resolution_note TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    resolved_at TEXT,
    FOREIGN KEY(task_id) REFERENCES tasks(task_id),
    FOREIGN KEY(session_id) REFERENCES sessions(session_id)
);
```

并补索引：

- `idx_tool_calls_task_created`
- `idx_approval_requests_session_created`

**Step 3: 实现 tool call store / approval request store**

Implementation requirements:

- `SqliteRuntimeStateStore` 同时实现 `ToolCallStorePort` 与 `ApprovalRequestStorePort`
- tool call lifecycle string 至少支持：
  `REQUESTED`、`RUNNING`、`SUCCEEDED`、`FAILED`、`DENIED`
- approval state string 至少支持：
  `PENDING`、`APPROVED`、`DENIED`
- `get_latest_approval_for_session()` 以 `created_at DESC, approval_request_id DESC` 读取最后一条 approval

**Step 4: 增加 stub tool executor**

为了把范围锁死，建议 `StubToolExecutor` 只支持一个 deterministic tool：

```rust
// tool:echo hello world
ToolExecutionResult {
    output_json: r#"{"echoed_text":"hello world"}"#.to_owned(),
}
```

对未知 tool 返回 error，用于 `FAILED` path 测试。

**Step 5: 运行 adapter smoke**

Run: `cargo test -p zen-agent-adapters sqlite_store_persists_tool_calls_and_approval_requests_across_reopen -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-adapters stub_tool_executor_returns_deterministic_echo_output -- --exact`  
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters
git commit -m "feat: add sqlite tool activity and approval stores"
```

### Task 4: 把 `SubmitPrompt` 改造成支持 tool activity 与 approval waiting 的 app runtime

**Files:**
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Create: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: 先让 app tool / approval smoke 处于失败状态**

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: FAIL because app service does not yet expose tool call / approval snapshots or response path.

**Step 2: 扩展 `SessionRuntimeAppService` 依赖与 snapshot**

建议把 app service 扩展为同时依赖：

- `SessionStorePort`
- `RuntimeEventStorePort`
- `TaskStorePort`
- `TaskEventStorePort`
- `ToolCallStorePort`
- `ApprovalRequestStorePort`
- `ToolExecutorPort`
- `ChatModelPort`

新增最小 snapshot：

```rust
pub struct ToolCallSnapshot {
    pub tool_call_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub lifecycle_state: String,
    pub output_json: Option<String>,
}
```

```rust
pub struct ApprovalRequestSnapshot {
    pub approval_request_id: String,
    pub task_id: String,
    pub approval_state: String,
    pub requested_action: String,
    pub reason: String,
    pub resolution_note: Option<String>,
}
```

并扩展：

- `SessionRuntimeSnapshot.latest_approval_request_id: Option<String>`
- `SessionRuntimeSnapshot.latest_approval_request_state: Option<String>`
- `SubmitPromptResult.approval_request_id: Option<String>`
- `SubmitPromptResult.approval_request_state: Option<String>`
- `SubmitPromptResult.task_lifecycle_state` 允许为 `WAITING_APPROVAL`

**Step 3: 在 `submit_prompt()` 中增加 deterministic route**

推荐只增加两个前缀：

- `tool:echo ...`
- `approval:...`

其余 prompt 保持 `P3-M1` 的 chat-only path。

Recommended flow for `tool:echo hello world`:

1. 创建 task 并推进到 `Executing`
2. 创建 `ToolCallRecord { lifecycle_state = Requested }`
3. task `Executing -> WaitingTool`
4. append runtime event `ToolCallRequested`
5. tool call `Requested -> Running`
6. append runtime event `ToolCallStarted`
7. 调用 `StubToolExecutor`
8. tool call `Running -> Succeeded`
9. append runtime event `ToolCallCompleted`
10. task `WaitingTool -> Executing`
11. 追加 `AssistantTurnCompleted`，assistant text 可固定为 `stub-tool: echoed hello world`
12. task `Executing -> Completed`

Recommended flow for `approval:deploy prod`:

1. 创建 task 并推进到 `Executing`
2. 创建 `ApprovalRequestRecord { approval_state = Pending }`
3. task `Executing -> WaitingApproval`
4. append runtime event `ApprovalRequired`
5. 直接返回 `SubmitPromptResult`，其中：
   - `assistant_text = ""`
   - `task_lifecycle_state = "WAITING_APPROVAL"`
   - `approval_request_id = Some(...)`
   - `approval_request_state = Some("PENDING")`

**Step 4: 新增 approval response path**

新增最小 app methods：

- `get_approval_request(approval_request_id)`
- `list_task_tool_calls(task_id)`
- `respond_approval(approval_request_id, decision, note)`

Recommended `respond_approval()` behavior:

- decision = `approve`
  - approval `Pending -> Approved`
  - append `ApprovalResolved`
  - task `WaitingApproval -> Planned -> Executing -> Completed`
  - append `AssistantTurnCompleted` with deterministic completion text，例如：
    `stub-approval-approved: deploy prod`

- decision = `deny`
  - approval `Pending -> Denied`
  - append `ApprovalResolved`
  - task `WaitingApproval -> Canceled`
  - 不要求追加 assistant turn

**Step 5: 冻结 interrupt / resume 与 waiting approval 的交互**

本阶段不要修改 `SessionLifecycleState`，保持它仍然只有 `IDLE` / `INTERRUPTED`。

要固定的合同是：

- waiting approval session 仍然可以被 interrupt
- interrupt / resume 不改变 approval pending state
- resume 后仍可继续调用 `respond_approval()`

**Step 6: 运行 app 测试**

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`  
Expected: PASS with chat-only path still preserving existing semantics.

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: PASS with waiting approval persistence covered.

Run: `cargo test -p zen-agent-app service_shell_reports_phase3_tool_activity_and_approval_baseline -- --exact`  
Expected: PASS

**Step 7: Commit**

```bash
git add crates/zen-agent-app
git commit -m "feat: add inline tool activity and approval waiting runtime"
```

### Task 5: 在 gRPC 上暴露最小 approval response path，而不是提前引入 `TaskControl`

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `SubmitPromptReply`:

```proto
string approval_request_id = 9;
string approval_request_state = 10;
```

Add to `GetSessionReply`:

```proto
string latest_approval_request_id = 8;
string latest_approval_request_state = 9;
```

Add minimal approval RPC:

```proto
message RespondApprovalRequest {
  string approval_request_id = 1;
  string decision = 2;
  string note = 3;
}

message RespondApprovalReply {
  string approval_request_id = 1;
  string approval_state = 2;
  string task_id = 3;
  string task_lifecycle_state = 4;
}

service ApprovalControl {
  rpc RespondApproval(RespondApprovalRequest) returns (RespondApprovalReply);
}
```

并更新：

```rust
pub const PROTO_BOUNDARY_PHASE: &str = "p3-m2-tool-approval";
```

`P3-M2` 不新增 `TaskControl`，也不新增 `ListPendingApprovals`。

**Step 2: 在 gRPC handler 中接入 app approval response path**

Implementation requirements:

- `SubmitPromptReply` 在 waiting approval path 返回 `approval_request_id` / `approval_request_state`
- `GetSessionReply` 返回 `latest_approval_request_id` / `latest_approval_request_state`
- 新增 `ApprovalControl.RespondApproval`
- 既有 `WatchSessionEvents` 可以看到 `ToolCallRequested`、`ToolCallStarted`、`ToolCallCompleted`、`ApprovalRequired`、`ApprovalResolved`

**Step 3: 更新 phase smoke，但 thin-client 不新增 approval UI**

`P3-M2` 只要求：

- CLI / TUI status smoke 改为断言 `phase: p3-m2`
- 不新增 approval queue UI
- 不新增 task dashboard

这样能保持 `P3-M4` 之前 thin clients 仍然是 session-oriented shell。

**Step 4: 运行 proto / grpc / thin-client smoke**

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_tool_activity_and_approval_contract -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_respond_approval_completes_waiting_task -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_submit_prompt_streams_tool_activity_for_tool_prompt -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: expose p3 m2 approval response control-plane"
```

### Task 6: 冻结 P3-M2 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P3-M2 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- tool activity lane 的最小定义
- approval request persistence 语义
- `WaitingTool` / `WaitingApproval` 的 service-owned runtime 语义
- deterministic prompt routes 的范围说明
- 为什么只新增 `RespondApproval`，而不是完整 `ApprovalControl` / `TaskControl`
- 验收证据命令

Suggested sections:

```md
## What P3-M2 Establishes

- persisted tool activity records
- persisted approval request records
- waiting-tool and waiting-approval runtime transitions
- approval response path
```

```md
## Still Deferred

- TaskControl RPC
- approval queue UI
- watch-task-events
- background scheduler
- real provider tool-calling
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md` 的 `P3-M2` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p3-m2-tool-activity-and-approval-state-machine-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 3` 条目下补一条 `P3-M2` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test -p zen-agent-domain tool_and_approval_lifecycle_contracts_hold -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "ToolCall|ApprovalRequest|ApprovalRequired|ApprovalResolved|WaitingTool|WaitingApproval|RespondApproval" bins crates docs/architecture`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越里程碑膨胀**

Run: `rg -n "TaskControl|ListTasks|GetTask|CancelTask|WatchTaskEvents|scheduler|background job|approval queue ui|multi-task dashboard" bins crates`  
Expected: no real `P3-M3+` / `P3-M4+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p3 m2 tool activity and approval baseline"
```

## 交付定义

完成本计划后，`P3-M2` 应具备以下可验收结果：

- `zen-agent-service` 已能持久化 tool call 与 approval request
- task 已能真实进入并离开 `WaitingTool`
- `approval:...` prompt 已能让 task 停在 `WaitingApproval`
- `RespondApproval` 已能把 waiting approval task 推进到 `Completed` 或 `Canceled`
- interrupt / resume 不会丢失 pending approval
- tool activity 已能通过持久化 records 与既有 `WatchSessionEvents` 被观察

## 非目标

- 不在本计划中实现 `TaskControl`
- 不在本计划中实现 `ListPendingApprovals`
- 不在本计划中实现 approval queue UI
- 不在本计划中实现 background job / scheduler
- 不在本计划中实现真实 provider tool-calling
- 不在本计划中实现多任务控制台或 task list UI

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每一层都先写失败测试，再补最小实现
- 保持 `SubmitPrompt` 的 chat-only path 不回退，同时为 `tool:*` / `approval:*` 增加 deterministic baseline path
- 优先通过持久化 aggregate 与既有 `WatchSessionEvents` 冻结 observability，不要在 `P3-M2` 强行实现完整 task/tool stream 面
- 如果后续继续做 `P3-M3`，应把本计划产出的 tool call、approval request、waiting-state runtime 与 approval response path 视作稳定基础，而不是再回退成 session-only runtime
