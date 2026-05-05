# V0.2-M1 Real Model And Tool Turn Loop Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在当前 `v0.1` / `p5-m5` 基线上，把普通 `SubmitPrompt` 从“单次 stub assistant reply”升级成“模型可请求工具、runtime 可执行工具、模型可基于工具结果继续完成回答”的 bounded turn loop，并保持 task、tool call、policy、budget、sandbox、approval 语义继续由 service 端拥有。

**Architecture:** 当前代码已经具备显式 `tool:` prompt、审批、预算、sandbox、tool call store、background job 和 diagnostics 基线，但普通模型路径仍是 `chat_model.complete()` 后直接写入 `AssistantTurnCompleted`。`V0.2-M1` 的关键不是重写整套工具基础设施，而是把这些既有能力重组成一个真实的 model-driven turn loop：先扩展 LLM contract 使模型能返回 tool call intents，再让 `prompt_assembly` 能把工具结果回放给模型，最后让 `SessionRuntimeAppService` 复用现有 tool execution / approval machinery 驱动 bounded loop，并为 invalid tool call、tool failure、loop exhaustion 写入可诊断的 task/runtime state。

**Tech Stack:** Rust workspace, `tokio`, `sqlx/sqlite`, `serde`, `serde_json`, `uuid`, `time`, `async-trait`, app-layer orchestration, deterministic stub chat model, existing policy/budget/sandbox/approval runtime

## 当前代码基线

截至当前仓库实现状态：

- `crates/zen-agent-domain/src/llm.rs` 中的 `ChatCompletionResult` 仍只支持 `assistant_message`。
- `crates/zen-agent-adapters/src/llm/stub_chat_model.rs` 只会回显最后一条 user message。
- `crates/zen-agent-app/src/prompt_assembly.rs` 只把 `UserPromptSubmitted` / `AssistantTurnCompleted` 回放成 model messages，尚未把 tool results 回注给模型。
- `crates/zen-agent-app/src/session_runtime.rs` 的普通模型路径仍是单次 `complete()` 后直接落一条 `AssistantTurnCompleted`。
- 但显式工具、policy、budget、sandbox、approval、tool call store、task lifecycle、diagnostics 和 transcript 投影都已经存在，可被 `M1` 复用。

因此，`M1` 的真实缺口不是新建工具基础设施，而是把“模型 -> 工具 -> 模型 -> 最终回答”这条 runtime contract 建立起来。

## V0.2-M1 约束摘要

- 只建立一个 bounded real turn loop，不在本计划中接入真实 OpenAI-compatible HTTP provider。
- 普通 prompt 路径必须支持模型返回 tool call intents，而不再只支持 final assistant text。
- model-requested tool execution 必须复用当前 policy、budget、sandbox、approval contract，不能旁路。
- tool results 必须写入 runtime events / tool call store，并可被 prompt assembly 回放给模型。
- invalid tool call、tool failure、loop exhaustion 必须生成可诊断的 task outcome。
- 不在本计划中扩展 CLI/TUI surface、profile config 或 filesystem-backed local skills。

## 推荐切片

推荐把 `V0.2-M1` 落成 5 个窄任务：

1. 先冻结新的 LLM contract，让 domain / ports / stub adapter 都能表达 tool calls。
2. 再冻结 prompt assembly 和 deterministic stub 场景，使工具结果能回放给模型。
3. 再把普通 `SubmitPrompt` 提升为 bounded tool loop，并复用现有工具执行基础设施。
4. 最后补齐 invalid tool call、tool failure、loop exhaustion 的失败路径。
5. 用 baseline 文档和回链冻结 `M1`，为 `M2` 起草创造稳定入口。

### Task 1: 冻结可表达 tool calls 的 LLM domain / ports contract

**Files:**
- Modify: `crates/zen-agent-domain/src/llm.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/llm_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/src/chat_model.rs`
- Modify: `crates/zen-agent-ports/tests/chat_model_port_smoke.rs`
- Modify: `crates/zen-agent-adapters/src/llm/stub_chat_model.rs`
- Modify: `crates/zen-agent-adapters/tests/stub_chat_model_smoke.rs`

**Step 1: 先写失败测试，固定新的 LLM contract**

在 `llm_domain_smoke.rs` 和 `chat_model_port_smoke.rs` 中冻结至少两种 completion outcome：

- final assistant message
- one or more tool call intents

