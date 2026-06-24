下面是对 OpenHuman（`D:\openhuman\src\openhuman\context\`）与 zen-agent 上下文管理的对比，以及 zen-agent 可借鉴的方向。

> 评估边界说明
>
> - 本文只讨论 `context shaping / prompt assembly / compaction / memory injection`，不讨论 managed runtime、dependency preparation、runtime source policy、cache lifecycle 等 `v0.7.8` / `v0.7.9` 已完成主线。
> - `zen-agent` 当前并非“纯 manual runtime”架构；Node / Python managed runtime、explicit bootstrap、plugin/skill/MCP runtime integration 与 service-owned operator surfaces 已在 `v0.7.8` / `v0.7.9` 落地。本文的结论仅针对上下文管理链路。
> - 因此，本文的正确借鉴姿势不是照搬 OpenHuman 的 in-memory history mutate，而是把其 `Guard → Pipeline → Summarizer → SessionMemory` 编排模式映射到 zen-agent 现有的 `runtime_events + projection + evidence` 模型上。

------

## 1. 架构对比：两种哲学

| 维度        | OpenHuman                                                    | zen-agent                                                    |
| :---------- | :----------------------------------------------------------- | :----------------------------------------------------------- |
| 模块形态    | 单一 `context/` 模块 + 每 session 一个 `ContextManager`      | 分散在 `session/workflow/*`、`session_runtime`、`memory/`、`zen-agent-core` |
| 真相来源    | 内存中的 `history: Vec<ConversationMessage>`，就地 mutate    | `runtime_events` 事件溯源 + SQLite projection 持久化         |
| 压缩时机    | 每次 provider 调用前（含 tool loop 每一轮）                  | 目前主要在 `SubmitPrompt` / replay 组装时估算与重建 projection，tool loop 内统一 reduction 入口仍不足 |
| 压力感知    | Provider 返回的 `UsageInfo`（真实 input/output tokens ÷ context_window） | 本地字符估算，固定 `max_context_units = 8000`                |
| Memory 注入 | Query 驱动：语义 recall + 相关性分数 + 字符预算              | Scope 驱动：按 USER→WORKSPACE→SESSION 全量加载               |
| LLM 压缩    | Stage 4 autocompact + 超大 tool result 的 summarizer 子 agent | 启发式截断（`compress_transcript_for_context`）+ 规则型 tool compactor |

OpenHuman 把「shaping LLM 看到什么」集中到一个 per-session 句柄；zen-agent 更强调 event-sourced 可恢复性和 service-owned truth，但上下文逻辑仍偏分散、配置化不足。

------

## 2. OpenHuman 的分层流水线（最值得借鉴的整体模型）

OpenHuman 在 `pipeline.rs` 里定义了有序 reduction chain，并在 `turn.rs` 里 每次 model call 前 调用 `reduce_before_call`：

Stage 1  tool_result_budget     → 工具返回时 inline 截断（不破坏 KV cache）

Stage 2  trim_history           → 消息数硬上限（终端兜底）

Stage 3  microcompact           → 清空旧 ToolResults 正文，保留 envelope 结构

Stage 4  autocompact            → LLM 摘要压缩 history 头部

Stage 5  session_memory         → 后台 archivist 写 MEMORY.md（与 compaction 分离）

配套还有 `ContextGuard`：

- 软阈值 90% → 触发 compaction
- 硬阈值 95% + 熔断 → `ContextExhausted`
- 连续 3 次 summarizer 失败 → circuit breaker，避免无限重试

zen-agent 已有类似概念（microcompact checkpoint、reactive retry、tool output projection），但仍缺少：

1. 统一的 reduction 入口（现在是 SubmitPrompt 路径 + 若干分散函数）
2. 基于 provider 真实 usage 的 guard（而非固定 8000 units 估算）
3. 可选的 LLM 驱动 transcript autocompact（当前仍以启发式截断为主）

这里要强调一个边界：zen-agent 不应把 OpenHuman 的 “就地改写 history” 当作真相源替代物。可借鉴的是 reduction orchestration，而不是削弱 event-sourced truth。

------

## 3. 分项对比与借鉴建议

### 3.1 统一 `ContextManager`（高优先级）

OpenHuman 的 `ContextManager` 同时持有：

- `ContextPipeline`（guard + microcompact + session memory state）
- `Arc<dyn Summarizer>`（LLM 压缩 dispatch）
- `SystemPromptBuilder`（prompt 组装唯一入口）
- 全部 config knobs（`tool_result_budget_bytes`、`prefer_markdown_tool_output` 等）

zen-agent 的等价逻辑散落在 `session_runtime.rs`（约 6000+ 行）、`replay.rs`、`submit_prompt.rs`、`compression.rs`。

建议：在 `session/` 下引入 per-session `ContextManager`（或 `PromptContextService`），把以下能力收拢：

- `load_or_rebuild_session_prompt_context`
- memory/profile/skill/evidence 检索
- `assemble_turn_messages_with_trace`
- `emit_context_signal` 前的 pressure 计算
- turn loop 内的增量 reduction（若后续支持）
- provider usage / context window 归一化后的 guard 输入

好处：新 agent 类型 / channel / sub-agent 不必再改 `session_runtime` 巨文件；与 v0.5.3 bounded context refactor 方向一致。

注意：这里建议抽象的是“上下文编排服务”，不是引入新的真相源。`runtime_events`、projection、checkpoint evidence 仍应保持为服务端持久化真相。

------

### 3.2 Provider-grounded Context Guard（高优先级）

OpenHuman：

*// guard.rs — 用 provider 返回的真实 usage*

