# P2-M4 Resume And Interrupt Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在既有 `P2-M3` transcript + event-stream baseline 之上，建立 `zen-agent-service` 的单会话 `ResumeSession` / `InterruptSession` control-plane，使 session lifecycle 可以被后端持久化控制，thin clients 可以在断开后通过后端 snapshot + event delta 继续恢复读取。

**Architecture:** 本计划只服务于 `P2-M4`，因此不引入后台任务执行器、真正的 mid-flight token cancellation、approval queue、tool activity lane 或 scheduler。`InterruptSession` 在本阶段表示“把 session 置为不可继续提交新 turn 的后端持久化门控状态”，`ResumeSession` 表示“解除门控并允许后续 turn 继续”；前端 reconnect recovery 必须复用 `GetSession`、`GetSessionTranscript` 与 `WatchSessionEvents(after_sequence_no)`，不允许退回本地状态拼装。

**Tech Stack:** Rust workspace, tokio, tonic, tokio-stream, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, cargo test

## 当前代码基线

截至当前仓库 `P2-M3` 已落地状态：

- `SessionControl` 已暴露 `GetSessionShell`、`StartSession`、`GetSession`、`SubmitPrompt`、`GetSessionTranscript`、`WatchSessionEvents`
- transcript 已可从 `runtime_events` 生成，event stream 已可按 `sequence_no` 订阅
- thin clients 已可通过 control-plane 读取 transcript 与最小 event stream
- `SessionLifecycleState` 当前仍只有 `Idle`
- `RuntimeEventKind` 当前仍只有 `SessionStarted`、`UserPromptSubmitted`、`AssistantTurnCompleted`
- session store 目前只支持 `create_session()`、`get_session()`，还不能更新 lifecycle
- `SubmitPrompt` 还没有被 interrupt state gate 住
- 当前 reconnect 能力只靠调用方自行重连 endpoint，不存在显式的 session resume / interrupt contract

因此，`P2-M4` 的真实缺口不是新的聊天 loop，而是：

1. 把 `session lifecycle` 变成后端可持久化控制的状态机最小子集
2. 为 interrupt / resume 引入最小 runtime event facts
3. 在 gRPC 上开放 `InterruptSession` / `ResumeSession`
4. 让 thin clients 通过 control-plane 执行 interrupt / resume，并验证断开后能从后端继续恢复读取状态

## P2-M4 约束摘要

- `InterruptSession` / `ResumeSession` 必须是 service-owned control-plane 行为，不允许前端本地记忆 session gate 状态
- reconnect recovery 必须基于 `GetSession` + `GetSessionTranscript` + `WatchSessionEvents(after_sequence_no)` 组合完成
- 本计划中的 interrupt 只建立“持久化 gate + 生命周期事件”，不实现真正的 in-flight model cancellation
- `SubmitPrompt` 在 interrupted session 上必须失败，防止前端绕过 gate 继续推进 turn
- 不在本计划中实现 approval queue、task lifecycle、background job、scheduler 或多任务控制台
- 不在本计划中实现 durable subscription token；reconnect 继续使用 `sequence_no`

## 推荐切片

推荐把 `P2-M4` 落成 6 个窄任务：

1. 先用失败测试冻结 interrupt / resume / reconnect 的最小外显 contract
2. 再补 domain / ports，把 lifecycle transition 与 resume/interrupt events 变成一等对象
3. 再把 SQLite adapter 和 app service 扩展到 lifecycle persistence + submit gating
4. 再在 proto / gRPC 上增量开放 `InterruptSession` 与 `ResumeSession`
5. 最后让 CLI / TUI 消费新的 control-plane，并验证 reconnect recovery
6. 用文档和回归测试冻结 `P2-M4` 基线，为 `P2-M5` 收口提供稳定输入

### Task 1: 冻结 P2-M4 resume / interrupt / reconnect contract 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 app / proto / grpc / thin-client 的失败测试**

Representative tests:

```rust
// crates/zen-agent-app/tests/resume_interrupt_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn interrupt_session_persists_interrupted_state_and_emits_runtime_event() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let interrupted = service
        .interrupt_session(started.session_id.clone())
        .await?;
    let fetched = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");
    assert_eq!(fetched.lifecycle_state, "INTERRUPTED");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, "SessionInterrupted");
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/resume_interrupt_smoke.rs
#[tokio::test]
async fn interrupted_session_rejects_submit_prompt_until_resumed() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .interrupt_session(started.session_id.clone())
        .await?;

    let err = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await
        .expect_err("submit should be blocked while interrupted");
    assert!(err.to_string().contains("session interrupted"));

    let resumed = service
        .resume_session(started.session_id.clone())
        .await?;
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/service_shell_smoke.rs
#[test]
fn service_shell_reports_phase2_resume_interrupt_baseline() {
    let service = ServiceShellAppService::for_phase2_ready();
    let version = service.version();
    let shell = service.session_shell();

    assert_eq!(version.phase, "p2-m4");
    assert_eq!(shell.phase, "p2-m4");
    assert_eq!(
        shell.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
            "InterruptSession".to_owned(),
            "ResumeSession".to_owned(),
        ]
    );
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
#[test]
fn proto_exposes_phase2_resume_interrupt_contract() {
    let _ = std::any::type_name::<InterruptSessionRequest>();
    let _ = std::any::type_name::<InterruptSessionReply>();
    let _ = std::any::type_name::<ResumeSessionRequest>();
    let _ = std::any::type_name::<ResumeSessionReply>();
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p2-m4-resume-interrupt");
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_interrupt_session_blocks_submit_until_resume() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let interrupted = client
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");

    let err = client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
        })
        .await
        .expect_err("submit should fail while interrupted");
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);

    let resumed = client
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut operator = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;

    let started = operator
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
        })
        .await?
        .into_inner();

    operator
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;
    let interrupted = timeout(Duration::from_secs(2), stream.message()).await??.unwrap();
    assert_eq!(interrupted.event_type, "SessionInterrupted");
    let last_seen = interrupted.sequence_no;
    drop(stream);

    operator
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;

    let mut reconnect_stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: last_seen,
        })
        .await?
        .into_inner();
    let resumed = timeout(Duration::from_secs(2), reconnect_stream.message())
        .await??
        .unwrap();

    assert_eq!(resumed.event_type, "SessionResumed");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-cli/tests/cli_smoke.rs
#[tokio::test]
async fn interrupt_and_resume_commands_roundtrip_session_lifecycle() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let interrupted =
        zen_agent_cli::run_interrupt_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(interrupted.contains("INTERRUPTED"));
    assert!(interrupted.contains("SessionInterrupted"));

    let resumed =
        zen_agent_cli::run_resume_session_command(endpoint.clone(), session_id.clone()).await?;
    assert!(resumed.contains("IDLE"));
    assert!(resumed.contains("SessionResumed"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-tui/tests/tui_smoke.rs
#[tokio::test]
async fn reconnecting_tui_session_panel_reads_interrupted_state_from_backend() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    interrupt_session(endpoint.clone(), session_id.clone()).await?;

    let rendered =
        zen_agent_tui::run_session_once_for_test(endpoint.clone(), session_id, 72, 16).await?;

    assert!(rendered.contains("INTERRUPTED"));
    assert!(rendered.contains("SessionInterrupted"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_resume_interrupt_contract -- --exact`  
Expected: FAIL with unresolved generated types such as `InterruptSessionRequest` / `ResumeSessionRequest`.

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: FAIL because app service does not expose `interrupt_session()` or `resume_session()`.

Run: `cargo test -p zen-agent-service grpc_interrupt_session_blocks_submit_until_resume -- --exact`  
Expected: FAIL because `SessionControl` does not yet expose `InterruptSession`.

Run: `cargo test -p zen-agent-service grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor -- --exact`  
Expected: FAIL because runtime events do not yet include `SessionInterrupted` / `SessionResumed`.

**Step 3: 记录 P2-M4 的最小外显结果**

本任务结束前，测试中应当已经把下面这些结果固定下来：

