# P2-M3 Transcript And Streaming Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在既有 `P2-M2` session/runtime event + synchronous `SubmitPrompt` 基线之上，建立 `zen-agent-service` 的第一条 transcript read-model 与 `WatchSessionEvents` server-streaming control-plane，使 thin clients 可以通过后端事实源读取 transcript，并订阅最小 runtime event stream。

**Architecture:** 本计划只服务于 `P2-M3`，因此不引入 token-level streaming、resume/interrupt、tool activity lane、approval queue 或后台任务调度。transcript 继续从 `runtime_events` 现投影生成，而不是提前落独立持久化表；`WatchSessionEvents` 则基于既有 persisted event log 做最小 delta stream，先证明“后端事件事实可订阅”，而不是一次性引入复杂 pubsub 基础设施。

**Tech Stack:** Rust workspace, tokio, tokio-stream, tonic, prost, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, cargo test

## 当前代码基线

截至当前仓库 `P2-M2` 已落地状态：

- `SessionControl` 已暴露 `GetSessionShell`、`StartSession`、`GetSession`、`SubmitPrompt`
- `SubmitPrompt` 已把 `UserPromptSubmitted` / `AssistantTurnCompleted` 写入 `runtime_events`
- app 层已能从 event log 重建 prompt messages，但还不能投影 transcript read model
- runtime event store 目前只支持 `list_session_events(session_id)`，不支持 sequence-based delta query
- `zen-agent-service` 还没有 transcript RPC，也没有 server-streaming event RPC
- `zen-agent-cli` / `zen-agent-tui` 仍然只消费 status snapshot，不读取 transcript，也不消费 event stream

因此，`P2-M3` 的真实缺口不是新的 LLM turn loop，而是：

1. 把 `runtime_events` 显式投影成后端 transcript read model
2. 为 persisted events 增加最小 delta 查询与 server-streaming surface
3. 在 gRPC 上开放 `GetSessionTranscript` / `WatchSessionEvents`
4. 让 thin clients 通过 control-plane 读取 transcript，并至少有一条最小前端路径能消费 event stream

## P2-M3 约束摘要

- transcript 必须来自 service 端对 `runtime_events` 的投影，不允许前端拼接本地 turn 事实
- `WatchSessionEvents` 只流转 persisted runtime events，不实现 token delta、partial assistant chunk 或 tool activity
- 不在本计划中实现 resume / interrupt / reconnect recovery
- 不在本计划中实现富文本 transcript、markdown renderer、approval lane、task timeline
- 不在本计划中引入独立消息总线、复杂 fanout hub 或新的长期投影存储

## 推荐切片

推荐把 `P2-M3` 落成 6 个窄任务：

1. 先用失败测试冻结 transcript + stream 的最小外显 contract
2. 再补 domain / ports，把 transcript read-model 与 sequence-based event delta query 变成一等对象
3. 再把 SQLite adapter 和 app service 扩展到 transcript projection + unseen-event query
4. 再在 proto / gRPC 上增量开放 `GetSessionTranscript` 与 `WatchSessionEvents`
5. 最后让 CLI / TUI 消费新的 transcript / stream control-plane surface
6. 用文档和回归测试冻结 `P2-M3` 基线，为 `P2-M4` resume/interrupt 打稳定入口

### Task 1: 冻结 P2-M3 transcript / stream contract 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/transcript_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 app / proto / grpc / thin-client 的失败测试**

Representative tests:

```rust
// crates/zen-agent-app/tests/transcript_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn get_session_transcript_projects_runtime_events_into_ordered_messages() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let transcript = service
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(transcript.session_id, started.session_id);
    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[0].text, "hello world");
    assert_eq!(transcript.items[1].role, "assistant");
    assert_eq!(transcript.items[1].text, "stub-echo: hello world");
    assert_eq!(transcript.runtime_event_count, 3);
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/transcript_smoke.rs
#[tokio::test]
async fn list_runtime_events_after_only_returns_unseen_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;

    let events = service
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(events.len(), 2);
    assert_eq!(events[0].event_kind, "UserPromptSubmitted");
    assert_eq!(events[1].event_kind, "AssistantTurnCompleted");
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/service_shell_smoke.rs
#[test]
fn service_shell_reports_phase2_transcript_and_stream_baseline() {
    let service = ServiceShellAppService::for_phase2_ready();
    let version = service.version();
    let shell = service.session_shell();

    assert_eq!(version.phase, "p2-m3");
    assert_eq!(shell.phase, "p2-m3");
    assert_eq!(
        shell.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
        ]
    );
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
#[test]
fn proto_exposes_phase2_transcript_and_stream_contract() {
    let _ = std::any::type_name::<GetSessionTranscriptRequest>();
    let _ = std::any::type_name::<GetSessionTranscriptReply>();
    let _ = std::any::type_name::<WatchSessionEventsRequest>();
    let _ = std::any::type_name::<WatchSessionEventsReply>();
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p2-m3-transcript-stream");
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_get_session_transcript_returns_backend_projected_messages() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client.start_session(StartSessionRequest {}).await?.into_inner();
    client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
        })
        .await?;

    let transcript = client
        .get_session_transcript(GetSessionTranscriptRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[1].role, "assistant");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_watch_session_events_streams_new_persisted_runtime_events() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut submitter = SessionControlClient::connect(endpoint.clone()).await?;

    let started = submitter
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

    submitter
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
        })
        .await?;

    let first = timeout(Duration::from_secs(2), stream.message()).await??.unwrap();
    let second = timeout(Duration::from_secs(2), stream.message()).await??.unwrap();

    assert_eq!(first.event_type, "UserPromptSubmitted");
    assert_eq!(second.event_type, "AssistantTurnCompleted");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-cli/tests/cli_smoke.rs
#[tokio::test]
async fn transcript_command_prints_backend_owned_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = seed_single_turn(endpoint.clone()).await?;

    let output = zen_agent_cli::run_transcript_command(endpoint.clone(), session_id).await?;

    assert!(output.contains("user: hello world"));
    assert!(output.contains("assistant: stub-echo: hello world"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-cli/tests/cli_smoke.rs
#[tokio::test]
async fn watch_events_command_prints_streamed_runtime_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;

    let watch_task = tokio::spawn(zen_agent_cli::run_watch_events_command(
        endpoint.clone(),
        session_id.clone(),
        2,
    ));
    submit_prompt(endpoint.clone(), session_id.clone(), "hello world").await?;
    let output = watch_task.await??;

    assert!(output.contains("UserPromptSubmitted"));
    assert!(output.contains("AssistantTurnCompleted"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

```rust
// bins/zen-agent-tui/tests/tui_smoke.rs
#[tokio::test]
async fn tui_transcript_screen_renders_backend_owned_messages() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = seed_single_turn(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_transcript_once_for_test(
        endpoint.clone(),
        session_id,
        72,
        16,
    )
    .await?;

    assert!(rendered.contains("hello world"));
    assert!(rendered.contains("stub-echo: hello world"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_transcript_and_stream_contract -- --exact`  
Expected: FAIL with unresolved generated types such as `GetSessionTranscriptRequest` / `WatchSessionEventsRequest`.

Run: `cargo test -p zen-agent-app --test transcript_smoke`  
Expected: FAIL because app service does not expose `get_session_transcript()` or `list_runtime_events_after()`.

Run: `cargo test -p zen-agent-service grpc_get_session_transcript_returns_backend_projected_messages -- --exact`  
Expected: FAIL because `SessionControl` does not yet expose `GetSessionTranscript`.

Run: `cargo test -p zen-agent-service grpc_watch_session_events_streams_new_persisted_runtime_events -- --exact`  
Expected: FAIL because `WatchSessionEvents` does not yet exist.

**Step 3: 记录 P2-M3 的最小外显结果**

本任务结束前，测试中应当已经把下面这些结果固定下来：

- transcript 可以从后端 persisted event log 投影出来
- `WatchSessionEvents` 可以流出新的 persisted runtime events
- thin clients 通过 control-plane 读取 transcript / stream，而不是本地组装事实
- `GetSessionShell` 报告 transcript / stream 已成为受支持 RPC

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/transcript_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p2 m3 transcript and stream contract"
```

### Task 2: 建立 transcript read-model 与 event delta query contract

**Files:**
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/src/transcript.rs`
- Create: `crates/zen-agent-domain/tests/transcript_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Modify: `crates/zen-agent-ports/src/runtime_event_store.rs`
- Modify: `crates/zen-agent-ports/tests/runtime_state_ports_smoke.rs`

**Step 1: 为 domain 增加最小 transcript read-model**

```rust
// crates/zen-agent-domain/src/transcript.rs
use time::OffsetDateTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptItemRole {
    User,
    Assistant,
}

impl TranscriptItemRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptItem {
    pub sequence_no: i64,
    pub role: TranscriptItemRole,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: OffsetDateTime,
}
```

**Step 2: 为 runtime event store 增加 sequence-based delta query**

```rust
// crates/zen-agent-ports/src/runtime_event_store.rs
#[async_trait]
pub trait RuntimeEventStorePort: Send + Sync {
    async fn append_event(&self, event: RuntimeEventRecord) -> Result<RuntimeEventRecord>;
    async fn list_session_events(&self, session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>>;
    async fn list_session_events_after(
        &self,
        session_id: &SessionId,
        after_sequence_no: i64,
    ) -> Result<Vec<RuntimeEventRecord>>;
}
```

`P2-M3` 不需要更复杂的 stream cursor、ack 机制或 durable subscription token。只要能按 `sequence_no` 拉取“未见事件”即可。

**Step 3: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain transcript_domain_smoke -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-ports runtime_state_ports_smoke -- --exact`  
Expected: PASS

**Step 4: Commit**

```bash
git add crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p2 m3 transcript contracts"
```

### Task 3: 在 adapter + app 层组装 transcript projection 与 unseen-event query

**Files:**
- Modify: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/src/transcript_projection.rs`
- Create: `crates/zen-agent-app/tests/transcript_smoke.rs`

**Step 1: 先让 app transcript smoke 处于失败状态**

如果 Task 1 后还未单独验证：

Run: `cargo test -p zen-agent-app --test transcript_smoke`  
Expected: FAIL because transcript projection methods and delta query are not implemented.

**Step 2: 让 SQLite runtime event store 支持 after-sequence 查询**

```rust
// crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs
async fn list_session_events_after(
    &self,
    session_id: &SessionId,
    after_sequence_no: i64,
) -> Result<Vec<RuntimeEventRecord>> {
    let rows = sqlx::query(
        r#"
        SELECT event_id, session_id, sequence_no, event_kind, payload_json, recorded_at
        FROM runtime_events
        WHERE session_id = ?1 AND sequence_no > ?2
        ORDER BY sequence_no ASC
        "#,
    )
    .bind(session_id.0.to_string())
    .bind(after_sequence_no)
    .fetch_all(&self.pool)
    .await?;

    rows.into_iter().map(map_event_row).collect()
}
```

**Step 3: 新建 transcript projection helper**

```rust
// crates/zen-agent-app/src/transcript_projection.rs
use anyhow::Result;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, RuntimeEventKind, RuntimeEventRecord, TranscriptItem,
    TranscriptItemRole, UserPromptSubmittedPayload,
};

pub fn project_transcript(events: &[RuntimeEventRecord]) -> Result<Vec<TranscriptItem>> {
    let mut items = Vec::new();

    for event in events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                items.push(TranscriptItem {
                    sequence_no: event.sequence_no,
                    role: TranscriptItemRole::User,
                    text: payload.prompt_text,
                    source_event_type: event.event_kind.as_str().to_owned(),
                    recorded_at: event.recorded_at,
                });
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                items.push(TranscriptItem {
                    sequence_no: event.sequence_no,
                    role: TranscriptItemRole::Assistant,
                    text: payload.assistant_text,
                    source_event_type: event.event_kind.as_str().to_owned(),
                    recorded_at: event.recorded_at,
                });
            }
        }
    }

    Ok(items)
}
```

**Step 4: 扩展 `SessionRuntimeAppService`**

增加最小结果对象：

```rust
pub struct SessionTranscriptItemSnapshot {
    pub sequence_no: i64,
    pub role: String,
    pub text: String,
    pub source_event_type: String,
    pub recorded_at: String,
}

pub struct SessionTranscriptSnapshot {
    pub session_id: String,
    pub items: Vec<SessionTranscriptItemSnapshot>,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

pub struct RuntimeEventDeltaSnapshot {
    pub sequence_no: i64,
    pub event_kind: String,
    pub payload_json: String,
    pub recorded_at: String,
}
```

新增方法：

- `get_session_transcript(session_id)`：
  1. 读取 session
  2. 列出 session events
  3. 调用 `project_transcript()`
  4. 返回 transcript snapshot

- `list_runtime_events_after(session_id, after_sequence_no)`：
  1. 校验 session 存在
  2. 调用 store 的 `list_session_events_after()`
  3. 返回最小 event delta snapshots

**Step 5: 让 service shell 反映 `P2-M3` readiness**

目标更新：

- `version().phase` 从 `p2-m2` 更新到 `p2-m3`
- `session_shell().phase` 从 `p2-m2` 更新到 `p2-m3`
- `supported_rpcs` 改为：
  `["GetSessionShell", "StartSession", "GetSession", "SubmitPrompt", "GetSessionTranscript", "WatchSessionEvents"]`

**Step 6: 运行 app 测试**

Run: `cargo test -p zen-agent-app --test transcript_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-app service_shell_reports_phase2_transcript_and_stream_baseline -- --exact`  
Expected: PASS

**Step 7: Commit**

```bash
git add crates/zen-agent-adapters crates/zen-agent-app
git commit -m "feat: add p2 m3 transcript projection app service"
```

### Task 4: 在 SessionControl 上增量开放 transcript 与 stream surfaces

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`:

```proto
message GetSessionTranscriptRequest {
  string session_id = 1;
}

message TranscriptItem {
  uint64 sequence_no = 1;
  string role = 2;
  string text = 3;
  string source_event_type = 4;
  string recorded_at = 5;
}

message GetSessionTranscriptReply {
  string session_id = 1;
  repeated TranscriptItem items = 2;
  uint64 runtime_event_count = 3;
  string last_event_type = 4;
}

message WatchSessionEventsRequest {
  string session_id = 1;
  uint64 after_sequence_no = 2;
}

message WatchSessionEventsReply {
  string session_id = 1;
  uint64 sequence_no = 2;
  string event_type = 3;
  string payload_json = 4;
  string recorded_at = 5;
}

service SessionControl {
  rpc GetSessionShell(GetSessionShellRequest) returns (GetSessionShellReply);
  rpc StartSession(StartSessionRequest) returns (StartSessionReply);
  rpc GetSession(GetSessionRequest) returns (GetSessionReply);
  rpc SubmitPrompt(SubmitPromptRequest) returns (SubmitPromptReply);
  rpc GetSessionTranscript(GetSessionTranscriptRequest) returns (GetSessionTranscriptReply);
  rpc WatchSessionEvents(WatchSessionEventsRequest) returns (stream WatchSessionEventsReply);
}
```

**Step 2: 更新 proto smoke**

```rust
#[test]
fn proto_exposes_phase2_transcript_and_stream_contract() {
    let _ = std::any::type_name::<GetSessionTranscriptRequest>();
    let _ = std::any::type_name::<GetSessionTranscriptReply>();
    let _ = std::any::type_name::<WatchSessionEventsRequest>();
    let _ = std::any::type_name::<WatchSessionEventsReply>();
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p2-m3-transcript-stream");
}
```

**Step 3: 在 gRPC handler 中接入 app service**

Implementation requirements:

- `ControlPlaneGrpc` 继续复用 SQLite-backed `SessionRuntimeAppService`
- 新增 `get_session_transcript()` handler，复用 app service transcript snapshot
- 新增 `watch_session_events()` server-streaming handler
- `WatchSessionEvents` 最小实现允许：
  1. 先校验 session 存在
  2. 先补发 `after_sequence_no` 之后已持久化的历史事件
  3. 再用 `tokio::time::interval` / `sleep` 轮询新的 persisted events
  4. 客户端断开后停止流

Suggested streaming shape:

```rust
type WatchSessionEventsStream =
    Pin<Box<dyn Stream<Item = Result<WatchSessionEventsReply, tonic::Status>> + Send>>;
```

建议使用 `tokio::sync::mpsc` + `tokio_stream::wrappers::ReceiverStream`，避免一次性引入共享 broadcast hub。`P2-M3` 只需要证明 control-plane streaming seam 成立。

**Step 4: 运行 proto / grpc 测试**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_transcript_and_stream_contract -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_get_session_transcript_returns_backend_projected_messages -- --exact`  
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_watch_session_events_streams_new_persisted_runtime_events -- --exact`  
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service
git commit -m "feat: expose p2 m3 transcript and stream control-plane"
```

### Task 5: 让 thin clients 消费 transcript / stream control-plane

**Files:**
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先保留失败的 thin-client smoke**

Run: `cargo test -p zen-agent-cli transcript_command_prints_backend_owned_transcript -- --exact`  
Expected: FAIL because CLI only supports `status`.

Run: `cargo test -p zen-agent-tui tui_transcript_screen_renders_backend_owned_messages -- --exact`  
Expected: FAIL because TUI only renders status shell.

**Step 2: 为 CLI 增加 transcript / watch-events 最小命令**

Suggested command surface:

```rust
enum Command {
    Status,
    Transcript {
        session_id: String,
    },
    WatchEvents {
        session_id: String,
        #[arg(long, default_value_t = 2)]
        limit: usize,
    },
}
```

Suggested client helpers:

- `fetch_session_transcript(endpoint, session_id)`
- `watch_session_events_until(endpoint, session_id, after_sequence_no, limit)`

`WatchEvents` 命令只做最小可测输出，不实现 reconnect loop、interactive cancel 或实时 UI：

```text
2 UserPromptSubmitted {"prompt_text":"hello world"}
3 AssistantTurnCompleted {"assistant_text":"stub-echo: hello world"}
```

**Step 3: 为 TUI 增加 transcript snapshot 读取与渲染**

`P2-M3` 的 TUI 目标只需要“看见 transcript”，不需要完整 live stream dashboard。建议最小化为：

- `run_transcript_once_for_test(endpoint, session_id, width, height)`
- `render_transcript_to_string(snapshot, width, height)`
- 新增 transcript panel，显示 role + text 列表

Suggested UI direction:

```rust
Paragraph::new(
    transcript.items
        .iter()
        .map(|item| format!("{}: {}", item.role, item.text))
        .collect::<Vec<_>>()
        .join("\n")
)
```

**Step 4: 让状态面反映 `P2-M3`**

- `status` 输出与 dashboard smoke 预期改为 `phase: p2-m3`
- `supported_rpcs` 包含 `GetSessionTranscript`、`WatchSessionEvents`

**Step 5: 运行 thin-client smoke**

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

**Step 6: Commit**

```bash
git add bins/zen-agent-cli bins/zen-agent-tui
git commit -m "feat: add p2 m3 thin-client transcript surfaces"
```

### Task 6: 冻结 P2-M3 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-transcript-and-streaming-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P2-M3 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- transcript projection 语义
- `GetSessionTranscript` contract
- `WatchSessionEvents` contract
- polling-based stream baseline 的约束
- 明确后置到 `P2-M4+` 的内容
- 验收证据命令

Suggested sections:

```md
## What P2-M3 Establishes

- service-owned transcript projection from runtime events
- server-streaming runtime event subscription
- thin-client transcript consumption through control-plane
- persisted event log as the only source for transcript / stream facts
```

```md
## Still Deferred

- token streaming
- resume / interrupt
- reconnect recovery
- tool activity lane
- approval queue
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md` 的 `P2-M3` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p2-m3-transcript-and-streaming-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-transcript-and-streaming-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 2` 条目下补一条 `P2-M3` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`  
Expected: PASS

Run: `cargo check --workspace`  
Expected: PASS

Run: `cargo test -p zen-agent-app --test transcript_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-cli --test cli_smoke`  
Expected: PASS

Run: `cargo test -p zen-agent-tui --test tui_smoke`  
Expected: PASS

Run: `cargo test --workspace`  
Expected: PASS

Run: `rg -n "GetSessionTranscript|WatchSessionEvents|TranscriptItem|transcript projection|streaming baseline" bins crates docs/architecture`  
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "ResumeSession|InterruptSession|approval|tool activity lane|task timeline|scheduler|background job|token stream" bins crates`  
Expected: only docs/placeholders if any; no real `P2-M4+` or `Phase 3+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-transcript-and-streaming-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p2 m3 transcript and streaming baseline"
```

## 交付定义

完成本计划后，`P2-M3` 应具备以下可验收结果：

- `zen-agent-service` 已能把 persisted `runtime_events` 投影成 session transcript
- `GetSessionTranscript` 已成为新的只读 control-plane surface
- `WatchSessionEvents` 已能订阅新的 persisted runtime events
- thin clients 已通过 control-plane 看见 transcript，且至少有一条最小前端路径能消费 event stream
- transcript 与 stream 都以 service-owned event log 为唯一事实源

## 非目标

- 不在本计划中实现 token-level streaming
- 不在本计划中实现 resume / interrupt
- 不在本计划中实现 reconnect recovery / durable cursor
- 不在本计划中实现 tool activity lane、approval queue、task timeline
- 不在本计划中实现后台 job、scheduler 或多任务 control-plane

## 执行方式建议

- 严格按 `superpowers:executing-plans` 逐任务推进，每一层都先写失败测试，再补最小实现
- `WatchSessionEvents` 只证明最小 persisted-event streaming seam，不要把它提前扩成通用活动总线
- 如果后续继续做 `P2-M4`，必须以本计划产出的 transcript / event-stream surfaces 为唯一 resume/reconnect 输入，而不是让前端重新回到本地状态拼装
