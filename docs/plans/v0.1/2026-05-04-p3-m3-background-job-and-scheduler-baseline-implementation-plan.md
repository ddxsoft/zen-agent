# P3-M3 Background Job And Scheduler Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经落地的 `P3-M2` task/tool/approval runtime 基线之上，引入最小但正式的 background job persistence 与 service-owned scheduler tick，使 task 可以脱离前端请求生命周期，在后端独立排队、启动、完成，并在前端断开后继续推进。

**Architecture:** 当前仓库的 `P3-M2` 已具备显式 task lifecycle、tool call persistence、approval request persistence、`RespondApproval` 和 `WatchSessionEvents`。`P3-M3` 不直接引入 `TaskControl`、多任务控制台、approval queue UI 或完整 cron 系统，而是在现有 `SubmitPrompt` 上新增一个 deterministic `background:echo ...` route：提交时只注册 persisted background job 并返回，真正执行由 `zen-agent-service` 内部的 scheduler loop 周期性调用 app service `run_due_background_jobs_once()` 完成。可观察性继续优先复用 persisted records 与既有 `WatchSessionEvents`。

**Tech Stack:** Rust workspace, tokio, tonic, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, cargo test

## 当前代码基线

截至当前仓库 `P3-M2` 已落地状态：

- `crates/zen-agent-domain` 已有 `TaskRecord`、`ToolCallRecord`、`ApprovalRequestRecord`
- task 已能真实进入 `WAITING_TOOL` 与 `WAITING_APPROVAL`
- `crates/zen-agent-app/src/session_runtime.rs` 仍然只有同步 `submit_prompt()` 主路径
- `tool:*` prompt 会在一次 `SubmitPrompt` 调用内同步完成
- `approval:*` prompt 会创建 pending approval，并停在 `WAITING_APPROVAL`
- `crates/zen-agent-adapters/src/sqlite/schema.rs` 只有 `sessions`、`runtime_events`、`tasks`、`task_events`、`tool_calls`、`approval_requests`
- `bins/zen-agent-service` 当前还没有 scheduler task、后台 runner loop 或 background job store
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` 只有 `HealthControl`、`RuntimeControl`、`SessionControl`、最小 `ApprovalControl`

因此，`P3-M3` 的真实缺口不是 task control-plane，也不是 UI，而是：

1. 把 background job 作为一等持久化对象引入 domain / ports / adapters
2. 让 `SubmitPrompt` 能注册“后端稍后执行”的 task，而不是只能同步完成
3. 提供 app-level scheduler seam，使 service 能主动推进 due jobs
4. 让 `zen-agent-service` 在无前端持续连接的情况下定期推进 due jobs
5. 保持既有 `WatchSessionEvents` 能观察 background scheduling / start / completion
6. 保持 `P3-M4` 之前不提前引入 `TaskControl`

## P3-M3 约束摘要

- background job 必须是一等持久化对象，不能只藏在 runtime event payload 中
- scheduler tick 必须由 service 持有，不允许由 CLI/TUI 轮询驱动
- `P3-M3` 不实现 `TaskControl`、`ListTasks`、`GetTask`、`CancelTask`、`WatchTaskEvents`
- `P3-M3` 不实现 approval queue UI、multi-task dashboard 或 task timeline UI
- `P3-M3` 不实现 cron expression parser、recurring jobs 或 distributed scheduler lease
- `P3-M3` 只冻结 one-shot deferred work baseline；完整 cron / recurring policy 后置
- `P3-M3` 可以扩展 `SubmitPromptReply` / `GetSessionReply` 暴露 background job snapshot，但不新增完整 `BackgroundJobControl`
- background job 的“可观察”优先通过 persisted store 与既有 `WatchSessionEvents` 达成，不强行提前引入 `WatchBackgroundJobs`

## 推荐切片

推荐把 `P3-M3` 落成 6 个窄任务：

1. 先用失败测试冻结 background job 与 scheduler baseline 的最小外显 contract
2. 再补 domain / ports，把 background job 变成正式聚合
3. 再让 SQLite adapter 支持 `background_jobs`
4. 再把 app service 改成支持 background prompt registration 与 `run_due_background_jobs_once()`
5. 最后在 `zen-agent-service` 上接入 service-owned scheduler loop，并把 proto / gRPC surface 只做最小扩展
6. 用文档和回归测试冻结 `P3-M3` 基线，为 `P3-M4` 的 task control 和多任务观察提供稳定输入

### Task 1: 冻结 P3-M3 background job 与 scheduler 的失败测试

**Files:**
- Create: `crates/zen-agent-domain/tests/background_job_domain_smoke.rs`
- Create: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 domain / app / proto / grpc 的失败测试**

Representative tests:

```rust
// crates/zen-agent-domain/tests/background_job_domain_smoke.rs
use zen_agent_domain::BackgroundJobLifecycleState;

