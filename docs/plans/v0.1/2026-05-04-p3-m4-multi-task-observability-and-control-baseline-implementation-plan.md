# P3-M4 Multi-Task Observability And Control Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已落地的 `P3-M3` task / approval / background job runtime 基线之上，补齐正式的 task-centric control-plane，使个人用户可以跨 session 统一列出任务、查看单任务详情、取消可取消任务，并按 task 维度观察增量事件。

**Architecture:** 当前代码已经在 app 层具备 `get_task()`、`list_session_tasks()`、`list_task_events()`、`list_task_background_jobs()` 等半成品查询，但这些能力仍藏在 session runtime 内部，没有形成正式 proto、gRPC 和 thin-client surface。`P3-M4` 的实现重点不是重写任务状态机，而是把既有 task aggregate、approval store、background job store 和 task event store 提升为稳定的 `TaskControl` contract，同时定义最小但明确的取消语义，使任务不再只是 session 的附属信息。

**Tech Stack:** Rust workspace, tokio, tonic, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, clap, ratatui, cargo test

## 当前代码基线

截至当前仓库 `P3-M3` 已落地状态：

- `crates/zen-agent-domain/src/task.rs` 已有 `Canceled` 终态，task transition contract 已冻结
- `crates/zen-agent-app/src/session_runtime.rs` 已有：
  - `get_task()`
  - `list_session_tasks()`
  - `list_task_events()`
  - `list_task_background_jobs()`
  - `run_due_background_jobs_once()`
- `crates/zen-agent-ports/src/task_store.rs` 仍然只有按 session 列任务的接口，没有全局 `list_tasks()`
- `crates/zen-agent-ports/src/task_event_store.rs` 只有 `list_task_events()`，没有增量 `after_sequence_no` seam
- `crates/zen-agent-ports/src/approval_request_store.rs` 只有按 session 取最新 approval，没有按 task 取 blocking approval 的接口
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` 还没有 `TaskControl`
- `bins/zen-agent-service/src/grpc.rs` 只暴露 `HealthControl`、`RuntimeControl`、`SessionControl`、`ApprovalControl`
- `bins/zen-agent-cli` 只有 `status` / `transcript` / `watch-events` / `interrupt-session` / `resume-session`
- `bins/zen-agent-tui` 仍然只有 status / session / transcript 面板，没有多任务 task board

因此，`P3-M4` 的真实缺口不是 task aggregate 本身，而是：

1. 把 task 查询从 “session 附带信息” 升级成正式 control-plane
2. 增加跨 session 的统一任务列表，而不是只能从单个 session 回看
3. 补 task 级增量事件 watch seam，而不是继续复用 session event stream 代替
4. 冻结最小可行的 task cancel contract，并处理与 pending approval / pending background job 的联动
5. 让 CLI/TUI 至少能做多任务观察 smoke，而不只是 session shell

## P3-M4 约束摘要

- `P3-M4` 的核心是 task-centric observability / control，不回退去改造 `P3-M1~M3` 的基本状态机
- `ListTasks` 必须跨 session 工作，不能要求先知道 session id
- `WatchTaskEvents` 必须基于 `task_events`，不能把 session stream 换个名字暴露出来
- `CancelTask` 只冻结最小可实现 contract，不承诺通用 hard-kill / preemption
- 对已排队的 background job，取消必须阻止后续 scheduler 执行
- 对 `WAITING_APPROVAL` task，取消后不能留下继续可操作的 pending approval
- `P3-M4` 不实现 task retry、priority、pagination、filter DSL、dashboard sorting policy
- `P3-M4` 不实现企业版 workflow、multi-role queue、approval inbox UI

## 推荐切片

推荐把 `P3-M4` 落成 6 个窄任务：

1. 先用失败测试冻结 `TaskControl` 外显 contract
2. 再补 ports / SQLite adapter 的 task-centric 查询与 watch seam
3. 再在 app service 中补齐 task summary projection、增量 task events 和 cancel semantics
4. 再把 proto / gRPC surface 正式接出来
5. 最后给 CLI / TUI 接入最小多任务观察能力
6. 用文档与回归测试冻结 `P3-M4` 基线，并明确后移项

### Task 1: 冻结 P3-M4 task control-plane 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/task_control_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 app / proto / grpc / thin-client 的失败测试**

Representative tests:

```rust
// crates/zen-agent-app/tests/task_control_runtime_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn list_tasks_returns_cross_session_snapshots_in_reverse_created_order() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let first = service.start_session().await?;
    let second = service.start_session().await?;
    let older = service
        .submit_prompt(first.session_id.clone(), "hello from first".to_owned())
        .await?;
    let newer = service
        .submit_prompt(second.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;

    let tasks = service.list_tasks().await?;

    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].task_id, newer.task_id);
    assert_eq!(tasks[0].lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(tasks[1].task_id, older.task_id);
    assert_eq!(tasks[1].lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn cancel_task_cancels_pending_background_job_before_scheduler_tick() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "background:echo do-not-run".to_owned(),
        )
        .await?;

    let canceled = service
        .cancel_task(submitted.task_id.clone(), "operator canceled".to_owned())
        .await?;
    let jobs = service.list_task_background_jobs(submitted.task_id.clone()).await?;
    let ran = service
        .run_due_background_jobs_once(time::OffsetDateTime::now_utc())
        .await?;

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(jobs[0].lifecycle_state, "CANCELED");
    assert_eq!(ran.executed_job_count, 0);
    Ok(())
}