- interrupt / resume 是新的后端 control-plane surface
- interrupted session 不能继续 `SubmitPrompt`
- reconnect recovery 继续以 `sequence_no` + persisted event log 为唯一事实源
- thin clients 的 session state 来自后端 snapshot，不来自本地 gate

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/resume_interrupt_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p2 m4 resume and interrupt contract"
```

### Task 2: 建立 lifecycle transition 与 resume/interrupt event contract

**Files:**
- Modify: `crates/zen-agent-domain/src/session.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Modify: `crates/zen-agent-domain/tests/session_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/src/session_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Modify: `crates/zen-agent-ports/tests/runtime_state_ports_smoke.rs`

**Step 1: 为 domain 增加最小 session lifecycle 子集**

`P2-M4` 建议只把 `SessionLifecycleState` 扩到：

```rust
pub enum SessionLifecycleState {
    Idle,
    Interrupted,
}
```

并保持：

- `Idle` -> `"IDLE"`
- `Interrupted` -> `"INTERRUPTED"`

本阶段不要提前引入 `Running`、`WaitingApproval`、`Completed`，因为当前同步 `SubmitPrompt` 还没有后台执行语义。

**Step 2: 为 runtime events 增加 interrupt / resume facts**

Add to `crates/zen-agent-domain/src/runtime_event.rs`:

```rust
pub enum RuntimeEventKind {
    SessionStarted,
    UserPromptSubmitted,
    AssistantTurnCompleted,
    SessionInterrupted,
    SessionResumed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInterruptedPayload {
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionResumedPayload {
    pub resumed_from: String,
}
```

建议 payload 维持最小但非空，便于后续文档和 stream 输出区分语义。

**Step 3: 为 session store 增加更新 contract**

Add to `crates/zen-agent-ports/src/session_store.rs`:

```rust
#[async_trait]
pub trait SessionStorePort: Send + Sync {
    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord>;
    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>>;
    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord>;
}
```

`P2-M4` 不需要 partial patch API。更新整个 `SessionRecord` 已足够支撑 lifecycle transition。

**Step 4: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain session_domain_smoke -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-domain runtime_event_domain_smoke -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-ports runtime_state_ports_smoke -- --exact`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p2 m4 lifecycle and interrupt event contracts"
```

### Task 3: 在 adapter + app 层实现 lifecycle persistence、submit gating 与 idempotent control

**Files:**
- Modify: `crates/zen-agent-adapters/src/sqlite/session_store.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_runtime_state_smoke.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: 先让 app resume / interrupt smoke 处于失败状态**

如果 Task 1 后还未单独验证：

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: FAIL because lifecycle transitions and gating are not implemented.

**Step 2: 让 SQLite session store 支持 update**

In `crates/zen-agent-adapters/src/sqlite/session_store.rs` implement:

```rust
async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord> {
    sqlx::query(
        r#"
        UPDATE sessions
        SET workspace_id = ?2, lifecycle_state = ?3, updated_at = ?4
        WHERE session_id = ?1
        "#,
    )
    .bind(session.session_id.0.to_string())
    .bind(session.workspace_id.clone())
    .bind(session.lifecycle_state.as_str())
    .bind(format_timestamp(session.updated_at)?)
    .execute(&self.pool)
    .await?;

    Ok(session)
}
```

并把 `parse_lifecycle_state()` 扩展到 `"INTERRUPTED"`。

**Step 3: 扩展 `SessionRuntimeAppService`**

新增最小结果对象：

```rust
pub struct InterruptSessionResult {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

pub type ResumeSessionResult = InterruptSessionResult;
```

新增方法：

- `interrupt_session(session_id)`：
  1. 读取 session
  2. 如果已 `INTERRUPTED`，直接返回当前 snapshot，不追加重复事件
  3. 否则更新 session 到 `Interrupted`
  4. 追加 `SessionInterrupted`
  5. 返回新 snapshot

- `resume_session(session_id)`：
  1. 读取 session
  2. 如果已 `IDLE`，直接返回当前 snapshot，不追加重复事件
  3. 否则更新 session 到 `Idle`
  4. 追加 `SessionResumed`
  5. 返回新 snapshot

同时修改 `submit_prompt()`：

```rust
if session.lifecycle_state == SessionLifecycleState::Interrupted {
    return Err(anyhow!("session interrupted"));
}
```

`P2-M4` 不要尝试实现“中断正在运行中的 provider call”。当前 gate 只控制“后续是否允许继续 turn”。

**Step 4: 让 service shell 反映 `P2-M4` readiness**

目标更新：

- `version().phase` 从 `p2-m3` 更新到 `p2-m4`
- `session_shell().phase` 从 `p2-m3` 更新到 `p2-m4`
- `supported_rpcs` 改为：
  `["GetSessionShell", "StartSession", "GetSession", "SubmitPrompt", "GetSessionTranscript", "WatchSessionEvents", "InterruptSession", "ResumeSession"]`

**Step 5: 运行 app 测试**

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`  
Expected: PASS with interrupted submit gating covered

Run: `cargo test -p zen-agent-app service_shell_reports_phase2_resume_interrupt_baseline -- --exact`  
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters crates/zen-agent-app
git commit -m "feat: add p2 m4 lifecycle persistence and submit gating"
```

### Task 4: 在 SessionControl 上增量开放 `InterruptSession` 与 `ResumeSession`

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`:

```proto
message InterruptSessionRequest {
  string session_id = 1;
}

message InterruptSessionReply {
  string session_id = 1;
  string lifecycle_state = 2;
  string workspace_id = 3;
  uint64 runtime_event_count = 4;
  string last_event_type = 5;
}

message ResumeSessionRequest {
  string session_id = 1;
}

message ResumeSessionReply {
  string session_id = 1;
  string lifecycle_state = 2;
  string workspace_id = 3;
  uint64 runtime_event_count = 4;
  string last_event_type = 5;
}

service SessionControl {
  rpc GetSessionShell(GetSessionShellRequest) returns (GetSessionShellReply);
  rpc StartSession(StartSessionRequest) returns (StartSessionReply);
  rpc GetSession(GetSessionRequest) returns (GetSessionReply);
  rpc SubmitPrompt(SubmitPromptRequest) returns (SubmitPromptReply);
  rpc GetSessionTranscript(GetSessionTranscriptRequest) returns (GetSessionTranscriptReply);
  rpc WatchSessionEvents(WatchSessionEventsRequest) returns (stream WatchSessionEventsReply);
  rpc InterruptSession(InterruptSessionRequest) returns (InterruptSessionReply);
  rpc ResumeSession(ResumeSessionRequest) returns (ResumeSessionReply);
}
```

**Step 2: 更新 proto smoke**

```rust
#[test]
fn proto_exposes_phase2_resume_interrupt_contract() {
    let _ = std::any::type_name::<InterruptSessionRequest>();
    let _ = std::any::type_name::<InterruptSessionReply>();
    let _ = std::any::type_name::<ResumeSessionRequest>();
    let _ = std::any::type_name::<ResumeSessionReply>();
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p2-m4-resume-interrupt");
}
```

**Step 3: 在 gRPC handler 中接入 app service**

Implementation requirements:

- `ControlPlaneGrpc` 继续复用 SQLite-backed `SessionRuntimeAppService`
- 新增 `interrupt_session()` handler，复用 app service lifecycle transition
- 新增 `resume_session()` handler，复用 app service lifecycle transition
- `SubmitPrompt` 在 app 返回 `session interrupted` 时映射成 `tonic::Code::FailedPrecondition`
- `WatchSessionEvents` 不需要改 streaming shape，但 reconnect smoke 应能观察到 `SessionInterrupted` / `SessionResumed`

建议错误映射：

```rust
fn map_submit_prompt_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "session not found" => tonic::Status::not_found("session not found"),
        "session interrupted" => tonic::Status::failed_precondition("session interrupted"),
        _ => tonic::Status::internal(error.to_string()),
    }
}
```

**Step 4: 运行 proto / grpc 测试**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_resume_interrupt_contract -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_interrupt_session_blocks_submit_until_resume -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor -- --exact`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service
git commit -m "feat: expose p2 m4 resume and interrupt control-plane"
```

### Task 5: 让 thin clients 消费 interrupt / resume control-plane，并验证 reconnect recovery

**Files:**
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先保留失败的 thin-client smoke**

Run: `cargo test -p zen-agent-cli interrupt_and_resume_commands_roundtrip_session_lifecycle -- --exact`  
Expected: FAIL because CLI does not yet expose interrupt/resume.

Run: `cargo test -p zen-agent-tui reconnecting_tui_session_panel_reads_interrupted_state_from_backend -- --exact`  
Expected: FAIL because TUI does not yet render session lifecycle from backend snapshot.

**Step 2: 为 CLI 增加 interrupt / resume 最小命令**

Suggested command surface:

```rust
enum Command {
    Status,
    Transcript { session_id: String },
    WatchEvents { session_id: String, #[arg(long, default_value_t = 2)] limit: usize },
    InterruptSession { session_id: String },
    ResumeSession { session_id: String },
}
```

Suggested client helpers:

- `interrupt_session(endpoint, session_id)`
- `resume_session(endpoint, session_id)`

建议最小输出：

```text
session_id: <uuid>
lifecycle_state: INTERRUPTED
last_event_type: SessionInterrupted
```

**Step 3: 为 TUI 增加最小 session panel**

`P2-M4` 的 TUI 目标不是完整 reconnect dashboard，而是证明：

- 同一 session 的 lifecycle state 来自后端
- 断开重连后依然能重新读取 session snapshot
- transcript 仍与 lifecycle view 共存

建议新增：

- `fetch_session_snapshot(endpoint, session_id)`
- `run_session_once_for_test(endpoint, session_id, width, height)`
- `render_session_to_string(session_snapshot, transcript_snapshot, width, height)`

Suggested UI direction:

```rust
Paragraph::new(format!(
    "session: {}\nstate: {}\nlast_event: {}",
    snapshot.session_id,
    snapshot.lifecycle_state,
    snapshot.last_event_type
))
```

并保留 transcript 列表，以证明 reconnect 后读取的是后端整体 session view。

**Step 4: 让状态面反映 `P2-M4`**

- `status` 输出与 dashboard smoke 预期改为 `phase: p2-m4`
- `supported_rpcs` 包含 `InterruptSession`、`ResumeSession`

**Step 5: 运行 thin-client smoke**

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 6: Commit**

```bash
git add bins/zen-agent-cli bins/zen-agent-tui
git commit -m "feat: add p2 m4 thin-client resume and interrupt surfaces"
```

### Task 6: 冻结 P2-M4 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-resume-and-interrupt-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P2-M4 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- session lifecycle gate 语义
- `InterruptSession` contract
- `ResumeSession` contract
- reconnect recovery 语义
- 本阶段不实现 mid-flight cancellation 的原因
- 明确后置到 `P2-M5` / `Phase 3+` 的内容
- 验收证据命令

Suggested sections:

```md
## What P2-M4 Establishes

- service-owned interrupt / resume control-plane
- persistent session lifecycle gate
- reconnect recovery from session snapshot + transcript + event delta
- interrupted session blocks new prompt submission
```

```md
## Still Deferred

- mid-flight provider cancellation
- approval queue
- tool activity lane
- task lifecycle
- background job scheduler
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md` 的 `P2-M4` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p2-m4-resume-and-interrupt-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-resume-and-interrupt-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 2` 条目下补一条 `P2-M4` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "InterruptSession|ResumeSession|SessionInterrupted|SessionResumed|reconnect recovery|session interrupted" bins crates docs/architecture`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "approval queue|task timeline|scheduler|background job|WaitingApproval|tool activity lane|multi-task" bins crates`  
Expected: only docs/placeholders if any; no real `Phase 3+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-resume-and-interrupt-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p2 m4 resume and interrupt baseline"
```

## 交付定义

完成本计划后，`P2-M4` 应具备以下可验收结果：

- `zen-agent-service` 已能持久化 interrupt / resume 的 session lifecycle gate
- interrupted session 已不能继续 `SubmitPrompt`
- `InterruptSession` / `ResumeSession` 已成为新的 control-plane surface
- thin clients 已能通过 control-plane 执行 interrupt / resume，并在断开后继续从后端恢复 session 读取
- reconnect recovery 仍然以 persisted session + transcript + runtime event log 为唯一事实源

## 非目标

- 不在本计划中实现真正的 model-call in-flight cancellation
- 不在本计划中实现 approval queue / task timeline
- 不在本计划中实现 background job / scheduler
- 不在本计划中实现多任务控制台
- 不在本计划中实现 durable stream cursor 或 ack 协议

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每一层都先写失败测试，再补最小实现
- `InterruptSession` / `ResumeSession` 保持 idempotent，避免重试或 reconnect 时重复追加事件
- reconnect recovery 继续建立在 `GetSession`、`GetSessionTranscript`、`WatchSessionEvents(after_sequence_no)` 之上，不要引入第二套恢复事实源
- 如果后续继续做 `P2-M5`，应把本计划产出的 lifecycle gate、resume/interrupt events 与 reconnect 语义视作 `Phase 2` 收口时必须被文档化和回归保护的稳定 contract