utilization = (input_tokens + output_tokens) / context_window

*// 90% → CompactionNeeded, 95% + breaker → ContextExhausted*

zen-agent：

fn estimate_context_units(messages: &[ModelMessage]) -> u32 {

​    messages.iter().map(|message| ((message.content.chars().count() + 3) / 4) as u32).sum()

}

// 固定 max = 8000，70%/90% 分级

建议：

- 消费 `ProviderUsageRecorded` runtime event 中的真实 token 数
- 从 provider profile 读取 `context_window`（v0.3 design 已规划 capability metadata）
- 在 tool loop 每一轮 model call 前 re-check，而不只在 SubmitPrompt 时估算一次
- 保留当前字符估算作为 degraded fallback，而不是一次性替换

这样能减少「估算 OK、实际超窗」的 provider 错误，也更贴合 OpenHuman 的 guard + pipeline 联动。

------

### 3.3 Query 驱动 + 有界 Memory 注入（中高优先级）

OpenHuman 的 `DefaultMemoryLoader` 设计很克制：

- 按 当前 user message 做 semantic recall，不是全量灌入
- `min_relevance_score = 0.4` 过滤低相关记忆
- `max_context_chars = 2000` 硬预算，超出即停止追加
- 分区注入：`[User working memory]`、`[Prior conversations]`（仅 `high.*` 前缀）
- 曾因「recall 把用户原话 echo 回来」主动去掉自动 semantic recall——说明 query-driven 需要防污染设计
- 提供 `MemoryCitation` 供 UI 展示出处

zen-agent 当前：

// 按 scope 全量 ORDER BY，无 query、无 score 过滤

WHERE scope = 'USER' OR (WORKSPACE ...) OR (SESSION ...)

建议（在保持 USER→WORKSPACE→SESSION 顺序合同的前提下）：

1. SESSION scope 全量保留（会话内事实不应被 recall 漏掉）
2. USER/WORKSPACE 改为 top-K + 相关性/分数过滤（未来接 embedding 时自然扩展；短期可用 keyword / memory evidence score）
3. 增加 `max_memory_context_chars` 配置与 injection budget
4. 可评估引入 working memory 命名空间（类似 `working.user.*`），承载 profile/sync 事实，但不得绕开现有 review / evidence 合同
5. 为 TUI 暴露 memory citation（zen 已有 `MemoryEvidenceChunk`，可延伸）

zen-agent 的 Memory Evidence（GOAL→SESSION→WORKSPACE）已经比 OpenHuman 更结构化；缺的是注入时的 selectivity 与 budget。

这里不建议把 SESSION 也完全 query-driven 化。会话内事实更接近 turn-local truth，漏召回的代价通常高于多注入一点上下文。

------

### 3.4 工具输出的多级压缩（中高优先级）

