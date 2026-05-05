# P5-M2 Operations Observability Diagnostics Surface Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经完成的 `P5-M1` gateway / plugin / skills 接入基线之上，把 `zen-agent-service` 已存在但分散的状态、事件、审批、后台 job、tool 调用与 budget 信息收口为正式的 inspect / diagnostics 产品面，使用户和运维可以通过稳定 control-plane 检查运行时真相，而不是依赖测试 helper 或临时调试路径。

**Architecture:** `P5-M2` 采用“service-owned diagnostics read model + dedicated gRPC diagnostics surface + thin CLI/TUI inspectors”这条最短闭环。实现重点不是再造一套运行时，而是复用 `SessionRuntimeAppService` 已有的 session/task/event/approval/background/tool/budget 真相源，组装出只读诊断快照，并通过新的只读 RPC 与终端产品面暴露出来。运行时日志继续以持久化 `runtime_events` / `task_events` 为唯一事实来源；最小指标先限定为 event/task counts、budget usage、latest state 和关联对象摘要，不提前引入 Prometheus / OpenTelemetry / 外部日志聚合。

**Tech Stack:** Rust workspace, tokio, tonic gRPC, serde, serde_json, sqlx/sqlite, clap, ratatui, cargo test

---

## 当前代码基线

截至 `p5-m1` 已落地后的仓库状态，`p5-m2` 的真实前置条件已经成立：

- `crates/zen-agent-app/src/session_runtime.rs` 已经持有正式的读取能力：
  - `get_session(...)`
  - `get_task(...)`
  - `list_tasks(...)`
  - `list_runtime_events_after(...)`
  - `list_task_events(...)`
  - `list_task_events_after(...)`
  - `list_task_tool_calls(...)`
  - `get_background_job(...)`
  - `list_task_background_jobs(...)`
  - `get_approval_request(...)`
  - `get_session_budget_usage(...)`
- 上述读取能力已经由 SQLite runtime stores 提供持久化事实，不需要为 `P5-M2` 新增第二套状态库。
- `bins/zen-agent-service/src/grpc.rs` 当前只暴露 `HealthControl`、`RuntimeControl`、`ExtensionControl`、`SessionControl`、`ApprovalControl`、`TaskControl`；也就是说：
  - health / version / session shell 已产品化
  - extension ingress 已产品化
  - task/session 基础控制面已产品化
  - 但 approval/background/tool/budget/event-history 还没有正式 diagnostics surface
- `bins/zen-agent-cli` 当前已经有：
  - `status`
  - `extensions`
  - `gateway-send`
  - `tasks`
  - `task`
  - `transcript`
  - `interrupt-session`
  - `resume-session`
  - `watch-events`
  - `watch-task`
  这些命令足以证明后端存在观测事实，但还不是一套明确的 inspect / diagnostics 产品面。
- `bins/zen-agent-tui` 当前只有 `Status` / `Tasks` 两个只读 view；库内虽然已有 session/transcript 渲染 helper，但主入口还没有正式的 diagnostics 入口。

因此，`P5-M2` 的真实缺口不是“重新实现 observability”，而是：

1. 缺少正式的 session / task diagnostics 聚合快照
2. 缺少面向运维的历史 event inspection surface，当前只有 watch stream
3. 缺少 approval / background job / tool calls / budget 的控制面读取入口
4. CLI/TUI 仍以调试式散点命令为主，没有统一的 diagnostics 体验
5. `Phase 5` 文档还没有冻结正式的运维、观测与诊断产品 contract

## P5-M2 约束摘要