#[tokio::test]
async fn list_task_events_after_returns_incremental_task_deltas() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let deltas = service.list_task_events_after(submitted.task_id.clone(), 1).await?;

    assert_eq!(deltas.len(), 3);
    assert_eq!(deltas[0].event_kind, "TaskTransitioned");
    Ok(())
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
use zen_agent_proto::control::{
    task_control_server::TaskControl, CancelTaskReply, GetTaskReply, ListTasksReply,
    TaskSnapshot, WatchTaskEventsReply,
};

#[test]
fn proto_exposes_phase3_task_control_contract() {
    let _ = std::any::type_name::<dyn TaskControl>();
    let task = TaskSnapshot {
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: "WAITING_APPROVAL".to_owned(),
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        ..Default::default()
    };
    let listed = ListTasksReply {
        tasks: vec![task.clone()],
    };
    let fetched = GetTaskReply {
        task: Some(task.clone()),
    };
    let canceled = CancelTaskReply {
        task: Some(TaskSnapshot {
            lifecycle_state: "CANCELED".to_owned(),
            ..task.clone()
        }),
    };
    let watched = WatchTaskEventsReply {
        task_id: "task-1".to_owned(),
        sequence_no: 2,
        event_type: "TaskTransitioned".to_owned(),
        payload_json: "{\"to_state\":\"CANCELED\"}".to_owned(),
        recorded_at: "2026-05-04T00:00:00Z".to_owned(),
    };

    assert_eq!(listed.tasks[0].latest_approval_request_state, "PENDING");
    assert_eq!(fetched.task.as_ref().unwrap().task_id, "task-1");
    assert_eq!(canceled.task.as_ref().unwrap().lifecycle_state, "CANCELED");
    assert_eq!(watched.event_type, "TaskTransitioned");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m4-task-control");
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_list_tasks_returns_cross_session_task_snapshots() -> Result<()> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, task_control_client::TaskControlClient,
        StartSessionRequest, SubmitPromptRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let first = session.start_session(StartSessionRequest {}).await?.into_inner();
    let second = session.start_session(StartSessionRequest {}).await?.into_inner();
    let older = session
        .submit_prompt(SubmitPromptRequest {
            session_id: first.session_id.clone(),
            prompt_text: "hello world".to_owned(),
        })
        .await?
        .into_inner();
    let newer = session
        .submit_prompt(SubmitPromptRequest {
            session_id: second.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
        })
        .await?
        .into_inner();

    let listed = tasks.list_tasks(ListTasksRequest {}).await?.into_inner();

    assert_eq!(listed.tasks.len(), 2);
    assert_eq!(listed.tasks[0].task_id, newer.task_id);
    assert_eq!(listed.tasks[1].task_id, older.task_id);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-app --test task_control_runtime_smoke`  
Expected: FAIL because app service does not yet expose `list_tasks()`, `cancel_task()` or `list_task_events_after()`.

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_task_control_contract -- --exact`  
Expected: FAIL because proto does not yet define `TaskControl`.

Run: `cargo test -p zen-agent-service grpc_list_tasks_returns_cross_session_task_snapshots -- --exact`  
Expected: FAIL because service does not yet serve task RPCs.

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: FAIL after adding `tasks` / `task` / `cancel-task` / `watch-task` expectations.

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: FAIL after adding multi-task board expectations.

**Step 3: 固定 P3-M4 外显结果**

本任务结束前，测试中应当已经固定下面这些结果：

- 可以跨 session 统一列 task
- 单 task 可以被单独获取，而不是只能从 session 里间接看到
- task event 有独立 watch seam
- cancellation 会显式改变 task state，而不是隐式丢弃
- thin clients 开始感知 task-centric surface

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/task_control_runtime_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p3 m4 task control contract"
```

### Task 2: 扩展 ports 与 SQLite adapter，提供全局 task listing 和增量 event seam

**Files:**
- Modify: `crates/zen-agent-ports/src/task_store.rs`
- Modify: `crates/zen-agent-ports/src/task_event_store.rs`
- Modify: `crates/zen-agent-ports/src/approval_request_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Modify: `crates/zen-agent-ports/tests/task_ports_smoke.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/task_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/task_event_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/approval_request_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_task_runtime_smoke.rs`

**Step 1: 为 ports 增加 P3-M4 所需的最小查询合同**

Add to `crates/zen-agent-ports/src/task_store.rs`:

```rust
async fn list_tasks(&self) -> Result<Vec<TaskRecord>>;
```

要求排序：

- `ORDER BY created_at DESC, task_id DESC`

这样 `ListTasks` 可以直接服务多任务观察视图。

Add to `crates/zen-agent-ports/src/task_event_store.rs`:

```rust
async fn list_task_events_after(
    &self,
    task_id: &TaskId,
    after_sequence_no: i64,
) -> Result<Vec<TaskEventRecord>>;
```

这样 `WatchTaskEvents` 不需要每次拉全量历史再在 service 层自己切片。

Add to `crates/zen-agent-ports/src/approval_request_store.rs`:

```rust
async fn get_latest_approval_for_task(
    &self,
    task_id: &TaskId,
) -> Result<Option<ApprovalRequestRecord>>;
```

`P3-M4` 不需要完整 approval inbox，只需要 task summary 能知道“这个 task 是否被 approval 阻塞”。

**Step 2: 为 SQLite adapter 实现对应查询**

Representative SQL:

```sql
SELECT task_id, session_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
FROM tasks
ORDER BY created_at DESC, task_id DESC;
```

```sql
SELECT event_id, task_id, sequence_no, event_kind, payload_json, recorded_at
FROM task_events
WHERE task_id = ?1 AND sequence_no > ?2
ORDER BY sequence_no ASC;
```

```sql
SELECT approval_request_id, task_id, session_id, requested_action, reason, approval_state,
       resolution_note, created_at, updated_at, resolved_at
FROM approval_requests
WHERE task_id = ?1
ORDER BY created_at DESC, approval_request_id DESC
LIMIT 1;
```

建议补充索引：

- `idx_tasks_created`
- `idx_approval_requests_task_created`

**Step 3: 更新 adapter smoke**

建议把 `crates/zen-agent-adapters/tests/sqlite_task_runtime_smoke.rs` 扩到至少覆盖：

- reopen 后仍能全局 `list_tasks()`
- `list_task_events_after()` 只返回增量事件
- `get_latest_approval_for_task()` 能抓到等待审批 task 的 blocking approval

**Step 4: 运行 ports / adapter 测试**

Run: `cargo test -p zen-agent-ports task_ports_smoke -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-adapters sqlite_store_persists_task_and_task_events_across_reopen -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-adapters --test sqlite_task_runtime_smoke`  
Expected: PASS with new `list_tasks()` / `list_task_events_after()` coverage.

**Step 5: Commit**

```bash
git add crates/zen-agent-ports crates/zen-agent-adapters
git commit -m "feat: add p3 m4 task control query ports"
```

### Task 3: 在 app service 中补齐 task summary projection、incremental watch seam 与 cancel semantics

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/tests/task_control_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/task_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`

**Step 1: 扩展 task snapshot，让 task view 能表达“当前为什么阻塞”**

建议把 `TaskRuntimeSnapshot` 扩成：

```rust
pub struct TaskRuntimeSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub input_text: String,
    pub task_event_count: usize,
    pub last_event_type: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_request_state: Option<String>,
    pub latest_background_job_id: Option<String>,
    pub latest_background_job_state: Option<String>,
}
```

这里不强行加入复杂 pagination / filter / retry metadata。`P3-M4` 只要求能看清 task 当前状态与主要阻塞物。

**Step 2: 新增 app-level task control methods**

建议新增：

```rust
pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>>;