OpenHuman 对单条 tool result 有三档：

| 档位   | 机制                                                         | 特点                          |
| :----- | :----------------------------------------------------------- | :---------------------------- |
| 默认   | `tool_result_budget_bytes`（16KB）inline 截断                | 进 history 前执行，cache-safe |
| 中等   | `summarizer_payload_threshold_tokens`（4000）→ summarizer 子 agent | LLM 保留 identifier/facts     |
| 超大   | 超过 `summarizer_max_payload_tokens` → 仅截断                | 经济兜底                      |
| 运行时 | microcompact 清空旧 tool result 正文                         | 保留 API 结构                 |

zen-agent 有 `BuiltinToolOutputCompactor`（按 tool 类型的 JSON 规则压缩）+ 独立 projection 表，但没有 LLM summarizer 子路径，也没有 `prefer_markdown_tool_output`。

建议：

1. 保留 zen 的 原始 outcome 与 projection 分离（审计上优于 OpenHuman 就地 mutate）
2. 借鉴 OpenHuman 的 阈值分级 + 可选 LLM summarizer（可用更便宜 model，类似 `summarizer_model` 配置）
3. 评估 markdown tool output 开关（对 fs.list/grep 类工具有明显 token 收益）
4. 在 tool loop 内增加 microcompact 式 旧 tool result 降级（zen 的 checkpoint 偏 SubmitPrompt 侧，tool-heavy 长 loop 可能仍膨胀）

不建议把“压缩后的 tool result”反写为唯一事实。审计、回放、回归测试仍应依赖原始 outcome + projection/evidence 的双轨模型。

------

### 3.5 LLM Autocompact vs 启发式压缩（中优先级）

OpenHuman `ProviderSummarizer`：

- 保留最近 N 条 message 完整
- 用 LLM 将头部压成 dense system note
- 保证不拆散 `AssistantToolCalls ↔ ToolResults` 对

zen-agent `compress_transcript_for_context`：

- 超过 4 条 transcript item → 头部每条截断 160 字符
- 无 LLM，信息损失更不可控

建议：在 zen 的 projection 生命周期上增加可选 LLM compaction stage（可用 cheap model），并保留现有 heuristic 作为 degraded/fallback（projection store 失败时已有 degraded 路径，可复用该模式）。这与 v0.3「compression/recovery hardening」路线图一致。

前提是先补齐 circuit breaker 与 diagnostics，否则 LLM compaction 只会把现有复杂度进一步放大。

------

### 3.6 Compaction 熔断器（中优先级）

OpenHuman：`ContextGuard` 连续 3 次 summarizer 失败 → `compaction_disabled` → 95% 时直接 `ContextExhausted`。

zen-agent 有 reactive retry compaction，但缺少 通用 compaction circuit breaker，summarizer/projection 失败时可能反复尝试。

建议：在 `ContextProjectionStorePort` 或新 guard 上记录 consecutive failures，diagnostics 暴露 `compaction_disabled`，与 `emit_context_signal` 联动。

这一项虽然优先级不如 P0，但它是引入 LLM summarizer 前的前置条件。

------

### 3.7 Session Memory 与 Compaction 分离（中优先级，部分已有）

OpenHuman 在 `session_memory.rs` 明确：

- Compaction = 改 in-flight history，保窗口
- Session memory = 后台 archivist 写 `MEMORY.md`，跨 session 持久化
- 触发条件：token 增长 ≥4000 且 tool calls ≥8 且 turns ≥4，且 `extraction_in_progress` 防重入

zen-agent 架构 baseline 明确延后自动 memory 提取；但有 learning intent、memory evidence ingestion、profile facts。

建议：若推进自动 memory，直接采用 OpenHuman 的三阈值 + in-progress 锁模式，避免每轮写 memory；与 zen 现有 `LEARNING_INTENT` / evidence tree 审核流结合，而不是裸写 USER memory。

------

### 3.8 可配置性 + Cache 合同文档（低中优先级）

OpenHuman 的 `ContextConfig`（`config/schema/context.rs`）集中暴露：

- `enabled`、`microcompact_keep_recent`
- `autocompact_enabled`、`summarizer_model`
- 各 token/byte 阈值

