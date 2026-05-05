# V0.2-M2 OpenAI-Compatible Model Adapter And Local Profile Config Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经完成的 `V0.2-M1` tool-capable turn loop 基线上，打通一条真实可调用的 OpenAI-compatible 模型路径，使 `zen-agent-service` 可以基于 workspace-local profile 或环境变量选择 `stub` / `real` chat model，并在保持现有 gRPC ownership 不变的前提下返回真实 assistant response 与 real provider tool calls。

**Architecture:** 当前 runtime、prompt replay、tool loop、approval、budget、sandbox 和 transcript contract 已经成立，但 service 仍然把 `StubChatModel` 硬编码进 app builder，profile 也只保存 bind/database 两项配置。`V0.2-M2` 的核心工作不是扩张用户入口，而是在不动 `M1` runtime contract 的前提下，补齐三层缺口：一是 profile/service config 中的真实模型配置与 precedence；二是 `ChatCompletionRequest` 到 OpenAI-compatible HTTP payload 的 request/response mapping，包括 tool definitions、assistant tool-call replay 和 tool result replay；三是 service boot 时对 `stub` / `real` model 的装配与可诊断错误。由于当前 CLI 还没有 `start-session` / `prompt` surface，`M2` 的用户出口应先以 service + gRPC smoke 为准，CLI/TUI 直接聊天入口继续后置到 `V0.2-M4`。

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `serde`, `serde_json`, `reqwest`, `sqlx/sqlite`, workspace-local JSON profile, OpenAI-compatible `/chat/completions` HTTP API, existing `ToolSpec` / policy / budget / sandbox runtime

## 当前代码基线

截至当前仓库状态，`M2` 的真实起点已经可以明确落到代码：

- `crates/zen-agent-core/src/local_profile.rs` 中的 `ServiceProfileConfig` 只有 `bind_address` 和 `database_url`。
- `bins/zen-agent-service/src/config.rs` 中的 `ResolvedServiceConfig` 也只解析 bind/database/profile_dir，没有模型选择或 provider 配置。
- `crates/zen-agent-adapters/src/llm/` 只有 `stub_chat_model.rs`，没有真实 HTTP adapter。
- `crates/zen-agent-app/src/lib.rs` 的 sqlite app builder 直接把 `StubChatModel` 固定为 runtime chat model。
- `bins/zen-agent-service/src/grpc.rs` 的 `ControlPlaneGrpc::new(...)` 只接收 `database_url`，因此 service 侧目前没有注入其他 model adapter 的装配缝。
- `crates/zen-agent-domain/src/llm.rs` 的 `ChatCompletionRequest` 当前只包含 `messages`；这足够支撑 stub turn loop，但不足以向真实 provider 发送 tool definitions。
- `bins/zen-agent-cli/src/main.rs` 当前还没有 `start-session` / `prompt` 命令，因此 `M2` 不能把“CLI 直接发普通 prompt”当作强制验收出口，这个用户面应继续归 `M4`。

因此，`M2` 除了文档中已写明的 provider/config 工作，还必须补一条代码驱动出来的隐含任务：把可用工具定义从 runtime 传到 chat model request，否则真实 provider 无法稳定触发 `M1` 已建立的 tool loop。

## V0.2-M2 约束摘要

- 不重新打开 `M1` 已冻结的 turn loop、task lifecycle、approval、budget、sandbox ownership。
- 只做一个生产可用的 OpenAI-compatible adapter，不引入多 provider router。
- 保持 `zen-agent-service` 作为唯一 runtime owner，CLI/TUI 不提前接管聊天状态。
- 默认行为必须继续可用；未配置真实 provider 时，service 仍应走 `stub` 路径。
- 真实 provider 的 request shaping 必须能表达 `M1` 已有的 tool-call contract，而不是退化成纯文本聊天；多轮 tool loop 中必须能向 provider replay 上一轮 assistant `tool_calls` 和随后的 tool result。
- provider timeout、auth missing、HTTP status failure、schema mismatch 必须能被区分并定位。
- `M2` 的手动/集成验收以 service + gRPC smoke 为主，CLI prompt surface 明确后置到 `M4`。

## 推荐切片

推荐把 `V0.2-M2` 拆成 5 个窄任务：

1. 先冻结 profile/service config contract，把真实模型配置与 precedence 变成稳定输入。
2. 再把 tool definitions 与 assistant tool-call replay 线程化进 `ChatCompletionRequest`，补上真实 provider tool-calling 所需的 request seam。
3. 再实现 `OpenAiCompatibleChatModel` 的 request/response mapping 与错误分类。
4. 再把 service runtime 装配改为可切换 `stub` / `real` model，并用 gRPC/service smoke 验证真实路径。
5. 最后更新 milestones/master plan/operations docs，冻结 `M2` 的实施入口和验收口径。