pub async fn list_task_events_after(
    &self,
    task_id: String,
    after_sequence_no: i64,
) -> Result<Vec<TaskEventDeltaSnapshot>>;

pub async fn cancel_task(
    &self,
    task_id: String,
    note: String,
) -> Result<TaskRuntimeSnapshot>;
```

`list_tasks()` 应复用 `TaskStorePort::list_tasks()`，然后补齐 task 级 approval / background summary。

`list_task_events_after()` 应直接复用 `TaskEventStorePort::list_task_events_after()`，不要在 app 层重放全量再手动过滤。

**Step 3: 冻结最小可实现的 cancel contract**

`P3-M4` 推荐只支持以下取消路径：

- `QUEUED -> CANCELED`
- `PLANNED -> CANCELED`
- `WAITING_APPROVAL -> CANCELED`

并明确：

- 对 `PLANNED` task，如果有 `PENDING` background job，则把关联 job 一并置为 `CANCELED`
- 对 `WAITING_APPROVAL` task，如果存在 `PENDING` approval，则把 approval 置为 `DENIED`
- 对 `COMPLETED` / `FAILED` / 已 `CANCELED` task，不执行重复取消
- 对正处于同步 inline 执行的 task，返回 `failed_precondition`，不承诺 hard-kill

Representative flow:

```rust
let task = self.task_store.get_task(&task_id).await?.ok_or_else(|| anyhow!("task not found"))?;