- 不引入第二套 runtime ownership；诊断面只能读取 `zen-agent-service` 已拥有的事实
- 不新增外部日志系统、日志文件轮转、Prometheus、OpenTelemetry、Grafana、Web 控制台
- 不把 `runtime_events` / `task_events` 改造成无限制的全文检索系统；只做有边界的 after-sequence + limit inspection
- 不新增多租户、namespace、operator cockpit、企业治理语义
- 不新增写入型 remediation RPC；`P5-M2` 以只读 diagnostics 为主，控制动作仍复用现有 session/task/approval RPC
- 不为 `P5-M2` 新增独立数据库表，除非实现中发现现有 stores 无法表达必须的读取 contract
- 不把 TUI 扩张为全交互控制台；只做 read-only diagnostics 视图

## 推荐切片

推荐把 `P5-M2` 压成 5 个窄任务：

1. 用失败测试冻结 diagnostics contract，明确 `P5-M2` 只做“现有事实的产品化读取”
2. 在 app 层增加 session / task diagnostics 聚合快照，复用现有 stores 和 snapshot builders
3. 暴露新的 `DiagnosticsControl` gRPC surface，把 runtime/task event history、approval/background/tool/budget 统一挂到只读诊断面
4. 补齐 CLI / TUI 的 diagnostics 入口，让 inspect 变成正式产品命令而不是测试 helper
5. 升级 phase marker、冻结 baseline 文档、回链 milestones/roadmap 并跑回归

额外执行约束：

- 如果 app 层已经有 getter，就不要再新增平行 helper；优先做聚合 snapshot
- 如果 proto 需要新的 snapshot message，优先复用现有 message 语义，不要复制一份近似字段但换名字
- `watch_*` streaming RPC 继续保留；`P5-M2` 新增的是 after-the-fact inspection，而不是替换 streaming
- CLI 输出继续保持 plain text，TUI 继续保持 read-only dashboard，不提前进入复杂交互流

### Task 1: 冻结 P5-M2 diagnostics 失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 写 app 失败测试，冻结 session / task diagnostics 快照**

Create `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn inspect_session_surfaces_budget_and_recent_runtime_events() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello diagnostics\"}".to_owned(),
        )
        .await?;

    let snapshot = service
        .inspect_session(started.session_id.clone(), 1, 8)
        .await?;

    assert_eq!(snapshot.session.session_id, started.session_id);
    assert_eq!(
        snapshot
            .latest_task
            .as_ref()
            .expect("latest task")
            .task_id,
        submitted.task_id
    );
    assert!(snapshot.budget_usage.consumed_tool_units >= 1);
    assert!(snapshot
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ToolCallCompleted"));
    Ok(())
}

#[tokio::test]
async fn inspect_task_surfaces_tool_calls_approval_and_background_jobs() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    let waiting = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello".to_owned(),
        )
        .await?;

    let snapshot = service.inspect_task(waiting.task_id.clone(), 0, 8).await?;

    assert_eq!(snapshot.task.task_id, waiting.task_id);
    assert_eq!(
        snapshot.latest_approval.as_ref().map(|approval| approval.approval_state.as_str()),
        Some("PENDING")
    );
    assert!(snapshot
        .tool_calls
        .iter()
        .any(|call| call.tool_name == "legacy.echo"));
    assert!(snapshot
        .task_events
        .iter()
        .any(|event| event.event_kind == "TaskTransitioned"));
    Ok(())
}
```

The second test should later be extended to cover a background job path once the base snapshot exists.

**Step 2: 写 proto 失败测试**

In `crates/zen-agent-proto/tests/proto_smoke.rs`, add:

```rust
#[test]
fn proto_exposes_phase5_diagnostics_contract() {
    use zen_agent_proto::control::{
        diagnostics_control_client::DiagnosticsControlClient, GetSessionDiagnosticsReply,
        GetSessionDiagnosticsRequest, GetTaskDiagnosticsReply, GetTaskDiagnosticsRequest,
    };

    let _client = std::any::type_name::<DiagnosticsControlClient<tonic::transport::Channel>>();
    let session = GetSessionDiagnosticsReply {
        session: None,
        latest_task: None,
        latest_approval: None,
        latest_background_job: None,
        budget_usage: None,
        runtime_events: vec![],
    };
    let task = GetTaskDiagnosticsReply {
        task: None,
        latest_approval: None,
        background_jobs: vec![],
        tool_calls: vec![],
        task_events: vec![],
    };

    assert!(session.runtime_events.is_empty());
    assert!(task.tool_calls.is_empty());
    let _ = GetSessionDiagnosticsRequest {
        session_id: "session-1".to_owned(),
        after_sequence_no: 0,
        limit: 20,
    };
    let _ = GetTaskDiagnosticsRequest {
        task_id: "task-1".to_owned(),
        after_sequence_no: 0,
        limit: 20,
    };
}
```