### Task 1: 冻结 local profile 与 service config 的模型配置合同

**Files:**
- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/src/lib.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: 先写失败测试，固定新的 profile/config shape**

在 `local_profile_smoke.rs` 和 `service_config_smoke.rs` 中固定：

- `init-profile` 写出的 `service.json` 默认带 `chat_model` 配置块
- `ResolvedServiceConfig` 能解析 `provider`、`base_url`、`model`、`api_key_env`、`timeout_secs`
- precedence 继续保持 `explicit > env > profile > default`

代表性 contract：

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatModelProfileConfig {
    pub provider: String,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedChatModelConfig {
    Stub,
    OpenAiCompatible {
        base_url: String,
        model: String,
        api_key_env: String,
        timeout_secs: u64,
    },
}
```

建议新增 env vars：

- `ZEN_AGENT_MODEL_PROVIDER`
- `ZEN_AGENT_MODEL_BASE_URL`
- `ZEN_AGENT_MODEL_NAME`
- `ZEN_AGENT_MODEL_API_KEY_ENV`
- `ZEN_AGENT_MODEL_TIMEOUT_SECS`

**Step 2: 运行测试确认当前配置合同不支持真实模型**

Run: `cargo test -p zen-agent-core local_profile_smoke -q`
Expected: FAIL because `ServiceProfileConfig` currently has no `chat_model` section.

Run: `cargo test -p zen-agent-service service_config_smoke -q`
Expected: FAIL because `ResolvedServiceConfig` currently only resolves bind/database/profile_dir.

**Step 3: 写最小实现，补齐 profile/config contract**

实现要求：

- `initialize_workspace_local_profile(...)` 写出默认 `chat_model.provider = "stub"`
- `ServiceProfileConfig` round-trip 新的 `chat_model` block
- `resolve_service_config(...)` 返回结构化的 `ResolvedChatModelConfig`
- 当 `provider = "openai-compatible"` 时，缺失 `base_url` / `model` / `api_key_env` 必须产生可操作错误
- `api_key` 本身不要写入 profile，也不要出现在普通日志里

可接受的默认 `service.json`：

```json
{
  "bind_address": "127.0.0.1:50051",
  "database_url": null,
  "chat_model": {
    "provider": "stub",
    "base_url": null,
    "model": null,
    "api_key_env": "OPENAI_API_KEY",
    "timeout_secs": 30
  }
}
```

**Step 4: 运行测试确认配置入口冻结完成**

Run: `cargo test -p zen-agent-core local_profile_smoke -q`
Expected: PASS with default profile and JSON round-trip covered.

Run: `cargo test -p zen-agent-service service_config_smoke -q`
Expected: PASS with explicit/env/profile/default precedence covered for model config.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/src/lib.rs crates/zen-agent-core/tests/local_profile_smoke.rs bins/zen-agent-service/src/config.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: add model config to local profile and service config"
```

### Task 2: 把 tool definitions 与 tool-call replay 线程化进 ChatCompletionRequest

**Files:**
- Modify: `crates/zen-agent-domain/src/llm.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/llm_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/tests/chat_model_port_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/memory_context.rs`
- Modify: `crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs`

**Step 1: 先写失败测试，固定真实 provider 所需的 request seam**

在 `llm_domain_smoke.rs` 中把 `ChatCompletionRequest` 冻结为至少包含：

- `messages`
- `tools`
- assistant message 上的 pending `tool_calls`
- tool result message 上的 `tool_call_id`

最小 contract 可以直接复用现有 `ToolSpec` 与 `ModelToolCall`：

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionRequest {
    pub messages: Vec<ModelMessage>,
    pub tools: Vec<ToolSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelMessage {
    pub role: ModelMessageRole,
    pub content: String,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub tool_calls: Vec<ModelToolCall>,
}
```

在 `gateway_plugin_skills_runtime_smoke.rs` 或新增 app-level request capture 断言中，固定两类行为：

- 普通 prompt 提交时 chat model 能看到工具定义，而不是只有 messages。
- 模型返回 tool calls 后，下一轮 chat model request 中包含上一轮 assistant `tool_calls` message 和随后追加的 tool result message。

**Step 2: 运行测试确认当前 request contract 无法表达工具定义**

Run: `cargo test -p zen-agent-domain llm_domain_smoke -q`
Expected: FAIL because `ChatCompletionRequest` currently only carries `messages`.

Run: `cargo test -p zen-agent-app gateway_plugin_skills_runtime_smoke -q`
Expected: FAIL after adding request-level assertions because `RecordingChatModel` currently only captures messages.

**Step 3: 写最小实现，补齐 request threading**

实现要求：

- `ChatCompletionRequest` 增加 `tools: Vec<ToolSpec>`
- `ModelMessage` 增加 `tool_calls: Vec<ModelToolCall>`，普通 system/user/assistant/tool message 默认为空，只有 assistant tool-call replay message 填充该字段
- `SessionRuntimeAppService::execute_model_turn_loop(...)` 在每轮 completion 前通过 `tool_registry.list_tools(ToolSpecQuery::all())` 取出可用工具
- 当 completion 返回 `ChatCompletionOutcome::ToolCalls` 时，runtime 在执行工具前先向 `messages` 追加一条 assistant message，用结构化 `tool_calls` 保存 provider 要求 replay 的 tool call metadata；工具执行完成后再追加现有 tool result message
- `RecordingChatModel` 记录完整 request，而不只是 messages，便于测试 tool threading
- 不要把 tool catalog 拼进 prompt text；工具定义应作为结构化 request 字段传给 adapter

代表性调用形态：

```rust
let tools = self.tool_registry.list_tools(ToolSpecQuery::all()).await?;
let completion = self.chat_model.complete(ChatCompletionRequest {
    messages: messages.clone(),
    tools,
}).await?;
```

代表性 tool-call replay 形态：

```rust
messages.push(ModelMessage::assistant_tool_calls(tool_calls.clone()));

for tool_call in tool_calls {
    let outcome = self.execute_model_requested_tool_call(..., tool_call, ...).await?;
    messages.push(outcome.tool_result_message);
}
```

**Step 4: 运行测试确认真实 provider 所需 contract 已成立**

Run: `cargo test -p zen-agent-domain llm_domain_smoke -q`
Expected: PASS with `messages + tools` both covered.

Run: `cargo test -p zen-agent-app gateway_plugin_skills_runtime_smoke -q`
Expected: PASS with captured request proving tool specs are present before the first model call, and assistant `tool_calls` plus tool result are replayed before the follow-up model call.

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: PASS with `M1` behavior unchanged after request contract expansion.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/llm.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/llm_domain_smoke.rs crates/zen-agent-ports/tests/chat_model_port_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/memory_context.rs crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs
git commit -m "feat: include tool definitions in chat completion requests"
```

### Task 3: 实现 OpenAI-compatible chat model 的 request/response mapping 与错误分类

**Files:**
- Modify: `Cargo.toml`
- Modify: `crates/zen-agent-adapters/Cargo.toml`
- Modify: `crates/zen-agent-adapters/src/llm/mod.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs`
- Create: `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`

**Step 1: 先写失败测试，固定 adapter contract**

在 `openai_compatible_chat_model_smoke.rs` 中至少覆盖：

- final text response decoding
- tool calls response decoding
- tool messages request mapping
- second-turn request mapping 包含上一轮 assistant `tool_calls` 与 tool result message
- request body 包含 `model`、`messages`、`tools`
- `ToolSpec` 到 OpenAI-compatible JSON Schema 的完整映射
- timeout、401/403、5xx、schema mismatch 的错误分类

推荐用本地最小 HTTP 测试桩，而不是引入重型 mock 框架。可以用 `tokio::net::TcpListener` 手工返回 HTTP response。

最小响应 fixture：

```json
{
  "choices": [
    {
      "message": {
        "role": "assistant",
        "content": "real-echo: hello"
      }
    }
  ]
}
```

tool-call fixture：

```json
{
  "choices": [
    {
      "message": {
        "role": "assistant",
        "content": null,
        "tool_calls": [
          {
            "id": "call_1",
            "type": "function",
            "function": {
              "name": "native.echo",
              "arguments": "{\"text\":\"hello\"}"
            }
          }
        ]
      }
    }
  ]
}
```

**Step 2: 运行测试确认 adapter 尚不存在**

Run: `cargo test -p zen-agent-adapters openai_compatible_chat_model_smoke -q`
Expected: FAIL because the adapter file/module does not exist yet.

**Step 3: 写最小实现，先打通一条稳定路径**

实现要求：

- workspace 增加 `reqwest` 依赖，优先使用 `rustls-tls`
- `OpenAiCompatibleChatModel` 至少持有 `base_url`、`model`、`api_key`、`timeout`
- 向 `{base_url}/chat/completions` 发送 POST
- `ModelMessageRole::{System,User,Assistant,Tool}` 正确映射到 provider payload
- assistant replay message 中的 `ModelMessage.tool_calls` 映射为 OpenAI-compatible assistant message 的 `tool_calls` 字段；tool result message 必须映射 `role = "tool"` 与 `tool_call_id`
- `ToolSpec` 映射为 OpenAI-compatible `tools: [{ type: "function", function: ... }]`
- `ToolInputSchema` 映射为 JSON Schema object：`type = "object"`、`properties` 包含每个 required field、`required` 包含 required field names、`additionalProperties = false`
- `ToolInputField.value_type` 至少支持 `string`、`number`、`integer`、`boolean`、`object`、`array`；未知类型降级为 `string`，并在 adapter 测试中固定该降级行为
- 若响应包含 `tool_calls`，返回 `ChatCompletionOutcome::ToolCalls`
- 若响应包含最终文本，返回 `ChatCompletionOutcome::FinalAssistantMessage`
- 对以下错误给出稳定错误前缀，便于上层诊断：
  - `provider timeout`
  - `provider auth`
  - `provider http`
  - `provider schema mismatch`

代表性 adapter 入口：

```rust
pub struct OpenAiCompatibleChatModel {
    client: reqwest::Client,
    base_url: String,
    model: String,
    api_key: String,
}
```

**Step 4: 运行测试确认 request/response mapping 成立**

Run: `cargo test -p zen-agent-adapters openai_compatible_chat_model_smoke -q`
Expected: PASS with final-answer decoding, tool-call decoding, second-turn tool replay mapping, JSON Schema request shaping, and classified failures all covered.

Run: `cargo test -p zen-agent-adapters stub_chat_model_smoke -q`
Expected: PASS to prove the stub path remains intact.

**Step 5: Commit**

```bash
git add Cargo.toml crates/zen-agent-adapters/Cargo.toml crates/zen-agent-adapters/src/llm/mod.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs
git commit -m "feat: add openai compatible chat model adapter"
```

### Task 4: 让 service runtime 可切换 stub / real model，并补齐 gRPC/service smoke

**Files:**
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Create: `bins/zen-agent-service/tests/openai_compatible_service_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-service/tests/deployment_smoke.rs`
- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`

**Step 1: 先写失败测试，固定 service 选择模型的用户出口**

在 `openai_compatible_service_smoke.rs` 中覆盖：

- 未配置 `chat_model` 时，service 默认仍返回 `stub-echo`
- 配置 `provider = openai-compatible` 后，service 能通过 gRPC `StartSession -> SubmitPrompt` 拿到真实 provider 返回
- provider 选为 real 但缺少必要配置或 key env 时，错误可诊断

由于 CLI 直接聊天入口属于 `M4`，这里的 smoke 应直接复用现有 gRPC client 模式，而不是等待 CLI 新命令。

**Step 2: 运行测试确认 service 还只能硬编码 stub**

Run: `cargo test -p zen-agent-service openai_compatible_service_smoke -q`
Expected: FAIL because `ControlPlaneGrpc::new(...)` and app builder currently always construct `StubChatModel`.

Run: `cargo test -p zen-agent-service grpc_smoke -q`
Expected: PASS before refactor; use it as guardrail.

**Step 3: 写最小实现，打通 service 装配缝**

实现方向：

- 在 `zen-agent-app` 增加一个可接收外部 `chat_model` 的 sqlite builder
- 在 service 层引入一个 concrete wrapper（例如 `ConfiguredChatModel` enum），统一承载 `StubChatModel` 和 `OpenAiCompatibleChatModel`
- `run_with_config(...)` / `ControlPlaneGrpc::new(...)` 改为接收完整 `ResolvedServiceConfig`
- profile/env 选 `stub` 时保留当前路径；选 `openai-compatible` 时构造 real adapter
- real adapter 构造时通过 `api_key_env` 读取真实 API key；如果 env var 不存在或值为空，返回稳定可诊断错误，不启动半配置的 real path

代表性装配思路：

```rust
let chat_model = match &config.chat_model {
    ResolvedChatModelConfig::Stub => ConfiguredChatModel::Stub(StubChatModel),
    ResolvedChatModelConfig::OpenAiCompatible { .. } => {
        ConfiguredChatModel::OpenAiCompatible(OpenAiCompatibleChatModel::new(...)?)
    }
};
```

同时要求：

- 不把 API key 打印到 tracing 日志
- 错误信息可以包含 env var 名称，但不能包含 env var 的值
- `grpc_smoke` 中已有 `SubmitPrompt` 路径继续可用
- `deployment_smoke` / `release_closure_smoke` 若 helper 签名变化，要同步修正但不改变原语义

**Step 4: 运行测试确认 service 真实路径成立**

Run: `cargo test -p zen-agent-service openai_compatible_service_smoke -q`
Expected: PASS with stub default path and real-provider path both covered.

Run: `cargo test -p zen-agent-service grpc_smoke -q`
Expected: PASS with existing session/task/diagnostics behavior unchanged.

Run: `cargo test -p zen-agent-service deployment_smoke -q`
Expected: PASS with workspace-local profile deployment still functioning.

Run: `cargo test -p zen-agent-service release_closure_smoke -q`
Expected: PASS with release-level profile workflow still healthy.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/lib.rs bins/zen-agent-service/src/lib.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/openai_compatible_service_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-service/tests/deployment_smoke.rs bins/zen-agent-service/tests/release_closure_smoke.rs
git commit -m "feat: wire service config to stub or real chat model"
```

### Task 5: 更新 milestones/master plan/operations docs，冻结 M2 实施入口

**Files:**
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- Modify: `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`
- Modify: `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`
- Modify: `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`

**Step 1: 先写文档缺口清单**

当前缺口包括：

- milestones 文档需要校验是否已经回链本 implementation plan，并确认人工 smoke 使用 service/gRPC/harness，而不是 CLI direct chat
- master plan 需要校验 `M2` 状态已经从 `READY / pending split` 更新到当前执行状态
- operations docs 尚未描述 `chat_model` 配置块和新的 env vars
- quickstart 仍只覆盖 `stub` 路径

**Step 2: 写文档，冻结 M2 正确执行口径**

要求：

- milestones 文档如缺失则补上 `M2` implementation plan 链接；如已存在则只校对链接和验收措辞
- `M2` 成功标志和验收证据明确改为 service/gRPC/adapter test 路径
- master plan 将 `M2` 设为 `ACTIVE`
- install/config guide 写明 `service.json.chat_model` 结构和 env precedence
- quickstart 只增加“可选 real model 配置”步骤，不提前承诺 CLI direct chat

**Step 3: 运行文档与测试回归**

Run: `cargo test -p zen-agent-service phase5_release_contract_smoke -q`
Expected: PASS if any doc-link smoke needs updates.

Run: `cargo test -p zen-agent-service service_config_smoke -q`
Expected: PASS after docs and config contract stay aligned.

**Step 4: 校对 release gate 与里程碑边界**

重点确认：

- `M2` 仍然只解决 real provider path，不偷跑 `M4` CLI/TUI chat workflow
- 文档中不再出现“CLI 已可直接普通聊天”的错误表述
- `M3` 仍然保留为 native toolset 扩张，而不是在 `M2` 偷带 `shell/fs`

**Step 5: Commit**

```bash
git add docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md
git commit -m "docs: freeze v0.2 m2 provider config and execution entry"
```

## M2 完成判定

当且仅当以下条件全部满足时，`V0.2-M2` 才算完成：

- `service.json` / env 可以选择 `stub` 或 `openai-compatible` chat model
- `ChatCompletionRequest` 能把结构化 tool definitions 传给真实 provider
- `OpenAiCompatibleChatModel` 可以解码 final assistant text 和 tool calls
- timeout、auth、HTTP、schema mismatch 都有稳定可诊断错误
- service 启动后，gRPC `SubmitPrompt` 可以走 real provider path 获得真实 assistant response
- `grpc_smoke`、`deployment_smoke`、`release_closure_smoke` 在默认 stub 路径下不回归
- milestones/master plan/operations docs 与当前代码阶段一致，不错误承诺 CLI direct chat

## Final Artifacts

`M2` 最终冻结产物应回链到以下文档：

- 里程碑文档：[2026-05-05-zen-agent-v0.2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md)
- master plan：[2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md)
- operations guide：[2026-05-05-zen-agent-install-configuration-and-usage-guide.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md)

## 明确不在 M2 范围内

- CLI `start-session` / `prompt` / `approve` / `deny` 新命令
- TUI chat composer 和 approval 交互界面
- `native.shell.run` / `native.fs.read` / `native.fs.write`
- filesystem-backed local skills
- 多 provider router、OAuth、setup wizard、marketplace