match task.lifecycle_state {
    TaskLifecycleState::Queued | TaskLifecycleState::Planned => { /* can cancel */ }
    TaskLifecycleState::WaitingApproval => { /* cancel + deny pending approval */ }
    TaskLifecycleState::Completed
    | TaskLifecycleState::Failed
    | TaskLifecycleState::Canceled => {
        return Err(anyhow!("task already terminal"));
    }
    _ => return Err(anyhow!("task cannot be canceled while executing")),
}
```

Task transition 仍然复用现有 `TaskTransitioned` event，不额外发明新的 task event kind。

**Step 4: 加强 app tests**

至少补以下覆盖：

- `list_tasks()` 返回跨 session 列表
- `get_task()` 会带出 approval/background summary
- `cancel_task()` 能取消 pending background job
- `cancel_task()` 能把 waiting approval task 改成 `CANCELED`
- `list_task_events_after()` 只返回增量

**Step 5: 运行 app tests**

Run: `cargo test -p zen-agent-app --test task_control_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test task_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`  
Expected: PASS with canceled approval path covered.

Run: `cargo test -p zen-agent-app --test background_job_runtime_smoke`  
Expected: PASS with canceled pending background job no longer executed.

**Step 6: Commit**

```bash
git add crates/zen-agent-app
git commit -m "feat: add app-level task control runtime"
```

### Task 4: 正式引入 `TaskControl` proto 与 gRPC surface

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`

