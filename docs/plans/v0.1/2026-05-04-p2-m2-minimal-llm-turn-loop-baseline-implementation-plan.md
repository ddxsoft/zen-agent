# P2-M2 Minimal LLM Turn Loop Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在既有 `P2-M1` persisted session/runtime event 基线之上，建立 `zen-agent-service` 的第一条最小单轮 `SubmitPrompt` 聊天回合，使 service 可以在已存在 session 上完成一次 user -> assistant 同步回合，并把该回合继续写回后端 `runtime_events`。

**Architecture:** 本计划只服务于 `P2-M2`，因此不引入 transcript read model、streaming、resume/interrupt 或真实多 provider HTTP 集成。`SubmitPrompt` 只走同步 request/response 路径：先向 event log 追加 `UserPromptSubmitted`，再从既有 `runtime_events` 重建最小 prompt messages，调用一个可替换的 `ChatModelPort`，最后将 assistant 回复作为 `AssistantTurnCompleted` 事件持久化并直接返回给 gRPC caller。为了把范围锁死，本阶段用一个 deterministic stub adapter 证明 provider seam 和 turn loop 结构成立，把真实 OpenAI/Anthropic 网络接入留给后续增量。

**Tech Stack:** Rust workspace, tokio, tonic, prost, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, cargo test

## 当前代码基线

截至当前仓库实现状态：

- `P2-M1` 已完成，`sessions` / `runtime_events` 已可在 SQLite 中端到端工作。
- `SessionRuntimeAppService` 已支持 `start_session()` / `get_session()`，但还不支持 prompt submission。
- `RuntimeEventKind` 目前只有 `SessionStarted`。
- `zen-agent-ports` 目前只有 session/event persistence ports，还没有 model/provider 端口。
- `zen-agent-adapters` 目前只有 SQLite runtime state store，还没有任何 LLM adapter。
- `zenagent.control.v1` 当前只暴露 `HealthControl.Check`、`RuntimeControl.GetVersion`、`SessionControl.GetSessionShell`、`SessionControl.StartSession`、`SessionControl.GetSession`。
- `zen-agent-cli` / `zen-agent-tui` 仍只消费 status shell，不驱动 prompt submission。

因此，`P2-M2` 的真实缺口不是 transcript 或 streaming，而是：

1. 定义最小内部消息格式与 chat-model port。
2. 在 event log 之上实现最小 prompt assembly。
3. 在 app/service 层补齐同步单轮 `SubmitPrompt`。
4. 把 `SubmitPrompt` 作为新的 persisted session control-plane surface 暴露出去。

## P2-M2 约束摘要

- 只证明同步单轮 `SubmitPrompt` 回合，不证明 transcript read model。
- provider adapter 只需要消费最小内部消息格式，不需要接入真实外部 API。
- assistant 回复可以直接通过 `SubmitPromptReply` 返回，但不提前扩展成 transcript RPC。
- prompt context 只能来自 service 端 runtime event store，不允许前端拼接本地事实。
- 不在本计划中实现 streaming、resume、interrupt、tool calling、memory 注入或多 provider 选择。

## 推荐切片

推荐把 `P2-M2` 落成 6 个窄任务：

1. 先用失败测试冻结 `SubmitPrompt` 的最小外显 contract。
2. 再补 domain + ports，把内部消息格式和 chat-model seam 变成一等对象。
3. 再补一个 deterministic stub chat model adapter，保证 provider seam 可执行。
4. 再把 event-backed prompt assembly 和同步 turn loop 组装进 app service。
5. 最后在 gRPC 上增量开放 `SubmitPrompt`，并让 `GetSessionShell` / `version` 反映 `p2-m2` 状态。
6. 用文档和回归测试冻结 `P2-M2` 基线，为 `P2-M3` transcript/streaming 打稳定入口。

### Task 1: 冻结 P2-M2 turn loop contract 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 proto / gRPC / app 层的失败测试**

Representative tests:

```rust
// crates/zen-agent-app/tests/submit_prompt_smoke.rs
use anyhow::Result;

#[tokio::test]
async fn submit_prompt_appends_turn_events_and_returns_assistant_reply() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(started.session_id.clone(), "hello world".to_owned())
        .await?;
    let fetched = service.get_session(started.session_id.clone()).await?;

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert_eq!(reply.runtime_event_count, 3);
    assert_eq!(reply.last_event_type.as_deref(), Some("AssistantTurnCompleted"));
    assert_eq!(fetched.unwrap().runtime_event_count, 3);
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/service_shell_smoke.rs
#[test]
fn service_shell_reports_phase2_turn_loop_baseline() {
    let service = ServiceShellAppService::for_phase2_ready();
    let version = service.version();
    let shell = service.session_shell();

    assert_eq!(version.phase, "p2-m2");
    assert_eq!(shell.phase, "p2-m2");
    assert_eq!(
        shell.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
        ]
    );
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_submit_prompt_runs_single_turn_over_persisted_session() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client.start_session(StartSessionRequest {}).await?.into_inner();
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

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert_eq!(reply.runtime_event_count, 3);
    assert_eq!(fetched.runtime_event_count, 3);
    assert_eq!(fetched.last_event_type, "AssistantTurnCompleted");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_turn_loop_contract -- --exact`