#[test]
fn background_job_lifecycle_contracts_hold() {
    assert!(BackgroundJobLifecycleState::Pending.can_transition_to(
        BackgroundJobLifecycleState::Running,
    ));
    assert!(BackgroundJobLifecycleState::Running.can_transition_to(
        BackgroundJobLifecycleState::Succeeded,
    ));
    assert!(BackgroundJobLifecycleState::Running.can_transition_to(
        BackgroundJobLifecycleState::Failed,
    ));
    assert!(!BackgroundJobLifecycleState::Succeeded.can_transition_to(
        BackgroundJobLifecycleState::Pending,
    ));
}
```

```rust
// crates/zen-agent-app/tests/background_job_runtime_smoke.rs
use anyhow::Result;
use time::OffsetDateTime;

#[tokio::test]
async fn background_prompt_registers_pending_job_without_inline_completion() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let jobs = service.list_task_background_jobs(reply.task_id.clone()).await?;

    assert_eq!(reply.assistant_text, "");
    assert_eq!(reply.task_lifecycle_state, "PLANNED");
    assert_eq!(task.lifecycle_state, "PLANNED");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].lifecycle_state, "PENDING");
    Ok(())
}

#[tokio::test]
async fn scheduler_tick_completes_due_background_job() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo hello world".to_owned(),
        )
        .await?;

    let ran = service.run_due_background_jobs_once(OffsetDateTime::now_utc()).await?;
    let task = service
        .get_task(reply.task_id.clone())
        .await?
        .expect("task should exist");
    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(ran.executed_job_count, 1);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert!(transcript.items.iter().any(|item| item.text == "stub-background: echoed hello world"));
    Ok(())
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
use zen_agent_proto::control::{GetSessionReply, SubmitPromptReply};