zen-agent 大量 magic number 硬编码在 `submit_prompt.rs` / `compression.rs`（8000、70%、90%、4 items、160 chars）。

建议：

1. 引入 `ContextConfig` section（可先从 service config / profile 读取）
2. 文档化 projection / checkpoint / compaction 合同：哪些 stage 只影响 prompt，哪些 stage 会生成持久化 evidence

与 OpenHuman 不同，zen-agent 不应该强调“哪些 stage mutate 已发送 history”，而应强调“哪些 stage 只影响 in-flight prompt，哪些 stage 会留下可审计证据”。

------

### 3.9 System Prompt 可组合构建（低优先级）

OpenHuman：`SystemPromptBuilder` + `PromptSection` trait，main/sub-agent/channel 共用一套 section 组合。

zen-agent：`assemble_replay_messages_with_trace` 内联拼接多段字符串。

建议：把 memory/profile/skill/channel/compression/recovery 各段抽成 `PromptSection`，便于 channel/sub-agent 定制顺序而不 fork 整个 assembler。

------

## 4. zen-agent 已领先、不宜削弱的部分

借鉴 OpenHuman 时，应保留 zen-agent 的强项：

1. Event-sourced runtime truth — 比 OpenHuman 内存 history 更适合 audit、replay、thin client
2. Persisted context projection + checkpoint evidence — 可解释「压缩了什么、覆盖哪段 sequence」
3. Scope 合同（USER/WORKSPACE/SESSION）— 比 OpenHuman namespace 更利于单用户本地 AgentOS 边界
4. Graceful degradation 矩阵 — memory/profile/projection 各自 fallback，生产韧性更好
5. Reactive retry compaction — 针对 provider 错误的专门路径，OpenHuman 侧更偏通用 guard
6. Memory Evidence + review lifecycle — 比 OpenHuman 的 citation snippet 更贴近「可审核的知识」

------

## 5. 修订后的落地优先级（给 zen-agent）

| 优先级 | 借鉴项                                                       | 预期收益                           |
| :----- | :----------------------------------------------------------- | :--------------------------------- |
| P0     | 统一 `ContextManager` / `PromptContextService` + reduction 单入口 | 可维护性、bounded context refactor |
| P0     | Provider usage-based guard，tool loop 内 re-check，保留 heuristic fallback | 减少真实超窗失败                   |
| P1     | Memory 注入 budget + selective recall（仅 USER/WORKSPACE selective，保留 scope 合同） | 降 token、减噪声                   |
| P1     | Tool result 分级（budget → 规则 compact → 可选 LLM summarize），坚持 outcome / projection 双轨 | 工具密集会话稳定性                 |
| P2     | Compaction circuit breaker                                   | 避免失败循环，是 LLM compaction 前置 |
| P2     | LLM autocompact（heuristic 作 fallback）                     | 长 transcript 信息保留质量         |
| P3     | `ContextConfig` 配置面、PromptSection 组合、markdown tool output | 运维与扩展性                       |

推荐顺序上，`Compaction circuit breaker` 应早于 `LLM autocompact`，否则会先引入新的失败面，再补保护。

------

## 6. 一句话总结

OpenHuman 的核心优势是「每轮 model call 前、基于真实 usage 的分层 reduction 流水线 + query 驱动且有界的 memory 注入」，模块边界清晰、配置集中。zen-agent 的核心优势是「事件溯源 + 持久化 projection/evidence + 确定性 scope 合同 + 降级韧性」。

最值得借鉴的不是照搬 OpenHuman 的 in-memory history mutate，而是把 `Guard → Pipeline → Summarizer → SessionMemory` 的 orchestration 模式，映射到 zen-agent 的 `event store + projection store + service-owned turn loop` 上，同时补上 provider-grounded pressure 和 selective memory injection 两块明显短板。

如果后续把这篇文档继续推进成实现方案，建议下一版直接产出 `ContextManager` 接口草案，并显式标注：

- 哪些结构属于 truth
- 哪些结构属于 prompt-only projection
- 哪些结构属于 audit / diagnostics evidence

如果你希望，我可以按 P0 项草一版 zen-agent 的 `ContextManager` 模块边界与接口草案（只设计、不改代码）。