Expected: FAIL with unresolved generated types such as `SubmitPromptRequest` / `SubmitPromptReply`.

Run: `cargo test -p zen-agent-app submit_prompt_appends_turn_events_and_returns_assistant_reply -- --exact`
Expected: FAIL because app service does not expose `submit_prompt()` and does not yet have a model adapter.

Run: `cargo test -p zen-agent-service grpc_submit_prompt_runs_single_turn_over_persisted_session -- --exact`
Expected: FAIL because `SessionControl` still does not expose `SubmitPrompt`.

**Step 3: 记录 `P2-M2` contract 的最小外显结果**

本任务结束前，测试中应当已经把下面这些结果固定下来：

- service 端可以向既有 session 提交 prompt
- 一次提交至少写入两条新 event：`UserPromptSubmitted` 与 `AssistantTurnCompleted`
- assistant 回复可通过同步 `SubmitPromptReply` 返回
- `GetSessionShell` 报告 `SubmitPrompt` 已成为受支持 RPC

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/submit_prompt_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p2 m2 turn loop contract"
```

### Task 2: 建立最小内部消息格式与 chat-model ports contract

**Files:**
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Create: `crates/zen-agent-domain/src/llm.rs`
- Create: `crates/zen-agent-domain/tests/llm_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/src/chat_model.rs`
- Create: `crates/zen-agent-ports/tests/chat_model_port_smoke.rs`

**Step 1: 为 domain 增加最小消息与 payload 对象**

```rust
// crates/zen-agent-domain/src/llm.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelMessageRole {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelMessage {
    pub role: ModelMessageRole,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionRequest {
    pub messages: Vec<ModelMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionResult {
    pub assistant_message: ModelMessage,
}
```

```rust
// crates/zen-agent-domain/src/runtime_event.rs
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeEventKind {
    SessionStarted,
    UserPromptSubmitted,
    AssistantTurnCompleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPromptSubmittedPayload {
    pub prompt_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantTurnCompletedPayload {
    pub assistant_text: String,
}
```

**Step 2: 增加最小 chat-model port**

```rust
// crates/zen-agent-ports/src/chat_model.rs
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult};

#[async_trait]
pub trait ChatModelPort: Send + Sync {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult>;
}
```

**Step 3: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain llm_domain_smoke -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-ports chat_model_port_smoke -- --exact`
Expected: PASS

**Step 4: Commit**

```bash
git add crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p2 m2 chat model contracts"
```

### Task 3: 实现 deterministic stub chat model adapter

**Files:**
- Modify: `crates/zen-agent-adapters/Cargo.toml`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/src/llm/mod.rs`
- Create: `crates/zen-agent-adapters/src/llm/stub_chat_model.rs`
- Create: `crates/zen-agent-adapters/tests/stub_chat_model_smoke.rs`

**Step 1: 先写失败的 adapter smoke**

```rust
// crates/zen-agent-adapters/tests/stub_chat_model_smoke.rs
#[tokio::test]
async fn stub_chat_model_returns_deterministic_assistant_reply() -> Result<()> {
    let model = StubChatModel::default();
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![
                ModelMessage {
                    role: ModelMessageRole::System,
                    content: "system".to_owned(),
                },
                ModelMessage {
                    role: ModelMessageRole::User,
                    content: "hello world".to_owned(),
                },
            ],
        })
        .await?;

    assert_eq!(reply.assistant_message.role, ModelMessageRole::Assistant);
    assert_eq!(reply.assistant_message.content, "stub-echo: hello world");
    Ok(())
}
```

**Step 2: 实现最小 stub adapter**

```rust
// crates/zen-agent-adapters/src/llm/stub_chat_model.rs
#[derive(Debug, Default, Clone)]
pub struct StubChatModel;