Representative contract:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelToolCall {
    pub tool_call_id: String,
    pub tool_name: String,
    pub arguments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatCompletionOutcome {
    FinalAssistantMessage { assistant_message: ModelMessage },
    ToolCalls { tool_calls: Vec<ModelToolCall> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCompletionResult {
    pub outcome: ChatCompletionOutcome,
}
```

同时让 `StubChatModel` 的测试固定两种 deterministic 行为：

- 普通 prompt 继续返回 final assistant text
- 特定测试 prompt 返回一个 tool call intent

**Step 2: 运行测试确认当前 contract 不支持 tool calls**

Run: `cargo test -p zen-agent-domain llm_domain_smoke -q`
Expected: FAIL because `ChatCompletionResult` currently only exposes `assistant_message`.

Run: `cargo test -p zen-agent-ports chat_model_port_smoke -q`
Expected: FAIL because the port tests cannot express a tool-call completion result.

Run: `cargo test -p zen-agent-adapters stub_chat_model_smoke -q`
Expected: FAIL because `StubChatModel` only returns `stub-echo`.

**Step 3: 写最小实现，升级 domain / ports / stub adapter**

- 在 `llm.rs` 中引入 tool-call-capable completion outcome
- 让 `ModelMessage` 足以承载后续 tool result replay 所需 metadata
- 保持 `ChatModelPort::complete()` 入口不变，只升级返回结构
- 让 `StubChatModel` 能基于 deterministic prompt 返回 tool call intent 或 final answer

一个可接受的最小范围是：

- `ModelMessageRole` 新增 `Tool`
- `ModelMessage` 增加 `tool_call_id: Option<String>` / `tool_name: Option<String>`
- `ChatCompletionResult` 改为 `outcome` enum，而不是只持有 `assistant_message`

**Step 4: 运行测试确认 contract 升级完成**

Run: `cargo test -p zen-agent-domain llm_domain_smoke -q`
Expected: PASS with final-answer and tool-call variants both covered.

Run: `cargo test -p zen-agent-ports chat_model_port_smoke -q`
Expected: PASS with a deterministic tool-call result fixture.

Run: `cargo test -p zen-agent-adapters stub_chat_model_smoke -q`
Expected: PASS with one plain-text path and one tool-call path.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/llm.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/llm_domain_smoke.rs crates/zen-agent-ports/src/chat_model.rs crates/zen-agent-ports/tests/chat_model_port_smoke.rs crates/zen-agent-adapters/src/llm/stub_chat_model.rs crates/zen-agent-adapters/tests/stub_chat_model_smoke.rs
git commit -m "feat: add tool-call capable llm contract"
```

### Task 2: 冻结 tool result replay 的 prompt assembly 与测试 stub 场景

**Files:**
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Create: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`

**Step 1: 先写失败测试，固定工具结果回放语义**

在 `tool_turn_loop_smoke.rs` 中增加一个 app-level smoke test，要求：

1. 用户提交普通 prompt
2. stub model 首先返回 tool call intent
3. runtime 执行已注册工具
4. prompt assembly 将 tool result 回放给模型
5. stub model 再返回 final assistant text

代表性断言：

```rust
#[tokio::test]
async fn submit_prompt_executes_model_requested_tool_before_final_answer() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    let started = service.start_session().await?;
    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;

    assert_eq!(reply.assistant_text, "tool-finished: hello");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(reply.runtime_event_count >= 5);
    Ok(())
}
```

同时要求 `submit_prompt_smoke.rs` 补一条断言：普通非工具 prompt 仍保持现有单轮 `stub-echo` 行为，不因为引入 loop 而回归。

**Step 2: 运行测试确认当前 prompt assembly 不能回放 tool results**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: FAIL because `prompt_assembly` does not yet translate `ToolCallCompleted` into model-visible messages.

Run: `cargo test -p zen-agent-app submit_prompt_smoke -q`
Expected: existing tests still pass or the new tool-loop test fails specifically on missing tool replay semantics.

**Step 3: 写最小实现，补齐 tool result replay**

在 `prompt_assembly.rs` 中把以下 event replay 到 model messages：

- `UserPromptSubmitted` -> `User`
- `AssistantTurnCompleted` -> `Assistant`
- `ToolCallCompleted` -> `Tool`

代表性逻辑：

```rust
RuntimeEventKind::ToolCallCompleted => {
    let payload: ToolCallCompletedPayload = serde_json::from_str(&event.payload_json)?;
    messages.push(ModelMessage {
        role: ModelMessageRole::Tool,
        content: payload.output_json,
        tool_call_id: Some(payload.tool_call_id),
        tool_name: None,
    });
}
```

如果需要新的 payload 字段才能让模型准确识别回放关系，就在 `runtime_event.rs` 中一并补齐，但不要在 `M1` 里重新设计整套 transcript schema。

**Step 4: 运行测试确认 prompt assembly contract 固定**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: still FAIL, but failure should move到 runtime orchestration 而不是 message assembly shape.

Run: `cargo test -p zen-agent-app submit_prompt_smoke -q`
Expected: PASS for existing single-turn behavior.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/src/lib.rs
git commit -m "test: freeze tool result replay for m1 turn loop"
```

### Task 3: 把普通 SubmitPrompt 升级成 bounded model/tool loop

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/compatibility_runtime_smoke.rs`

**Step 1: 先写失败测试，固定 orchestration 行为**

在 `tool_turn_loop_smoke.rs` 中补齐以下场景：

- model-requested tool call 成功执行并回到模型
- tool-required approval 时，task 进入 `WAITING_APPROVAL`
- approval-free tool 直接执行完成

推荐至少冻结以下断言：

- `ToolCallRequested` / `ToolCallCompleted` runtime events 被写入
- `task_lifecycle_state` 在成功路径最终为 `COMPLETED`
- approval-required 路径最终返回 `WAITING_APPROVAL`
- 工具执行仍经过既有 budget / sandbox / policy machinery
- 现有显式 `tool:` prompt 和兼容路径在重构后不发生行为回归

**Step 2: 运行测试确认当前 submit path 仍是单次 completion**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: FAIL because `submit_prompt_for_session()` currently writes final assistant text immediately after one `complete()`.

Run: `cargo test -p zen-agent-app tool_approval_runtime_smoke -q`
Expected: PASS on existing explicit approval path; use it as guardrail while refactoring.

Run: `cargo test -p zen-agent-app policy_budget_sandbox_runtime_smoke -q`
Expected: PASS on explicit tool path; use it as guardrail while refactoring.

Run: `cargo test -p zen-agent-app compatibility_runtime_smoke -q`
Expected: PASS on current compatibility / legacy behavior before the refactor.

**Step 3: 写最小实现，重用现有工具执行基础设施**

重构方向：

- 从 `session_runtime.rs` 中抽出一个可复用的 `execute_registered_tool_call(...)`
- 让显式 `tool:` prompt 和 model-requested tool calls 共享同一条 policy/budget/sandbox/approval 路径
- 对普通 prompt 改成 bounded loop，例如 `MAX_MODEL_TOOL_TURNS = 4`

代表性伪代码：

```rust
let mut messages = assemble_turn_messages(...)?;
for _ in 0..MAX_MODEL_TOOL_TURNS {
    let completion = self.chat_model.complete(ChatCompletionRequest { messages }).await?;
    match completion.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            persist_assistant_event(...)?;
            return complete_task(...);
        }
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            for call in tool_calls {
                let tool_outcome = self.execute_registered_tool_call(..., &call).await?;
                if tool_outcome.requires_approval() {
                    return waiting_approval_result(...);
                }
                messages.push(tool_outcome.to_model_message());
            }
        }
    }
}
```

这里的关键是“复用”，不是新起一条 model-only tool executor。

**Step 4: 运行测试确认 bounded loop 成立**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: PASS with one tool-call round-trip and one final assistant answer.

Run: `cargo test -p zen-agent-app submit_prompt_smoke -q`
Expected: PASS with old plain-chat path still preserved.

Run: `cargo test -p zen-agent-app tool_approval_runtime_smoke -q`
Expected: PASS with approval semantics unchanged.

Run: `cargo test -p zen-agent-app policy_budget_sandbox_runtime_smoke -q`
Expected: PASS with policy/budget/sandbox still enforced.

Run: `cargo test -p zen-agent-app compatibility_runtime_smoke -q`
Expected: PASS with explicit tool and compatibility behavior unchanged.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs crates/zen-agent-app/tests/compatibility_runtime_smoke.rs
git commit -m "feat: drive model requested tools through bounded runtime loop"
```