#[test]
fn proto_exposes_phase3_background_job_contract() {
    let submit = SubmitPromptReply {
        background_job_id: "job-1".to_owned(),
        background_job_state: "PENDING".to_owned(),
        task_lifecycle_state: "PLANNED".to_owned(),
        ..Default::default()
    };
    let session = GetSessionReply {
        latest_background_job_id: "job-1".to_owned(),
        latest_background_job_state: "SUCCEEDED".to_owned(),
        ..Default::default()
    };

    assert_eq!(submit.background_job_state, "PENDING");
    assert_eq!(session.latest_background_job_state, "SUCCEEDED");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m3-background-jobs");
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_background_prompt_completes_after_scheduler_tick_without_client_connection() -> Result<()> {
    use tokio::time::{sleep, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let submitted = client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "background:echo hello world".to_owned(),
        })
        .await?
        .into_inner();

    assert_eq!(submitted.task_lifecycle_state, "PLANNED");
    assert!(!submitted.background_job_id.is_empty());

    drop(client);
    sleep(Duration::from_millis(400)).await;

    let mut observer = SessionControlClient::connect(endpoint.clone()).await?;
    let fetched = observer
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(fetched.latest_task_lifecycle_state, "COMPLETED");
    assert_eq!(fetched.latest_background_job_state, "SUCCEEDED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-domain background_job_lifecycle_contracts_hold -- --exact`  
Expected: FAIL because `BackgroundJobLifecycleState` does not yet exist.

Run: `cargo test -p zen-agent-app --test background_job_runtime_smoke`  
Expected: FAIL because app service does not yet expose background job snapshots or scheduler tick seam.

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_background_job_contract -- --exact`  
Expected: FAIL because proto does not yet expose background job fields or `p3-m3` phase boundary.

Run: `cargo test -p zen-agent-service grpc_background_prompt_completes_after_scheduler_tick_without_client_connection -- --exact`  
Expected: FAIL because service does not yet have a scheduler loop.

**Step 3: 记录 P3-M3 最小外显结果**

本任务结束前，测试中应当已经固定下面这些结果：

- `background:echo ...` prompt 会注册 persisted background job
- `SubmitPrompt` 不再同步完成 background task
- service-owned scheduler tick 可以稍后推进 task 到 `COMPLETED`
- 前端断开不影响 job 存活
- `TaskControl` 仍未出现

**Step 4: Commit**

```bash
git add crates/zen-agent-domain/tests/background_job_domain_smoke.rs crates/zen-agent-app/tests/background_job_runtime_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs crates/zen-agent-app/tests/resume_interrupt_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p3 m3 background job scheduler contract"
```

### Task 2: 建立 background job 与 scheduler observability 的 domain / ports 合同

**Files:**
- Create: `crates/zen-agent-domain/src/background_job.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/background_job_domain_smoke.rs`
- Create: `crates/zen-agent-ports/src/background_job_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/background_job_ports_smoke.rs`

**Step 1: 为 domain 增加最小 background job 状态机**

推荐新增：

```rust
pub enum BackgroundJobLifecycleState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Canceled,
}
```

最小 transition contract：

```rust
impl BackgroundJobLifecycleState {
    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Pending, Self::Running)
                | (Self::Pending, Self::Canceled)
                | (Self::Running, Self::Succeeded)
                | (Self::Running, Self::Failed)
                | (Self::Running, Self::Canceled)
        )
    }
}
```

**Step 2: 为 background job 增加最小聚合结构**

建议新增：

```rust
pub struct BackgroundJobRecord {
    pub background_job_id: BackgroundJobId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub job_type: String,
    pub payload_json: String,
    pub due_at: OffsetDateTime,
    pub lifecycle_state: BackgroundJobLifecycleState,
    pub output_json: Option<String>,
    pub last_error: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub started_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
}
```

这里不引入 cron expression、recurrence rule 或 lease token。`P3-M3` 只冻结 one-shot deferred work baseline。

**Step 3: 扩展 runtime event kind，用于既有 `WatchSessionEvents` 观察 scheduler**

Add to `crates/zen-agent-domain/src/runtime_event.rs`:

```rust
pub enum RuntimeEventKind {
    // existing kinds...
    BackgroundJobScheduled,
    BackgroundJobStarted,
    BackgroundJobCompleted,
}
```

推荐 payload：

```rust
pub struct BackgroundJobScheduledPayload {
    pub background_job_id: String,
    pub task_id: String,
    pub job_type: String,
    pub due_at: String,
}