#[async_trait]
impl ChatModelPort for StubChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == ModelMessageRole::User)
            .map(|item| item.content.clone())
            .unwrap_or_default();

        Ok(ChatCompletionResult {
            assistant_message: ModelMessage {
                role: ModelMessageRole::Assistant,
                content: format!("stub-echo: {prompt}"),
            },
        })
    }
}
```

**Step 3: 运行 adapter smoke**

Run: `cargo test -p zen-agent-adapters stub_chat_model_returns_deterministic_assistant_reply -- --exact`
Expected: PASS

**Step 4: Commit**

```bash
git add crates/zen-agent-adapters
git commit -m "feat: add stub chat model adapter"
```

### Task 4: 组装 app 层同步 turn loop，并继续以 runtime events 作为事实源

**Files:**
- Modify: `crates/zen-agent-app/Cargo.toml`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

**Step 1: 先写失败的 app turn-loop 测试**

Add a second app smoke:

```rust
#[tokio::test]
async fn submit_prompt_rebuilds_history_from_runtime_events() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let first = service
        .submit_prompt(started.session_id.clone(), "first".to_owned())
        .await?;
    let second = service
        .submit_prompt(started.session_id.clone(), "second".to_owned())
        .await?;

    assert_eq!(first.assistant_text, "stub-echo: first");
    assert_eq!(second.assistant_text, "stub-echo: second");
    assert_eq!(second.runtime_event_count, 5);
    assert_eq!(second.last_event_type.as_deref(), Some("AssistantTurnCompleted"));
    Ok(())
}
```

**Step 2: 为 app service 增加 submit-prompt result 与 prompt assembly helper**

```rust
// crates/zen-agent-app/src/prompt_assembly.rs
pub fn assemble_turn_messages(
    workspace_id: &str,
    prior_events: &[RuntimeEventRecord],
    new_prompt: &str,
) -> anyhow::Result<Vec<ModelMessage>> {
    let mut messages = vec![ModelMessage {
        role: ModelMessageRole::System,
        content: format!("You are zen-agent operating in workspace `{workspace_id}`."),
    }];

    for event in prior_events {
        match event.event_kind {
            RuntimeEventKind::SessionStarted => {}
            RuntimeEventKind::UserPromptSubmitted => {
                let payload: UserPromptSubmittedPayload =
                    serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage {
                    role: ModelMessageRole::User,
                    content: payload.prompt_text,
                });
            }
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                messages.push(ModelMessage {
                    role: ModelMessageRole::Assistant,
                    content: payload.assistant_text,
                });
            }
        }
    }

    messages.push(ModelMessage {
        role: ModelMessageRole::User,
        content: new_prompt.to_owned(),
    });

    Ok(messages)
}
```

**Step 3: 扩展 `SessionRuntimeAppService`**

Implementation requirements:

- 将 `SessionRuntimeAppService` 扩展为同时持有 `ChatModelPort`
- `build_sqlite_backed_app_service()` 默认接 `StubChatModel`
- 增加 `SubmitPromptResult`
- 新增 `submit_prompt(session_id, prompt_text)`：
  1. 读取 session
  2. 列出既有 events
  3. 追加 `UserPromptSubmitted`
  4. 从 events 组装最小 messages
  5. 调用 `ChatModelPort.complete()`
  6. 追加 `AssistantTurnCompleted`
  7. 返回 assistant text 与更新后的 event count

Suggested result shape:

```rust
pub struct SubmitPromptResult {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}
```

**Step 4: 让 service shell 反映真实 `P2-M2` readiness**

目标更新：

- `version().phase` 从 `p2-m1` 更新到 `p2-m2`
- `session_shell().phase` 从 `p2-m1` 更新到 `p2-m2`
- `session_shell().supported_rpcs` 改为 `["GetSessionShell", "StartSession", "GetSession", "SubmitPrompt"]`

**Step 5: 运行 app 测试**

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`
Expected: PASS

Run: `cargo test -p zen-agent-app service_shell_reports_phase2_turn_loop_baseline -- --exact`
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-app
git commit -m "feat: add p2 m2 synchronous turn loop app service"
```

### Task 5: 在既有 SessionControl 上增量扩展 SubmitPrompt

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`:

```proto
message SubmitPromptRequest {
  string session_id = 1;
  string prompt_text = 2;
}

message SubmitPromptReply {
  string session_id = 1;
  string lifecycle_state = 2;
  string workspace_id = 3;
  string assistant_text = 4;
  uint64 runtime_event_count = 5;
  string last_event_type = 6;
}

service SessionControl {
  rpc GetSessionShell(GetSessionShellRequest) returns (GetSessionShellReply);
  rpc StartSession(StartSessionRequest) returns (StartSessionReply);
  rpc GetSession(GetSessionRequest) returns (GetSessionReply);
  rpc SubmitPrompt(SubmitPromptRequest) returns (SubmitPromptReply);
}
```