### Task 4: 补齐 invalid tool call、tool failure、loop exhaustion 的失败路径

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`

**Step 1: 先写失败测试，固定异常路径 contract**

在 `tool_turn_loop_smoke.rs` 中增加至少三类场景：

- 模型请求未注册工具 -> task `FAILED`
- 工具执行报错 -> task `FAILED`，diagnostics 可见失败原因
- 模型持续返回 tool calls 超过上限 -> task `FAILED` 或明确 terminal error

同时在 `diagnostics_runtime_smoke.rs` 中固定 latest task / tool call / runtime events 能解释失败点。

**Step 2: 运行测试确认这些路径尚未被统一建模**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: FAIL because current orchestration does not classify invalid tool calls or loop exhaustion.

Run: `cargo test -p zen-agent-app diagnostics_runtime_smoke -q`
Expected: FAIL or missing assertions for tool-loop-specific failure visibility.

**Step 3: 写最小实现，统一异常处理**

要求：

- invalid tool call：记录 `ToolCallRequested` 后以 structured reason 失败
- tool executor failure：记录 `ToolCallCompleted` with failed outcome，再将 task 置为 failed
- loop exhaustion：写入 assistant-visible 或 runtime-visible reason，避免 silent stop

不要为了追求优雅抽象，把 `M1` 变成通用 workflow engine 重写。

**Step 4: 运行测试确认失败路径被固定**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: PASS with success path and all three failure-path fixtures.

Run: `cargo test -p zen-agent-app diagnostics_runtime_smoke -q`
Expected: PASS with diagnostics showing why a task failed.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/src/lib.rs
git commit -m "feat: classify m1 tool loop failure paths"
```

