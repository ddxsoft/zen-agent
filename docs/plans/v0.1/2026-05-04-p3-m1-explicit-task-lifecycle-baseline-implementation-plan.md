# P3-M1 Explicit Task Lifecycle Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在既有 `P2-M4` 单会话 runtime 之上，引入最小但正式的 task aggregate、task state machine、session -> task 关联与最小 task event log，使 `zen-agent-service` 开始从“会话驱动聊天 loop”演进为“service-owned task runtime”。

**Architecture:** `P3-M1` 不引入 `TaskControl` RPC、approval store、tool activity lane、background scheduler 或多任务控制台。当前 `SubmitPrompt` 继续同步返回 assistant reply，但在 service 内部必须先创建并推进一个持久化 task；`WaitingTool` / `WaitingApproval` 只在 domain state machine 中建立合法状态与占位 transition，不在本里程碑中实现完整工具/审批运行时。

**Tech Stack:** Rust workspace, tokio, tonic, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, cargo test

## 当前代码基线

截至当前仓库 `P2-M4` 已落地状态：

- `SessionRuntimeAppService` 仍以 session + runtime event 为核心，`SubmitPrompt` 直接完成单轮模型调用
- `SessionLifecycleState` 只有 `IDLE` / `INTERRUPTED`
- `runtime_events` 仍是 session-scoped event log，不存在 task-scoped event log
- `SessionControl` 已暴露 `StartSession`、`GetSession`、`SubmitPrompt`、transcript / stream / resume / interrupt
- `zen-agent-cli` 与 `zen-agent-tui` 仍只消费 session-oriented control-plane
- SQLite schema 只有 `sessions` 与 `runtime_events`

因此，`P3-M1` 的真实缺口不是多任务控制台，也不是后台 scheduler，而是：

1. 把 task 作为一等聚合引入 domain / ports / adapters
2. 让 `SubmitPrompt` 在内部创建并推进持久化 task
3. 让 session snapshot 能反映“最近一次由该 session 触发的 task”
4. 为后续 `P3-M2+` 保留 `WaitingTool` / `WaitingApproval` 状态位，但不实现对应运行时

## P3-M1 约束摘要

- task 必须是一等持久化对象，不能只藏在 session payload 中
- 本里程碑不实现 `TaskControl` RPC；`list/get/cancel/watch task` 留到 `P3-M4`
- 本里程碑不实现 approval request store、tool activity store、background job、scheduler
- `WaitingTool` / `WaitingApproval` 只建立 state machine 合同，不在 service 中真正进入这些状态
- 当前 `SubmitPrompt` 继续同步完成单轮模型调用，但其内部必须通过 task lifecycle 驱动
- thin clients 仍保持 thin，不新增本地 task runtime 真相源

## 推荐切片

推荐把 `P3-M1` 落成 6 个窄任务：

1. 先用失败测试冻结 task aggregate、session -> task 关联与最小外显 contract
2. 再补 domain / ports，把 task lifecycle 与 task event log 变成一等对象
3. 再让 SQLite adapter 支持 `tasks` / `task_events`
4. 再把 app service 改成“SubmitPrompt 内部驱动 inline task”
5. 最后才增量调整 proto / gRPC / thin-client phase smoke，不提前引入 `TaskControl`
6. 用文档和回归测试冻结 `P3-M1` 基线，为 `P3-M2` 的工具/审批状态机提供稳定输入

### Task 1: 冻结 P3-M1 task lifecycle baseline 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/task_runtime_smoke.rs`
- Create: `crates/zen-agent-domain/tests/task_domain_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 domain / app / proto / grpc 的失败测试**

Representative tests:

```rust
// crates/zen-agent-domain/tests/task_domain_smoke.rs
use zen_agent_domain::TaskLifecycleState;