**Step 2: 更新 proto smoke**

```rust
#[test]
fn proto_exposes_phase2_turn_loop_contract() {
    let _ = std::any::type_name::<SubmitPromptRequest>();
    let _ = std::any::type_name::<SubmitPromptReply>();
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p2-m2-turn-loop");
}
```

**Step 3: 在 gRPC handler 中接入 app service**

Implementation requirements:

- `ControlPlaneGrpc` 继续复用 SQLite-backed `SessionRuntimeAppService`
- 新增 `submit_prompt()` handler 调用 app service
- `SubmitPrompt` 对不存在 session 返回 `tonic::Status::not_found`
- `check()` / `get_version()` / `get_session_shell()` / `start_session()` / `get_session()` 保持兼容

**Step 4: 让 CLI / TUI status smoke 反映新 runtime shell 状态**

`bins/zen-agent-cli` 与 `bins/zen-agent-tui` 暂时仍不新增 prompt 命令或 transcript UI，但现有状态输出应更新为：

- `phase: p2-m2`
- `supported_rpcs: GetSessionShell,StartSession,GetSession,SubmitPrompt`

**Step 5: 运行 proto / grpc / thin-client smoke**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_turn_loop_contract -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_submit_prompt_runs_single_turn_over_persisted_session -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-cli status_command_reports_runtime_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_dashboard_reports_runtime_snapshot -- --exact`
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service bins/zen-agent-cli bins/zen-agent-tui
git commit -m "feat: expose p2 m2 submit prompt control-plane"
```

### Task 6: 冻结 P2-M2 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-minimal-turn-loop-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P2-M2 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- `SubmitPrompt` 的同步回合语义
- 最小内部消息格式与 `ChatModelPort`
- stub adapter 的角色与约束
- `UserPromptSubmitted` / `AssistantTurnCompleted` event 写入规则
- 明确后置到 `P2-M3+` 的内容
- 验收证据命令

Suggested sections:

```md
## What P2-M2 Establishes

- synchronous `SubmitPrompt` path
- event-backed prompt assembly from `runtime_events`
- service-owned assistant reply persistence
- deterministic provider seam via `ChatModelPort`
```

```md
## Still Deferred

- transcript read model
- stream subscribe
- resume / interrupt
- real OpenAI / Anthropic transport adapters
- tool calling
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md` 的 `P2-M2` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p2-m2-minimal-llm-turn-loop-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-minimal-turn-loop-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 2` 条目下补一条 `P2-M2` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`
Expected: PASS

Run: `cargo check --workspace`
Expected: PASS

Run: `cargo test -p zen-agent-adapters --test stub_chat_model_smoke`
Expected: PASS

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`
Expected: PASS

Run: `cargo test --workspace`
Expected: PASS

Run: `rg -n "SubmitPrompt|UserPromptSubmitted|AssistantTurnCompleted|ChatModelPort|stub-echo" bins crates docs/architecture`
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "WatchSessionEvents|ResumeSession|InterruptSession|transcript rpc|stream subscribe|tool call|approval" bins crates`
Expected: only docs/placeholders if any; no real `P2-M3+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-minimal-turn-loop-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p2 m2 minimal turn loop baseline"
```

## 交付定义

完成本计划后，`P2-M2` 应具备以下可验收结果：

- `zen-agent-service` 已能在已持久化 session 上执行一次最小同步 `SubmitPrompt`
- `runtime_events` 已记录 `SessionStarted`、`UserPromptSubmitted`、`AssistantTurnCompleted`
- prompt context 已从 service-owned event log 组装，而不是前端内存态
- `ChatModelPort` 与至少一个 deterministic adapter 已成立
- `SubmitPrompt` 已成为第一条最小模型调用 control-plane surface
- app / adapter / grpc 三层都有可执行 smoke 或 integration tests 固定 contract

## 非目标

- 不在本计划中实现 transcript read model
- 不在本计划中实现 event streaming / `WatchSessionEvents`
- 不在本计划中实现 resume / interrupt
- 不在本计划中实现真实 OpenAI / Anthropic HTTP adapter
- 不在本计划中实现 tool calling、memory 注入或多 provider 选择

## 执行方式建议

- 同会话逐任务执行：严格按 `superpowers:executing-plans` 一步一验收推进，每落一层就跑对应最小测试。
- 如果后续要继续做 `P2-M3`，必须以本计划产出的 `SubmitPrompt + runtime_events` 事实层为唯一 transcript/stream 输入，而不是重新定义前端回合状态。