### Task 5: 冻结 V0.2-M1 baseline 文档并回链 master plan / milestones

**Files:**
- Create: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md`
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- Modify: `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`
- Modify: `docs/plans/v0.2/2026-05-05-v0-2-m1-real-model-and-tool-turn-loop-implementation-plan.md`

**Step 1: 先写文档失败清单**

在实施前先确认当前缺口：

- `v0.2 milestones` 中 `M1` 只有目标和验收证据，没有单独 baseline doc
- master plan 需要把 `M1` 状态从 `ACTIVE` 切换到 `DONE`
- `M1` 计划文档需要补充最终产物回链

**Step 2: 写 baseline 文档，冻结 M1 已成立的 contract**

`2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md` 至少写清楚：

- 新的 LLM contract 如何表达 final answer vs tool calls
- ordinary `SubmitPrompt` 如何进入 bounded tool loop
- model-requested tool calls 如何复用现有 policy/budget/sandbox/approval machinery
- failure paths 如何分类
- 明确 `M2` 将在这个 contract 之上接入真实 OpenAI-compatible adapter

**Step 3: 回链 milestones / master plan**

在 `v0.2 milestones` 的 `V0.2-M1` 段落补上：

- implementation plan link
- baseline doc link

在 master plan 中把 `V0.2-M1` 的状态改成 `DONE`，并把 `V0.2-M2` 标记为下一个 active split target。

**Step 4: 运行文档和测试回归**

Run: `cargo test -p zen-agent-domain llm_domain_smoke -q`
Expected: PASS.

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: PASS.

Run: `cargo test -p zen-agent-app submit_prompt_smoke -q`
Expected: PASS.

Run: `cargo test -p zen-agent-app diagnostics_runtime_smoke -q`
Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md docs/plans/v0.2/2026-05-05-v0-2-m1-real-model-and-tool-turn-loop-implementation-plan.md
git commit -m "docs: freeze v0.2 m1 turn loop baseline"
```

## M1 完成判定

当且仅当以下条件全部满足时，`V0.2-M1` 才算完成：

- 普通 `SubmitPrompt` 可以处理模型返回的 tool call intents
- tool results 能回放给模型并导出 final assistant response
- model-requested tool calls 复用当前 policy、budget、sandbox、approval 基线
- invalid tool call、tool failure、loop exhaustion 都有明确 terminal semantics
- `tool_turn_loop_smoke`、`submit_prompt_smoke`、`tool_approval_runtime_smoke`、`policy_budget_sandbox_runtime_smoke`、`diagnostics_runtime_smoke` 均通过
- `M1` baseline 文档、milestones 回链、master plan 状态更新齐备

## Final Artifacts

`M1` 最终冻结产物应回链到以下文档：

- baseline 文档：[2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md)
- 里程碑文档：[2026-05-05-zen-agent-v0.2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md)
- master plan：[2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md)

## 明确不在 M1 范围内

- 真实 OpenAI-compatible HTTP provider 接入
- profile/env model config 扩展
- filesystem-backed local skills
- CLI/TUI chat workflow 扩张
- 新的工具类型扩张
- 多 provider router