#[test]
fn task_lifecycle_allows_minimal_phase3_happy_path() {
    assert!(TaskLifecycleState::Queued.can_transition_to(TaskLifecycleState::Planned));
    assert!(TaskLifecycleState::Planned.can_transition_to(TaskLifecycleState::Executing));
    assert!(TaskLifecycleState::Executing.can_transition_to(TaskLifecycleState::Completed));
    assert!(TaskLifecycleState::Executing.can_transition_to(TaskLifecycleState::WaitingTool));
    assert!(TaskLifecycleState::Executing.can_transition_to(TaskLifecycleState::WaitingApproval));
    assert!(!TaskLifecycleState::Queued.can_transition_to(TaskLifecycleState::Completed));
}
```

```rust
// crates/zen-agent-app/tests/task_runtime_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn submit_prompt_creates_completed_task_and_links_it_to_session() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let task_events = service.list_task_events(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert_eq!(session.latest_task_id.as_deref(), Some(reply.task_id.as_str()));
    assert_eq!(
        task_events.iter().map(|event| event.event_kind.as_str()).collect::<Vec<_>>(),
        vec!["TaskCreated", "TaskTransitioned", "TaskTransitioned", "TaskTransitioned"]
    );
    Ok(())
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
use zen_agent_proto::control::{GetSessionReply, SubmitPromptReply};