**Step 1: 在 proto 中新增 task-centric messages 与 service**

推荐最小 proto：

```proto
message TaskSnapshot {
  string task_id = 1;
  string session_id = 2;
  string lifecycle_state = 3;
  string workspace_id = 4;
  string input_text = 5;
  uint64 task_event_count = 6;
  string last_event_type = 7;
  string latest_approval_request_id = 8;
  string latest_approval_request_state = 9;
  string latest_background_job_id = 10;
  string latest_background_job_state = 11;
}

message ListTasksRequest {}
message ListTasksReply { repeated TaskSnapshot tasks = 1; }

message GetTaskRequest { string task_id = 1; }
message GetTaskReply { TaskSnapshot task = 1; }

message CancelTaskRequest {
  string task_id = 1;
  string note = 2;
}
message CancelTaskReply { TaskSnapshot task = 1; }

message WatchTaskEventsRequest {
  string task_id = 1;
  uint64 after_sequence_no = 2;
}

message WatchTaskEventsReply {
  string task_id = 1;
  uint64 sequence_no = 2;
  string event_type = 3;
  string payload_json = 4;
  string recorded_at = 5;
}

service TaskControl {
  rpc ListTasks(ListTasksRequest) returns (ListTasksReply);
  rpc GetTask(GetTaskRequest) returns (GetTaskReply);
  rpc CancelTask(CancelTaskRequest) returns (CancelTaskReply);
  rpc WatchTaskEvents(WatchTaskEventsRequest) returns (stream WatchTaskEventsReply);
}
```

并更新：

```rust
pub const PROTO_BOUNDARY_PHASE: &str = "p3-m4-task-control";
```

**Step 2: 在 gRPC server 中接入 app task control methods**

Implementation requirements:

- `ListTasks` 调用 `session_runtime.list_tasks()`
- `GetTask` 调用现有 `get_task()`
- `CancelTask` 调用新 `cancel_task()`
- `WatchTaskEvents` 使用 `list_task_events_after()`

推荐像 `WatchSessionEvents` 一样保持简单 poll loop：

```rust
loop {
    let events = runtime
        .list_task_events_after(task_id.clone(), last_seen)
        .await?;
    // stream deltas...
    sleep(Duration::from_millis(100)).await;
}
```

**Step 3: 更新 service shell phase 与 supported RPC list**

`crates/zen-agent-app/src/service_shell.rs` 应更新为：

- `phase: "p3-m4"`
- `supported_rpcs` 新增：
  - `ListTasks`
  - `GetTask`
  - `CancelTask`
  - `WatchTaskEvents`

这样 status screen 能反映真正的 control-plane 能力边界。

**Step 4: 加强 gRPC smoke**

至少补以下覆盖：

- `grpc_list_tasks_returns_cross_session_task_snapshots`
- `grpc_get_task_returns_task_centric_snapshot`
- `grpc_cancel_task_cancels_pending_background_job`
- `grpc_watch_task_events_streams_incremental_task_deltas`

**Step 5: 运行 proto / grpc tests**

Run: `cargo test -p zen-agent-proto proto_exposes_phase3_task_control_contract -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS with `TaskControl` coverage included.

**Step 6: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service crates/zen-agent-app/src/service_shell.rs
git commit -m "feat: expose p3 m4 task control plane"
```

### Task 5: 为 CLI / TUI 接入最小多任务观察入口

**Files:**
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: CLI 先补 task-centric commands**

建议新增命令：

- `tasks`
- `task <task_id>`
- `cancel-task <task_id> --note "..."`
- `watch-task <task_id> --limit N`

Representative output:

```text
task_id: 5fd...
session_id: 77c...
state: WAITING_APPROVAL
input: approval:deploy prod
latest_approval_request_state: PENDING
```

这里不做 fancy table rendering，先用可 grep 的 plain-text 输出冻结 contract。

**Step 2: TUI 只补最小 task board，不追求完整交互工作台**

推荐新增一个简单 view 参数：

```rust
enum View {
    Status,
    Tasks,
}
```

然后在 `ui.rs` 加 `draw_task_board()`，展示：

- task id
- state
- session id
- last event
- approval/background blocking summary

这已经足够满足 `P3-M4` 的多任务观察 smoke。不要在本阶段实现 task timeline drill-down、keyboard navigation、cancel hotkey。

**Step 3: 加强 thin-client smoke**

CLI smoke 至少覆盖：

- `tasks` 能列出多个任务和不同状态
- `cancel-task` 能让 pending background task 进入 `CANCELED`
- `watch-task` 能打印 `TaskTransitioned`

TUI smoke 至少覆盖：

- tasks board 能渲染 `WAITING_APPROVAL`
- tasks board 能渲染 `PLANNED` / `CANCELED` background task
- status dashboard 的 phase / supported RPCs 已升级到 `p3-m4`

**Step 4: 运行 thin-client tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-cli bins/zen-agent-tui
git commit -m "feat: add thin-client task observability surface"
```

### Task 6: 冻结 P3-M4 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P3-M4 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- `TaskControl` RPC surface
- 任务级 summary 字段说明
- 最小 cancel contract
- 为什么当前不承诺 hard-kill / retry / priority / pagination
- thin clients 的最小能力边界
- 验收命令

Suggested sections:

```md
## What P3-M4 Establishes

- task-centric control-plane
- cross-session task listing
- task-scoped event watch
- minimal task cancellation contract
- CLI/TUI multi-task observation baseline
```

```md
## Still Deferred

- task retry
- task priority / queue policy
- filter / pagination / search
- interactive task dashboard
- hard-kill for in-flight model or tool execution
```

**Step 2: 回链 milestones 与 roadmap**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md` 的 `P3-M4` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p3-m4-multi-task-observability-and-control-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 3` 关键文档列表下补充 `P3-M4` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test task_control_runtime_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "TaskControl|ListTasks|GetTask|CancelTask|WatchTaskEvents|list_tasks|cancel_task|list_task_events_after" bins crates docs/architecture`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越里程碑膨胀**

Run: `rg -n "retry task|task priority|task pagination|task search|approval inbox|dashboard hotkey|kill running model" bins crates docs/architecture`  
Expected: no real `Phase 4+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p3 m4 task control baseline"
```

## 交付定义

完成本计划后，`P3-M4` 应具备以下可验收结果：

- `zen-agent-service` 已正式暴露 `TaskControl`
- 可以跨 session 列出任务，而不是只能通过 `GetSession` 间接看到最新 task
- 单 task 可以被单独读取并看到当前 blocking approval / background summary
- task 可以按最小 contract 被取消
- task event 可以独立被 watch
- CLI / TUI 已具备最小多任务观察入口

## 非目标

- 不在本计划中实现 task retry
- 不在本计划中实现 queue priority / fairness policy
- 不在本计划中实现复杂 filter / pagination / search
- 不在本计划中实现 interactive TUI task cockpit
- 不在本计划中实现 running model/tool hard-kill
- 不在本计划中实现企业版 approval queue / operator workbench

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每个切片都先写失败测试，再补最小实现
- 优先复用已存在的 task / approval / background store，避免另起一套 task projection subsystem
- 把 `CancelTask` 视为最小 contract，而不是通用抢占式中断系统
- 让 CLI 先承担可脚本化控制面，让 TUI 先承担只读观察面，避免 `P3-M4` 阶段 UI 先膨胀
- 如果后续继续做 `P3-M5`，应把 `TaskControl`、task watch seam、cancel semantics、multi-task observation 视为已冻结输入，而不是再退回 session-only control-plane