pub struct BackgroundJobCompletedPayload {
    pub background_job_id: String,
    pub outcome: String,
    pub output_json: String,
}
```

这里不记录每次 poll tick event，避免把 runtime log 污染成 scheduler 心跳流。

**Step 4: 为 ports 增加 background job store**

Add to `crates/zen-agent-ports/src/background_job_store.rs`:

```rust
#[async_trait]
pub trait BackgroundJobStorePort: Send + Sync {
    async fn create_background_job(
        &self,
        job: BackgroundJobRecord,
    ) -> Result<BackgroundJobRecord>;
    async fn get_background_job(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobRecord>>;
    async fn update_background_job(
        &self,
        job: BackgroundJobRecord,
    ) -> Result<BackgroundJobRecord>;
    async fn list_task_background_jobs(
        &self,
        task_id: &TaskId,
    ) -> Result<Vec<BackgroundJobRecord>>;
    async fn list_runnable_background_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>>;
    async fn get_latest_background_job_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<BackgroundJobRecord>>;
}
```

这里不新增 `SchedulerPort`。`P3-M3` 只需要一个 app service method `run_due_background_jobs_once(now)` 作为 service-owned scheduler seam。

**Step 5: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain background_job_lifecycle_contracts_hold -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-ports background_job_ports_smoke -- --exact`  
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p3 m3 background job domain contracts"
```

### Task 3: 在 SQLite adapter 中实现 `background_jobs` 持久化

**Files:**
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/background_job_store.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_background_job_runtime_smoke.rs`

**Step 1: 先写 adapter 的失败测试**

Representative test:

```rust
#[tokio::test]
async fn sqlite_store_persists_background_jobs_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("background-job-runtime");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let task = make_planned_task(session.session_id.clone());
    let job = make_pending_background_job(&task);

    first.create_session(session.clone()).await?;
    first.create_task(task.clone()).await?;
    first.create_background_job(job.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_background_job(&job.background_job_id)
        .await?;
    let runnable = reopened
        .list_runnable_background_jobs(OffsetDateTime::now_utc(), 10)
        .await?;

    assert!(loaded.is_some());
    assert_eq!(runnable.len(), 1);
    assert_eq!(runnable[0].lifecycle_state, BackgroundJobLifecycleState::Pending);
    Ok(())
}
```

**Step 2: 扩展 SQLite schema**

Add to `schema.rs`:

```sql
CREATE TABLE IF NOT EXISTS background_jobs (
    background_job_id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    job_type TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    due_at TEXT NOT NULL,
    lifecycle_state TEXT NOT NULL,
    output_json TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    FOREIGN KEY(task_id) REFERENCES tasks(task_id),
    FOREIGN KEY(session_id) REFERENCES sessions(session_id)
);
```

并补索引：

- `idx_background_jobs_due_state`
- `idx_background_jobs_session_created`

**Step 3: 实现 background job store**

Implementation requirements:

- `SqliteRuntimeStateStore` 同时实现 `BackgroundJobStorePort`
- lifecycle string 至少支持：
  `PENDING`、`RUNNING`、`SUCCEEDED`、`FAILED`、`CANCELED`
- `list_runnable_background_jobs()` 只返回：
  - `lifecycle_state = PENDING`
  - `due_at <= now`
  - `ORDER BY due_at ASC, background_job_id ASC`
- `get_latest_background_job_for_session()` 以 `created_at DESC, background_job_id DESC` 读取最后一条 job

这里不实现 SQL 级 claim/lease；当前架构仍是单 service 进程最小 baseline。

**Step 4: 运行 adapter smoke**

Run: `cargo test -p zen-agent-adapters sqlite_store_persists_background_jobs_across_reopen -- --exact`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters
git commit -m "feat: add sqlite background job store"
```

### Task 4: 把 app runtime 改造成支持 background prompt registration 与 scheduler tick

**Files:**
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: 先让 app background job smoke 处于失败状态**

Run: `cargo test -p zen-agent-app --test background_job_runtime_smoke`  
Expected: FAIL because app service does not yet expose background job snapshots or scheduler tick.

**Step 2: 扩展 `SessionRuntimeAppService` 依赖与 snapshot**

建议把 app service 扩展为同时依赖：

- `SessionStorePort`
- `RuntimeEventStorePort`
- `TaskStorePort`
- `TaskEventStorePort`
- `ToolCallStorePort`
- `ApprovalRequestStorePort`
- `BackgroundJobStorePort`
- `ToolExecutorPort`
- `ChatModelPort`

新增最小 snapshot：

```rust
pub struct BackgroundJobSnapshot {
    pub background_job_id: String,
    pub task_id: String,
    pub lifecycle_state: String,
    pub job_type: String,
    pub due_at: String,
    pub output_json: Option<String>,
}
```

```rust
pub struct SchedulerTickResult {
    pub executed_job_count: usize,
}
```

并扩展：

- `SessionRuntimeSnapshot.latest_background_job_id: Option<String>`
- `SessionRuntimeSnapshot.latest_background_job_state: Option<String>`
- `SubmitPromptResult.background_job_id: Option<String>`
- `SubmitPromptResult.background_job_state: Option<String>`

**Step 3: 在 `submit_prompt()` 中增加 deterministic background route**

推荐只增加一个前缀：

- `background:echo ...`

其余 prompt 保持 `P3-M2` 既有 path，不要改变 chat-only、tool、approval 语义。

Recommended flow for `background:echo hello world`:

1. 创建 task 并推进到 `Planned`
2. 创建 `BackgroundJobRecord { lifecycle_state = Pending, due_at = now }`
3. append runtime event `BackgroundJobScheduled`
4. 直接返回 `SubmitPromptResult`，其中：
   - `assistant_text = ""`
   - `task_lifecycle_state = "PLANNED"`
   - `background_job_id = Some(...)`
   - `background_job_state = Some("PENDING")`

这里不要在 `submit_prompt()` 内同步执行 job。真正执行必须后移到 scheduler seam。

**Step 4: 新增 app-level scheduler seam**

新增最小 app methods：

- `get_background_job(background_job_id)`
- `list_task_background_jobs(task_id)`
- `run_due_background_jobs_once(now)`

Recommended `run_due_background_jobs_once()` behavior:

1. 查询 runnable jobs
2. 对每个 job：
   - `Pending -> Running`
   - append `BackgroundJobStarted`
   - 对关联 task 做 `Planned -> Executing`
   - 执行 deterministic job
   - 成功时：
     - append `AssistantTurnCompleted` with `stub-background: echoed hello world`
     - task `Executing -> Completed`
     - job `Running -> Succeeded`
     - append `BackgroundJobCompleted` with outcome `SUCCEEDED`
   - 失败时：
     - task `Executing -> Failed`
     - job `Running -> Failed`
     - append `BackgroundJobCompleted` with outcome `FAILED`

这里不引入 worker pool、concurrency limit 或 retry policy。一个 tick 顺序推进 due jobs 即可。

**Step 5: 冻结 interrupt / resume 与 background jobs 的交互**

本阶段不修改 `SessionLifecycleState`，保持它仍然只有 `IDLE` / `INTERRUPTED`。

要固定的合同是：

- interrupted session 仍然禁止新的 `SubmitPrompt`
- 已经注册的 background job 不受后续前端 disconnect 影响
- session interrupt 不会自动取消已经排队的 background job
- scheduler tick 不依赖持续连接的 client 存在

建议新增测试：

```rust
#[tokio::test]
async fn interrupt_after_background_submission_does_not_cancel_registered_job() -> Result<()> {
    // submit background prompt
    // interrupt session
    // run_due_background_jobs_once()
    // assert task completed and background job succeeded
}
```

**Step 6: 运行 app 测试**

Run: `cargo test -p zen-agent-app --test background_job_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`  
Expected: PASS with chat-only path still preserving existing semantics.

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: PASS with background job persistence covered.

Run: `cargo test -p zen-agent-app service_shell_reports_phase3_background_job_baseline -- --exact`  
Expected: PASS

**Step 7: Commit**

```bash
git add crates/zen-agent-app
git commit -m "feat: add background prompt registration and scheduler tick runtime"
```

### Task 5: 在 service 与最小 proto 上暴露 background job baseline，但不提前引入 control-plane

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `SubmitPromptReply`:

```proto
string background_job_id = 11;
string background_job_state = 12;
```

Add to `GetSessionReply`:

```proto
string latest_background_job_id = 10;
string latest_background_job_state = 11;
```

并更新：

```rust
pub const PROTO_BOUNDARY_PHASE: &str = "p3-m3-background-jobs";
```

`P3-M3` 不新增 `BackgroundJobControl`，也不新增 `TaskControl`。

**Step 2: 在 gRPC handler 中接入 app background job snapshot**

Implementation requirements:

- `SubmitPromptReply` 在 background path 返回 `background_job_id` / `background_job_state`
- `GetSessionReply` 返回 `latest_background_job_id` / `latest_background_job_state`
- 既有 `WatchSessionEvents` 可以看到：
  `BackgroundJobScheduled`、`BackgroundJobStarted`、`BackgroundJobCompleted`

**Step 3: 在 service 中引入真正的 service-owned scheduler loop**

Recommended implementation:

1. 在 `ControlPlaneGrpc::new()` 持有可 clone 的 app service
2. 在 `serve_with_listener_shutdown_and_database_url()` 中启动一个 tokio task
3. 该 task 每 `100ms` 调用一次：

```rust
session_runtime
    .run_due_background_jobs_once(OffsetDateTime::now_utc())
    .await
```

4. 在 server shutdown 时停止该 poll loop

这里不引入新 crate 做 cancellation token；`tokio::select!` + channel 即可。

**Step 4: 更新 phase smoke，但 thin-client 不新增 background job UI**

`P3-M3` 只要求：

- CLI / TUI status smoke 改为断言 `phase: p3-m3`
- 不新增 background job dashboard
- 不新增 task list UI

这样能保持 `P3-M4` 之前 thin clients 仍然是 session-oriented shell。

**Step 5: 运行 proto / grpc / thin-client smoke**

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_background_job_contract -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_background_prompt_completes_after_scheduler_tick_without_client_connection -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_watch_session_events_streams_background_job_progress -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add service-owned background scheduler baseline"
```

### Task 6: 冻结 P3-M3 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-background-job-and-scheduler-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P3-M3 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- persisted background job 的最小定义
- scheduler tick 的 service-owned 语义
- deterministic `background:echo ...` route 的范围说明
- 为什么只做 one-shot deferred work，而不是完整 cron / recurring scheduler
- 验收证据命令

Suggested sections:

```md
## What P3-M3 Establishes

- persisted background job records
- service-owned scheduler tick
- background task execution surviving client disconnect
- watch-session-events observability for background progress
```

```md
## Still Deferred

- TaskControl RPC
- recurring jobs
- cron expression parser
- task dashboard
- background job admin API
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md` 的 `P3-M3` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p3-m3-background-job-and-scheduler-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-background-job-and-scheduler-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 3` 条目下补一条 `P3-M3` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test -p zen-agent-domain background_job_lifecycle_contracts_hold -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test background_job_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "BackgroundJob|BackgroundJobScheduled|BackgroundJobStarted|BackgroundJobCompleted|background:echo|run_due_background_jobs_once" bins crates docs/architecture`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越里程碑膨胀**

Run: `rg -n "TaskControl|ListTasks|GetTask|CancelTask|WatchTaskEvents|cron expression|recurring job|background job dashboard|multi-task dashboard" bins crates`  
Expected: no real `P3-M4+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-background-job-and-scheduler-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p3 m3 background job baseline"
```

## 交付定义

完成本计划后，`P3-M3` 应具备以下可验收结果：

- `zen-agent-service` 已能持久化 background job
- `background:...` prompt 已能注册后端稍后执行的 task
- service-owned scheduler tick 已能把 due background task 推进到 `Completed` 或 `Failed`
- 前端断开不影响已注册 background job 推进
- background progress 已能通过 persisted records 与既有 `WatchSessionEvents` 被观察

## 非目标

- 不在本计划中实现 `TaskControl`
- 不在本计划中实现 `ListTasks` / `GetTask` / `CancelTask`
- 不在本计划中实现 `WatchTaskEvents`
- 不在本计划中实现 recurring jobs
- 不在本计划中实现 cron expression parser
- 不在本计划中实现 background job dashboard
- 不在本计划中实现 distributed scheduler / lease / claim protocol

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每一层都先写失败测试，再补最小实现
- 保持 chat-only、tool、approval path 不回退，同时为 `background:*` 增加 deterministic baseline path
- 优先通过 persisted aggregate 与既有 `WatchSessionEvents` 冻结 observability，不要在 `P3-M3` 强行实现完整 task/background control-plane
- 如果后续继续做 `P3-M4`，应把本计划产出的 background job persistence、scheduler tick、front-end disconnect independence 与 background progress events 视作稳定基础，而不是再回退成前端驱动的轮询执行模型