**Step 3: 写 gRPC / CLI / TUI 失败测试**

In `bins/zen-agent-service/tests/grpc_smoke.rs`, add:

```rust
#[tokio::test]
async fn grpc_session_diagnostics_returns_budget_and_recent_runtime_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 1,
            limit: 8,
        })
        .await?
        .into_inner();

    assert!(reply.budget_usage.is_some());
    assert!(reply
        .runtime_events
        .iter()
        .any(|event| event.event_type == "ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add:

```rust
#[tokio::test]
async fn inspect_session_command_renders_budget_and_recent_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let output = zen_agent_cli::run_inspect_session_command(
        endpoint.clone(),
        session_id,
        1,
        8,
    )
    .await?;

    assert!(output.contains("consumed_tool_units"));
    assert!(output.contains("ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

In `bins/zen-agent-tui/tests/tui_smoke.rs`, add:

```rust
#[tokio::test]
async fn tui_session_view_renders_diagnostics_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let rendered = zen_agent_tui::run_session_diagnostics_once_for_test(
        endpoint.clone(),
        session_id,
        120,
        30,
    )
    .await?;

    assert!(rendered.contains("ToolCallCompleted"));
    assert!(rendered.contains("consumed_tool_units"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 4: 运行失败测试，确认 contract 还不存在**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke
cargo test -p zen-agent-proto --test proto_smoke proto_exposes_phase5_diagnostics_contract -- --exact
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_returns_budget_and_recent_runtime_events -- --exact
```

Expected: FAIL because `inspect_session(...)`, `inspect_task(...)` and `DiagnosticsControl` do not exist yet.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p5 m2 diagnostics surface contract"
```

### Task 2: 在 app 层建立 session / task diagnostics 聚合快照

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: 定义 diagnostics snapshots**

In `crates/zen-agent-app/src/session_runtime.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDiagnosticsSnapshot {
    pub session: SessionRuntimeSnapshot,
    pub latest_task: Option<TaskRuntimeSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
    pub budget_usage: BudgetUsageAppSnapshot,
    pub runtime_events: Vec<RuntimeEventDeltaSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDiagnosticsSnapshot {
    pub task: TaskRuntimeSnapshot,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub background_jobs: Vec<BackgroundJobSnapshot>,
    pub tool_calls: Vec<ToolCallSnapshot>,
    pub task_events: Vec<TaskEventDeltaSnapshot>,
}
```

Do not create a new domain crate for these snapshots; they are app/product read models.

**Step 2: 增加 session diagnostics 聚合方法**

Add:

```rust
pub async fn inspect_session(
    &self,
    session_id: String,
    after_sequence_no: i64,
    limit: usize,
) -> Result<SessionDiagnosticsSnapshot>
```

Implementation rules:

- resolve `SessionId`
- load session via `session_store`
- build `SessionRuntimeSnapshot` the same way `get_session(...)` does
- load latest task / latest approval / latest background job
- call `get_session_budget_usage(...)`
- call `list_runtime_events_after(...)`
- cap returned event slice with `limit`
- return `session not found` if the session is absent

Representative implementation shape:

```rust
let session_snapshot = self
    .get_session(session_id.clone())
    .await?
    .ok_or_else(|| anyhow!("session not found"))?;
let runtime_events = self
    .list_runtime_events_after(session_id.clone(), after_sequence_no)
    .await?
    .into_iter()
    .take(limit)
    .collect();
```

Reuse existing app methods; do not reach into stores twice unless the existing method would overfetch too much.

**Step 3: 增加 task diagnostics 聚合方法**

Add:

```rust
pub async fn inspect_task(
    &self,
    task_id: String,
    after_sequence_no: i64,
    limit: usize,
) -> Result<TaskDiagnosticsSnapshot>
```

Implementation rules:

- resolve the task via `get_task(...)`
- use `get_approval_request(...)` only when the task has a latest approval id
- use `list_task_background_jobs(...)`
- use `list_task_tool_calls(...)`
- use `list_task_events_after(...)`
- cap `task_events` with `limit`

Representative implementation shape:

```rust
let task = self
    .get_task(task_id.clone())
    .await?
    .ok_or_else(|| anyhow!("task not found"))?;
let latest_approval = match task.latest_approval_request_id.clone() {
    Some(approval_id) => self.get_approval_request(approval_id).await?,
    None => None,
};
```

**Step 4: 用通过测试校验 app 读模型**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke
```

Expected: PASS.

Add one more assertion in `diagnostics_runtime_smoke.rs` for a background job flow:

```rust
let submitted = service
    .submit_prompt(started.session_id.clone(), "background:echo hello".to_owned())
    .await?;
service.run_due_background_jobs_once(time::OffsetDateTime::now_utc()).await?;
let snapshot = service.inspect_task(submitted.task_id.clone(), 0, 8).await?;
assert!(snapshot
    .background_jobs
    .iter()
    .any(|job| job.lifecycle_state == "SUCCEEDED"));
```

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: add app-level session and task diagnostics snapshots"
```

### Task 3: 暴露 `DiagnosticsControl` gRPC surface

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 定义 diagnostics proto messages**

Extend `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` with:

```proto
message BudgetUsageSnapshot {
  string session_id = 1;
  uint32 consumed_tool_units = 2;
  uint32 max_tool_units = 3;
}

message ToolCallSnapshot {
  string tool_call_id = 1;
  string task_id = 2;
  string tool_name = 3;
  string lifecycle_state = 4;
  string output_json = 5;
}

message ApprovalRequestSnapshot {
  string approval_request_id = 1;
  string task_id = 2;
  string approval_state = 3;
  string requested_action = 4;
  string reason = 5;
  string resolution_note = 6;
}

message BackgroundJobSnapshot {
  string background_job_id = 1;
  string task_id = 2;
  string lifecycle_state = 3;
  string job_type = 4;
  string due_at = 5;
  string output_json = 6;
}

message RuntimeEventSnapshot {
  uint64 sequence_no = 1;
  string event_type = 2;
  string payload_json = 3;
  string recorded_at = 4;
}

message TaskEventSnapshot {
  uint64 sequence_no = 1;
  string event_type = 2;
  string payload_json = 3;
  string recorded_at = 4;
}

message GetSessionDiagnosticsRequest {
  string session_id = 1;
  uint64 after_sequence_no = 2;
  uint32 limit = 3;
}

message GetSessionDiagnosticsReply {
  optional GetSessionReply session = 1;
  optional TaskSnapshot latest_task = 2;
  optional ApprovalRequestSnapshot latest_approval = 3;
  optional BackgroundJobSnapshot latest_background_job = 4;
  optional BudgetUsageSnapshot budget_usage = 5;
  repeated RuntimeEventSnapshot runtime_events = 6;
}

message GetTaskDiagnosticsRequest {
  string task_id = 1;
  uint64 after_sequence_no = 2;
  uint32 limit = 3;
}

message GetTaskDiagnosticsReply {
  optional TaskSnapshot task = 1;
  optional ApprovalRequestSnapshot latest_approval = 2;
  repeated BackgroundJobSnapshot background_jobs = 3;
  repeated ToolCallSnapshot tool_calls = 4;
  repeated TaskEventSnapshot task_events = 5;
}
```

Add:

```proto
service DiagnosticsControl {
  rpc GetSessionDiagnostics(GetSessionDiagnosticsRequest) returns (GetSessionDiagnosticsReply);
  rpc GetTaskDiagnostics(GetTaskDiagnosticsRequest) returns (GetTaskDiagnosticsReply);
}
```

Do not add server-side filtering by event kind or date range in `P5-M2`.

**Step 2: 接入 gRPC server**

In `bins/zen-agent-service/src/grpc.rs`:

- import `diagnostics_control_server::{DiagnosticsControl, DiagnosticsControlServer}`
- implement `DiagnosticsControl` for `ControlPlaneGrpc`
- map app snapshots to proto replies
- register `DiagnosticsControlServer::new(grpc.clone())`

Representative mapping:

```rust
let reply = self
    .session_runtime
    .inspect_session(
        request.session_id,
        request.after_sequence_no as i64,
        request.limit as usize,
    )
    .await
    .map_err(map_session_runtime_error)?;
```

Build tiny mapping helpers instead of inlining all conversions:

```rust
fn map_approval_snapshot(...)
fn map_background_job_snapshot(...)
fn map_tool_call_snapshot(...)
fn map_runtime_event_snapshot(...)
fn map_task_event_snapshot(...)
```

**Step 3: 扩充 gRPC smoke tests**

In `bins/zen-agent-service/tests/grpc_smoke.rs`, add:

- `grpc_session_diagnostics_returns_budget_and_recent_runtime_events`
- `grpc_task_diagnostics_returns_tool_calls_and_latest_approval`
- `grpc_task_diagnostics_returns_background_job_history_after_reconnect`

Representative second test:

```rust
#[tokio::test]
async fn grpc_task_diagnostics_returns_tool_calls_and_latest_approval() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let submitted =
        submit_prompt_and_return_task(endpoint.clone(), session_id, "tool:legacy.echo hello")
            .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_task_diagnostics(GetTaskDiagnosticsRequest {
            task_id: submitted,
            after_sequence_no: 0,
            limit: 8,
        })
        .await?
        .into_inner();

    assert!(reply.latest_approval.is_some());
    assert!(reply.task_events.len() >= 2);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 4: 跑 proto / gRPC 测试**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_returns_budget_and_recent_runtime_events -- --exact
cargo test -p zen-agent-service --test grpc_smoke grpc_task_diagnostics_returns_tool_calls_and_latest_approval -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/src/lib.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose diagnostics control plane surface"
```

### Task 4: 补齐 CLI / TUI diagnostics 产品入口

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

**Step 1: 增加 CLI diagnostics client snapshots**

In `bins/zen-agent-cli/src/client.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDiagnosticsSnapshot {
    pub session: SessionSnapshot,
    pub latest_task: Option<TaskSnapshot>,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub latest_background_job: Option<BackgroundJobSnapshot>,
    pub budget_usage: BudgetUsageSnapshot,
    pub runtime_events: Vec<RuntimeEventSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDiagnosticsSnapshot {
    pub task: TaskSnapshot,
    pub latest_approval: Option<ApprovalRequestSnapshot>,
    pub background_jobs: Vec<BackgroundJobSnapshot>,
    pub tool_calls: Vec<ToolCallSnapshot>,
    pub task_events: Vec<TaskEventSnapshot>,
}
```

Add client methods:

```rust
pub async fn get_session_diagnostics(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<SessionDiagnosticsSnapshot>

pub async fn get_task_diagnostics(
    endpoint: String,
    task_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<TaskDiagnosticsSnapshot>
```

**Step 2: 增加 CLI commands**

In `bins/zen-agent-cli/src/main.rs`, add:

```rust
InspectSession {
    session_id: String,
    #[arg(long, default_value_t = 0)]
    after_sequence_no: u64,
    #[arg(long, default_value_t = 12)]
    limit: u32,
},
InspectTask {
    task_id: String,
    #[arg(long, default_value_t = 0)]
    after_sequence_no: u64,
    #[arg(long, default_value_t = 12)]
    limit: u32,
},
```

In `bins/zen-agent-cli/src/lib.rs`, add:

```rust
pub async fn run_inspect_session_command(...) -> Result<String>
pub async fn run_inspect_task_command(...) -> Result<String>
```

Keep output compact and grep-friendly, for example:

```text
session_id: ...
state: IDLE
latest_task_id: ...
consumed_tool_units: 1
max_tool_units: 20
runtime_events:
2 UserPromptSubmitted
3 PolicyDecisionRecorded
4 ToolCallCompleted
```

and:

```text
task_id: ...
state: WAITING_APPROVAL
latest_approval_state: PENDING
tool_calls:
- legacy.echo REQUESTED
task_events:
1 TaskCreated
2 TaskTransitioned
```

The actual formatter can stay plain text; avoid JSON output in `P5-M2`.

**Step 3: 把 diagnostics view 变成正式 TUI 入口**

In `bins/zen-agent-tui/src/main.rs`, extend:

```rust
enum View {
    Status,
    Tasks,
    Session,
    Task,
}
```

Add `session_id: Option<String>` and `task_id: Option<String>` CLI args. When the selected view requires an id, return a clear error if it is missing.

In `bins/zen-agent-tui/src/lib.rs`, add:

```rust
pub async fn run_session_diagnostics_once_for_test(...)
pub async fn run_task_diagnostics_once_for_test(...)
```

In `bins/zen-agent-tui/src/client.rs`, add the same diagnostics fetchers as CLI, or refactor both binaries to share a common typed mapping helper if duplication becomes noisy.

In `bins/zen-agent-tui/src/ui.rs`, add:

```rust
pub fn render_session_diagnostics_to_string(...)
pub fn render_task_diagnostics_to_string(...)
```

UI should remain read-only:

- top panel: session/task identity and lifecycle
- middle panel: budget / approval / background summary
- bottom panel: recent events or tool calls

Do not build scrolling, keyboard routing, or live refresh in `P5-M2`.

**Step 4: 跑 CLI / TUI 测试**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke inspect_session_command_renders_budget_and_recent_events -- --exact
cargo test -p zen-agent-cli --test cli_smoke inspect_task_command_renders_tool_calls_and_task_events -- --exact
cargo test -p zen-agent-tui --test tui_smoke tui_session_view_renders_diagnostics_snapshot -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/src/main.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add cli and tui diagnostics entry surfaces"
```

### Task 5: 冻结 p5-m2 phase marker、baseline 文档与路线图回链

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/plans/v0.1/2026-05-05-p5-m2-operations-observability-diagnostics-surface-implementation-plan.md`

**Step 1: 升级 phase marker 到 `p5-m2`**

Update `crates/zen-agent-app/src/service_shell.rs`:

```rust
phase: "p5-m2".to_owned()
```

Add supported RPCs:

```rust
"GetSessionDiagnostics".to_owned(),
"GetTaskDiagnostics".to_owned(),
```

Do not remove existing `watch` / `task` / `extension` RPCs.

**Step 2: 写 baseline 文档**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md`:

```markdown
# Zen Agent Operations Observability Diagnostics Baseline

## 目的

冻结 `P5-M2` 已成立的运维、观测与诊断 contract，使后续 `P5-M3+` 可以继续做 packaging、deployment、compatibility retirement，而不需要重新打开 service-owned runtime diagnostics 的基本假设。

## P5-M2 已成立范围

- `HealthControl` / `RuntimeControl` / `GetSessionShell` 继续提供基础状态面
- `DiagnosticsControl` 提供正式的 session/task diagnostics 读取入口
- persisted `runtime_events` / `task_events` 成为产品级日志 inspection 面
- approval / background jobs / tool calls / budget usage 被收口为正式 diagnostics 读取 contract
- CLI / TUI 提供只读 diagnostics 入口

## 执行合同

- diagnostics 只读取 service-owned runtime facts，不拥有或重写运行时
- runtime logs 以 persisted event streams 为准，不引入平行日志真相源
- budget / event counts / latest states 作为 `P5-M2` 的最小指标面
- diagnostics 不替代现有控制 RPC，只补齐检查和解释面

## 明确延后项

- Prometheus / OpenTelemetry / 外部日志 sink
- 浏览器端运维控制台
- 多节点部署诊断、告警路由、SLO 管理
- 企业治理和 operator cockpit
```

**Step 3: 回链里程碑与路线图**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`, under `P5-M2`, add:

- implementation plan link:
  - `docs/plans/v0.1/2026-05-05-p5-m2-operations-observability-diagnostics-surface-implementation-plan.md`
- baseline link:
  - `docs/architecture/v0.1/2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md`
- acceptance evidence:
  - app diagnostics smoke tests
  - proto diagnostics contract tests
  - gRPC diagnostics smoke tests
  - CLI/TUI diagnostics smoke tests

In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`, under Phase 5 key milestone documents, add:

- `2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md`

**Step 4: 跑外层回归**

Run:

```bash
cargo test -p zen-agent-app --test service_shell_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test --workspace
```

Expected: PASS with `p5-m2` phase marker and the new diagnostics surface.

**Step 5: 回写计划实际差异**

If implementation differs, update this plan with:

- actual proto message names
- actual CLI/TUI command names
- actual event limit defaults
- any TUI simplification made to keep the slice narrow
- any diagnostics field intentionally deferred

**实际实现差异（2026-05-05）：**

- app 层 `inspect_task(...)` 保持只读事实语义；对于 `tool:legacy.echo` 这类仍处于 `WAITING_APPROVAL` 的任务，不会伪造尚未执行的 `tool_calls`
- 因此 app / gRPC / CLI / TUI 的 task diagnostics 覆盖拆成两类：
  - 审批等待场景：验证 `latest_approval` 与 `task_events`
  - 已执行工具场景：验证 `tool_calls`
- 实际 CLI 命令名为 `inspect-session` 与 `inspect-task`
- 实际 CLI/TUI diagnostics 默认 `limit` 为 `12`
- TUI 维持静态三段式只读面板：
  - identity / lifecycle
  - budget 或 approval/background/tool summary
  - recent runtime/task events
- `RuntimeEventSnapshot` / `TaskEventSnapshot` 在 diagnostics reply 中不重复携带 `session_id` / `task_id`，消费者从上层 session/task 上下文读取关联对象

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/plans/v0.1/2026-05-05-p5-m2-operations-observability-diagnostics-surface-implementation-plan.md
git commit -m "docs: freeze p5 m2 diagnostics baseline"
```

## 完成定义

`P5-M2` 完成时，应同时满足：

- service phase marker 已进入 `p5-m2`
- health / version / session shell 继续成立，且 diagnostics surface 进入正式 supported RPC 列表
- session diagnostics 可以返回：
  - session snapshot
  - latest task / approval / background 摘要
  - budget usage
  - bounded runtime event history
- task diagnostics 可以返回：
  - task snapshot
  - task events
  - tool calls
  - latest approval
  - related background jobs
- CLI / TUI 具备正式只读 diagnostics 入口
- runtime / task persisted events 被正式定义为产品级日志 inspection 面
- budget usage、event counts、latest states 成为最小可回归的指标面
- baseline 文档、milestones 回链、roadmap 回链齐备

## 明确不在本计划中实现

- Prometheus metrics exporter
- OpenTelemetry tracing pipeline
- 外部日志聚合、文件日志轮转、全文检索
- 浏览器端 diagnostics console
- 自动告警、pager、SLO 管理
- 多租户 / namespace / operator cockpit
- deployment packaging 和安装器
- Python 旧路径 retirement