#[test]
fn proto_exposes_phase3_task_association_contract() {
    let submit = SubmitPromptReply {
        task_id: "task-1".to_owned(),
        task_lifecycle_state: "COMPLETED".to_owned(),
        ..Default::default()
    };
    let session = GetSessionReply {
        latest_task_id: "task-1".to_owned(),
        latest_task_lifecycle_state: "COMPLETED".to_owned(),
        ..Default::default()
    };

    assert_eq!(submit.task_lifecycle_state, "COMPLETED");
    assert_eq!(session.latest_task_id, "task-1");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m1-task-lifecycle");
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_submit_prompt_returns_completed_task_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
        })
        .await?
        .into_inner();
    let fetched = client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert!(!reply.task_id.is_empty());
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(fetched.latest_task_id, reply.task_id);
    assert_eq!(fetched.latest_task_lifecycle_state, "COMPLETED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/service_shell_smoke.rs
#[test]
fn service_shell_reports_phase3_task_lifecycle_baseline() {
    let service = ServiceShellAppService::for_phase2_ready();
    let version = service.version();
    let shell = service.session_shell();

    assert_eq!(version.phase, "p3-m1");
    assert_eq!(shell.phase, "p3-m1");
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-domain task_lifecycle_allows_minimal_phase3_happy_path -- --exact`  
Expected: FAIL because `TaskLifecycleState` does not yet exist.

Run: `cargo test -p zen-agent-app --test task_runtime_smoke`  
Expected: FAIL because app service does not expose task snapshots or task event log.

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_task_association_contract -- --exact`  
Expected: FAIL because `SubmitPromptReply` / `GetSessionReply` do not yet expose task association fields.

Run: `cargo test -p zen-agent-service grpc_submit_prompt_returns_completed_task_snapshot -- --exact`  
Expected: FAIL because gRPC replies do not yet expose task snapshot fields.

**Step 3: 记录 P3-M1 最小外显结果**

本任务结束前，测试中应当已经固定下面这些结果：

- `SubmitPrompt` 在 service 内部创建并完成一个持久化 task
- session snapshot 能反映最近一次 task 关联
- task lifecycle 的 happy-path 和 waiting-state 合法性已被 domain 合同冻结
- `TaskControl` 仍未出现；只有 session surface 增量承载最小 task association

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/task_runtime_smoke.rs crates/zen-agent-domain/tests/task_domain_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p3 m1 task lifecycle baseline contract"
```

### Task 2: 建立 task aggregate、task lifecycle 与 task event log 的 domain / ports 合同

**Files:**
- Create: `crates/zen-agent-domain/src/task.rs`
- Create: `crates/zen-agent-domain/src/task_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/task_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/src/task_store.rs`
- Create: `crates/zen-agent-ports/src/task_event_store.rs`
- Create: `crates/zen-agent-ports/tests/task_ports_smoke.rs`

**Step 1: 为 domain 增加最小 task lifecycle**

`P3-M1` 建议只新增 task 相关对象：

```rust
pub enum TaskLifecycleState {
    Queued,
    Planned,
    Executing,
    WaitingTool,
    WaitingApproval,
    Completed,
    Failed,
    Canceled,
}
```

并为其建立最小 transition contract：

```rust
impl TaskLifecycleState {
    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Queued, Self::Planned)
                | (Self::Queued, Self::Canceled)
                | (Self::Planned, Self::Executing)
                | (Self::Planned, Self::Canceled)
                | (Self::Planned, Self::Failed)
                | (Self::Executing, Self::WaitingTool)
                | (Self::Executing, Self::WaitingApproval)
                | (Self::Executing, Self::Completed)
                | (Self::Executing, Self::Failed)
                | (Self::Executing, Self::Canceled)
                | (Self::WaitingTool, Self::Executing)
                | (Self::WaitingTool, Self::Failed)
                | (Self::WaitingTool, Self::Canceled)
                | (Self::WaitingApproval, Self::Planned)
                | (Self::WaitingApproval, Self::Executing)
                | (Self::WaitingApproval, Self::Failed)
                | (Self::WaitingApproval, Self::Canceled)
        )
    }
}
```

`WaitingTool` / `WaitingApproval` 在本阶段只建立状态位和合法 transition，不要求实际进入这些状态。

**Step 2: 为 task aggregate 与 task event 增加最小结构**

建议新增：

```rust
pub struct TaskRecord {
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub input_text: String,
    pub lifecycle_state: TaskLifecycleState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
```

```rust
pub enum TaskEventKind {
    TaskCreated,
    TaskTransitioned,
}

pub struct TaskCreatedPayload {
    pub input_text: String,
}

pub struct TaskTransitionedPayload {
    pub from_state: String,
    pub to_state: String,
    pub reason: String,
}
```

这里使用 `TaskTransitioned` 而不是一次性引入 `TaskPlanned` / `TaskExecuting` / `TaskCompleted` 多种 event kind，能以更小 event log 冻结 lifecycle facts。

**Step 3: 为 ports 增加 task store / task event store**

Add to `crates/zen-agent-ports/src/task_store.rs`:

```rust
#[async_trait]
pub trait TaskStorePort: Send + Sync {
    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord>;
    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>>;
    async fn update_task(&self, task: TaskRecord) -> Result<TaskRecord>;
    async fn list_session_tasks(&self, session_id: &SessionId) -> Result<Vec<TaskRecord>>;
    async fn get_latest_task_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<TaskRecord>>;
}
```

Add to `crates/zen-agent-ports/src/task_event_store.rs`:

```rust
#[async_trait]
pub trait TaskEventStorePort: Send + Sync {
    async fn append_task_event(&self, event: TaskEventRecord) -> Result<TaskEventRecord>;
    async fn list_task_events(&self, task_id: &TaskId) -> Result<Vec<TaskEventRecord>>;
}
```

`P3-M1` 不需要 `list_task_events_after()`；task event streaming 留到 `P3-M4`。

**Step 4: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain task_lifecycle_allows_minimal_phase3_happy_path -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-ports task_ports_smoke -- --exact`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p3 m1 task lifecycle domain and ports"
```

### Task 3: 在 SQLite adapter 中实现 tasks / task_events 持久化

**Files:**
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/task_store.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/task_event_store.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_task_runtime_smoke.rs`

**Step 1: 先写 adapter 的失败测试**

Representative test:

```rust
#[tokio::test]
async fn sqlite_store_persists_task_and_task_events_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("task_runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let task = make_queued_task();
    first.create_task(task.clone()).await?;
    first.append_task_event(make_task_created_event(&task, 1)).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_task(&task.task_id).await?;
    let events = reopened.list_task_events(&task.task_id).await?;

    assert!(loaded.is_some());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, TaskEventKind::TaskCreated);
    Ok(())
}
```

**Step 2: 扩展 SQLite schema**

Add to `schema.rs`:

```sql
CREATE TABLE IF NOT EXISTS tasks (
    task_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    input_text TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(session_id) REFERENCES sessions(session_id)
);
```

```sql
CREATE TABLE IF NOT EXISTS task_events (
    event_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    sequence_no INTEGER NOT NULL,
    event_kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    FOREIGN KEY(task_id) REFERENCES tasks(task_id),
    UNIQUE(task_id, sequence_no)
);
```

并补索引：

- `idx_tasks_session_created`
- `idx_task_events_task_sequence`

**Step 3: 实现 task store / task event store**

Implementation requirements:

- `TaskStorePort` 与 `TaskEventStorePort` 都由 `SqliteRuntimeStateStore` 实现
- task lifecycle string 至少支持：
  `QUEUED`、`PLANNED`、`EXECUTING`、`WAITING_TOOL`、`WAITING_APPROVAL`、`COMPLETED`、`FAILED`、`CANCELED`
- `get_latest_task_for_session()` 以 `created_at DESC, task_id DESC` 或等价稳定排序读取最后一条 task

**Step 4: 运行 adapter smoke**

Run: `cargo test -p zen-agent-adapters sqlite_store_persists_task_and_task_events_across_reopen -- --exact`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters
git commit -m "feat: add sqlite task runtime stores"
```

### Task 4: 把 SubmitPrompt 改造成“inline task 驱动”的 app service

**Files:**
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Create: `crates/zen-agent-app/tests/task_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: 先让 app task smoke 处于失败状态**

Run: `cargo test -p zen-agent-app --test task_runtime_smoke`  
Expected: FAIL because app service does not yet create or expose persisted task snapshots.

**Step 2: 扩展 `SessionRuntimeAppService` 依赖与 snapshot**

建议把 app service 扩展为同时依赖：

- `SessionStorePort`
- `RuntimeEventStorePort`
- `TaskStorePort`
- `TaskEventStorePort`
- `ChatModelPort`

新增最小 snapshot：

```rust
pub struct TaskRuntimeSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub input_text: String,
    pub task_event_count: usize,
    pub last_event_type: Option<String>,
}
```

```rust
pub struct TaskEventDeltaSnapshot {
    pub sequence_no: i64,
    pub event_kind: String,
    pub payload_json: String,
    pub recorded_at: String,
}
```

并扩展：

- `SessionRuntimeSnapshot.latest_task_id: Option<String>`
- `SessionRuntimeSnapshot.latest_task_lifecycle_state: Option<String>`
- `SubmitPromptResult.task_id: String`
- `SubmitPromptResult.task_lifecycle_state: String`

**Step 3: 在 `submit_prompt()` 中引入 inline task lifecycle**

Recommended flow:

1. 校验 session 存在且未 interrupted
2. 创建 `TaskRecord { lifecycle_state = Queued }`
3. 追加 `TaskCreated`
4. transition `Queued -> Planned`，追加 `TaskTransitioned`
5. transition `Planned -> Executing`，追加 `TaskTransitioned`
6. 执行现有的 `UserPromptSubmitted` / model completion / `AssistantTurnCompleted`
7. 成功时 transition `Executing -> Completed`，追加 `TaskTransitioned`
8. 如果 model call 失败，则 transition `Executing -> Failed`，追加 `TaskTransitioned` 后再返回 error

Representative helper:

```rust
async fn transition_task(
    &self,
    task: TaskRecord,
    next: TaskLifecycleState,
    reason: &str,
    task_events: &mut Vec<TaskEventRecord>,
) -> Result<TaskRecord> {
    if !task.lifecycle_state.can_transition_to(next.clone()) {
        return Err(anyhow!("invalid task transition"));
    }
    let previous = task.lifecycle_state.as_str().to_owned();
    let mut updated = task;
    updated.lifecycle_state = next.clone();
    updated.updated_at = OffsetDateTime::now_utc();
    let updated = self.task_store.update_task(updated).await?;
    let event = self
        .task_event_store
        .append_task_event(TaskEventRecord {
            event_id: TaskEventId(Uuid::new_v4()),
            task_id: updated.task_id.clone(),
            sequence_no: task_events.len() as i64 + 1,
            event_kind: TaskEventKind::TaskTransitioned,
            payload_json: serde_json::to_string(&TaskTransitionedPayload {
                from_state: previous,
                to_state: next.as_str().to_owned(),
                reason: reason.to_owned(),
            })?,
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    task_events.push(event);
    Ok(updated)
}
```

**Step 4: 增加 app 查询接口，但不开放 TaskControl**

新增最小 app methods：

- `get_task(task_id)`
- `list_session_tasks(session_id)`
- `list_task_events(task_id)`

这只是 app / test foundation，不等于 `P3-M4` 的外部 task control-plane。

**Step 5: 让 service shell 反映 `P3-M1` readiness**

目标更新：

- `version().phase` 从 `p2-m4` 更新到 `p3-m1`
- `session_shell().phase` 从 `p2-m4` 更新到 `p3-m1`
- `supported_rpcs` 保持现有 session-oriented 列表，不新增 `TaskControl`

**Step 6: 运行 app 测试**

Run: `cargo test -p zen-agent-app --test task_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`  
Expected: PASS with task-backed submit path still preserving existing assistant reply semantics.

Run: `cargo test -p zen-agent-app service_shell_reports_phase3_task_lifecycle_baseline -- --exact`  
Expected: PASS

**Step 7: Commit**

```bash
git add crates/zen-agent-app
git commit -m "feat: back submit prompt with inline task lifecycle"
```

### Task 5: 在既有 SessionControl 上暴露最小 task association，而不是提前引入 TaskControl

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `GetSessionReply`:

```proto
string latest_task_id = 6;
string latest_task_lifecycle_state = 7;
```

Add to `SubmitPromptReply`:

```proto
string task_id = 7;
string task_lifecycle_state = 8;
```

并更新：

```rust
pub const PROTO_BOUNDARY_PHASE: &str = "p3-m1-task-lifecycle";
```

`P3-M1` 不新增 `TaskControl` service，不新增 `ListTasks` / `GetTask` / `CancelTask` / `WatchTaskEvents` RPC。

**Step 2: 在 gRPC handler 中接入 app task snapshot**

Implementation requirements:

- `SubmitPromptReply` 返回 `task_id` 与 `task_lifecycle_state`
- `GetSessionReply` 返回 `latest_task_id` 与 `latest_task_lifecycle_state`
- `StartSessionReply` shape 保持不变
- 既有 interrupt / resume / transcript / watch-session-events surface 不回退

**Step 3: 更新 phase smoke，但 thin-client 不新增 task commands**

`P3-M1` 只要求：

- CLI / TUI status smoke 改为断言 `phase: p3-m1`
- 不新增 task commands
- 不新增 task dashboard

这样能保持 `P3-M4` 之前 thin clients 仍然是 session-oriented shell。

**Step 4: 运行 proto / grpc / thin-client smoke**

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_task_association_contract -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_submit_prompt_returns_completed_task_snapshot -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: expose p3 m1 task association on session control"
```

### Task 6: 冻结 P3-M1 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P3-M1 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- task lifecycle 状态机
- session -> task 关联语义
- inline task-backed `SubmitPrompt` 语义
- task event log 语义
- 为什么 `WaitingTool` / `WaitingApproval` 只占位
- 为什么没有 `TaskControl`、approval store、tool activity store、scheduler
- 验收证据命令

Suggested sections:

```md
## What P3-M1 Establishes

- explicit task aggregate
- persisted task lifecycle state machine
- session-triggered task creation
- minimal task event log
```

```md
## Still Deferred

- tool activity lane
- approval request persistence
- background job runtime
- scheduler
- TaskControl RPC
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md` 的 `P3-M1` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p3-m1-explicit-task-lifecycle-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 3` 条目下补一条 `P3-M1` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test -p zen-agent-domain task_lifecycle_allows_minimal_phase3_happy_path -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test task_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "TaskLifecycleState|TaskCreated|TaskTransitioned|latest_task_id|task_lifecycle_state|inline task" bins crates docs/architecture`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越里程碑膨胀**

Run: `rg -n "ListTasks|GetTask|CancelTask|WatchTaskEvents|approval_requests|tool_calls|scheduler|background job" bins crates`  
Expected: only future-facing placeholders if any; no real `P3-M2+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p3 m1 explicit task lifecycle baseline"
```

## 交付定义

完成本计划后，`P3-M1` 应具备以下可验收结果：

- `zen-agent-service` 已能持久化 task aggregate 与 task event log
- `Queued -> Planned -> Executing -> WaitingTool -> WaitingApproval -> Completed/Failed/Canceled` 已作为 domain contract 成立
- `SubmitPrompt` 已变成“session 触发并同步推进一个 inline task”的 service-owned 行为
- session snapshot 已能反映最近一次 task 关联
- `TaskControl`、approval store、tool activity store、background scheduler 仍明确后置

## 非目标

- 不在本计划中实现 `TaskControl` RPC
- 不在本计划中实现 tool activity lane
- 不在本计划中实现 approval request persistence
- 不在本计划中实现 background job / scheduler
- 不在本计划中实现多任务控制台或 task list UI

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每一层都先写失败测试，再补最小实现
- 让 `SubmitPrompt` 继续同步返回，但内部必须通过 task lifecycle 驱动，而不是直接无 task 执行
- `WaitingTool` / `WaitingApproval` 只作为 domain contract 占位，不要在 `P3-M1` 强行实现对应 persistence 或 control-plane
- 保持 proto 扩展最小化，只暴露 session surface 上的 task association，不提前引入 `TaskControl`
- 如果后续继续做 `P3-M2`，应把本计划产出的 task aggregate、task event log 与 session -> task 关联视作稳定基础，而不是再回退成 session-only runtime
