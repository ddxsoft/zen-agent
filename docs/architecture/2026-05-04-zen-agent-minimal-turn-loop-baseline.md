# Zen Agent Minimal Turn Loop Baseline

**Purpose:** 冻结 `P2-M2` 的最小同步 LLM 回合基线，使 `zen-agent-service` 可以在既有持久化 session 上执行一次 service-owned `SubmitPrompt`。

**Scope:** 本文档只描述 `P2-M2` 已建立的同步单轮回合 contract、内部消息格式和事件写入规则，不覆盖 transcript read model、streaming、resume/interrupt 或真实 provider 网络接入。

## What P2-M2 Establishes

- synchronous `SubmitPrompt` path over an existing persisted session
- event-backed prompt assembly from `runtime_events`
- service-owned assistant reply persistence before returning to the caller
- deterministic provider seam through `ChatModelPort`

## SubmitPrompt Semantics

`SubmitPrompt` 的执行顺序固定为：

1. 读取既有 session 与其 runtime events。
2. 追加一条 `UserPromptSubmitted` 事件。
3. 从 service-owned event log 重建最小消息序列。
4. 调用 `ChatModelPort.complete()`。
5. 追加一条 `AssistantTurnCompleted` 事件。
6. 通过 `SubmitPromptReply` 同步返回 assistant 文本与最新 event 计数。

因此，前端不负责拼接 prompt history，也不持有 assistant turn 的事实源。

## Internal Message Model

`P2-M2` 引入的最小内部消息格式为：

- `ModelMessageRole`: `System | User | Assistant`
- `ModelMessage { role, content }`
- `ChatCompletionRequest { messages }`
- `ChatCompletionResult { assistant_message }`

这些对象只服务于最小 turn loop，不承诺 transcript 投影格式，也不承诺未来 provider payload 一比一透传。

## ChatModelPort And Stub Adapter

`ChatModelPort` 是 `zen-agent-service` 对模型调用的最小 provider seam：

- app 层只依赖 `ChatModelPort`
- `P2-M2` 默认接入 `StubChatModel`
- `StubChatModel` 从最后一条 user message 生成 deterministic 回复：`stub-echo: <prompt>`

这个 stub adapter 的作用是证明 turn loop 结构、消息装配和事件回写路径成立，而不是模拟真实 OpenAI / Anthropic transport。

## Runtime Event Rules

`P2-M2` 的 runtime event 种类最小增量为：

- `SessionStarted`
- `UserPromptSubmitted`
- `AssistantTurnCompleted`

写入规则：

- `SessionStarted` 继续在 `StartSession` 时写入
- 每次 `SubmitPrompt` 必须至少新增两条事件：
  `UserPromptSubmitted { prompt_text }`
  `AssistantTurnCompleted { assistant_text }`
- prompt history 的重建只允许读取 `runtime_events`，不允许从前端内存态补事实

## Control-Plane Surface

`P2-M2` 之后，`SessionControl` 已暴露：

- `GetSessionShell`
- `StartSession`
- `GetSession`
- `SubmitPrompt`

`GetSessionShell` 和 `GetVersion` 的 phase 均提升为 `p2-m2`。

## Still Deferred

以下能力明确后置到 `P2-M3+`：

- transcript read model
- stream subscribe / `WatchSessionEvents`
- resume / interrupt
- real OpenAI / Anthropic transport adapters
- tool calling
- memory injection
- multi-provider routing

## Acceptance Evidence

当前基线的主要验收命令：

```bash
cargo test -p zen-agent-adapters --test stub_chat_model_smoke
cargo test -p zen-agent-app --test submit_prompt_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-proto proto_exposes_phase2_turn_loop_contract -- --exact
```
