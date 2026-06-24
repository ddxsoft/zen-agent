# OpenHuman vs zen-agent：记忆管理对比与借鉴建议

OpenHuman 的记忆系统是多层、可检索、可写入、带安全与生命周期的完整子系统；zen-agent 当前是scope 合同清晰、证据链完整、但检索与自动写入仍偏最小的个人 memory substrate。下面按架构对比，再给出 zen-agent 可借鉴的方向。

> 评估边界说明
>
> - 本文只讨论 memory substrate、prompt injection、memory evidence、profile facts、learning intent 与后续 recall/archivist 演进，不讨论 runtime、provider、managed bootstrap、dependency preparation 等 `v0.7.x` 已完成主线。
> - 本文默认保留 zen-agent 现有 `USER / WORKSPACE / SESSION` scope 合同、service-owned truth、memory evidence lifecycle 与 review 链，不把 OpenHuman 的自由 namespace 或 agent-local truth 直接照搬为新基线。
> - 因此，本文的正确借鉴姿势不是“把 OpenHuman memory 子系统整套移植过来”，而是在不破坏当前 contract 的前提下，引入 selective recall、write sanitization、tool-scoped rules、importance/freshness diagnostics 等能力。

------

## 1. 总体架构对比

| 维度       | OpenHuman                                                    | zen-agent                                                    |
| :--------- | :----------------------------------------------------------- | :----------------------------------------------------------- |
| 核心抽象   | `Memory` trait（store/recall/get/list/forget）               | `MemoryRecord` + `MemoryStorePort`（CRUD + scope list）      |
| Scope 模型 | 灵活 namespace（global、skill-*、tool-*、conversations、working.user.*） | 严格三层 USER / WORKSPACE / SESSION + validate 合同          |
| 检索方式   | Hybrid：graph + vector + keyword + episodic + freshness      | Scope 全量 SQL + Memory Evidence 按 GOAL→SESSION→WORKSPACE   |
| 写入路径   | Agent 工具 + PostTurnHook + Archivist + Ingestion 队列       | 内部 `remember_*` + Learning Intent 路由；已有 memory evidence / profile fact operator surface，但无面向模型的 on-demand memory recall baseline |
| 语义搜索   | 内置 embedding + smart-search                                | 架构 baseline 明确延后 embeddings/vector                     |
| 证据/审核  | Citation snippet、importance 前缀（high.*）                  | `MemoryEvidenceChunk` 完整 lifecycle/review/provenance/content-address |
| 安全       | 写入前 secret 正则 redaction                                 | 未见同等 memory-write sanitization 模块                      |
| Agent 工具 | `memory_recall` / `memory_store` / `memory_forget` + tree 工具族 | 无等价 on-demand memory 工具（memory 被动注入）              |

------

## 2. OpenHuman 记忆子系统要点

### 2.1 统一 `Memory` trait + 可插拔后端

​    async fn recall(

​        &self,

​        query: &str,

​        limit: usize,

​        opts: RecallOpts<'_>,

​    ) -> anyhow::Result<Vec<MemoryEntry>>;

- `RecallOpts` 支持 namespace、category、session_id、min_score
- 每条 `MemoryEntry` 带 score（0–1），供注入与 citation 过滤
- 实现：`UnifiedMemory`（本地 hybrid）与 `AgentMemoryBackend`（agentmemory REST smart-search）

特点：读写检索同一 trait；后端可换，agent 层不感知存储细节。

### 2.2 Hybrid 检索与可解释打分

`store/unified/query.rs` 将 graph、vector、keyword、episodic、freshness 合成 `RetrievalScoreBreakdown`，并暴露 `query_namespace_hits` / `recall_namespace_*`。

这比「按 scope 全量 ORDER BY」更适合大规模 memory；也便于调试「为什么召回这条」。

### 2.3 Namespace 分层（而非单一 flat store）

OpenHuman 用 namespace 区分用途，例如：

- `global` / 文档 namespace：长期知识
- `working.user.*`：受控 profile 事实（最多 3 条注入）
- `conversations` + `high.*` 前缀：跨会话高重要性 transcript 提取
- `tool-{tool_name}`：工具级 Critical/High 规则（见 tool_memory）
- `skill-{id}`：技能相关 memory

配合 `MemoryCategory`（Core / Daily / Conversation）做生命周期语义。

### 2.4 选择性 Prompt 注入（MemoryLoader）

`agent/memory_loader.rs` 的设计经验很值得读：

- 不再自动做 broad semantic recall（避免把用户原话 echo 回 prompt）
- 只注入 bounded blocks：`[User working memory]`、`[Prior conversations]`（仅 `high.*`）
- `min_relevance_score = 0.4`、`max_context_chars = 2000`
- 提供 `MemoryCitation` 给 UI 展示出处

zen-agent 当前是 scope 全量注入 + evidence summary，缺少 query 相关性过滤和注入字符预算。

### 2.5 Agent 可主动检索（memory_recall 工具）

​    fn description(&self) -> &str {

​        "Search memory for relevant facts in a namespace. Returns scored results ranked by relevance."

​    }

模型在需要时按 namespace + query 拉 memory，而不是每次 SubmitPrompt 灌满 context。与 OpenHuman 收缩自动注入的策略一致。

### 2.6 Tool-scoped Memory（工具记忆层）

`memory/tool_memory/`：

- 每工具独立 namespace `tool-{name}`
- 优先级 Critical / High / Normal
- `ToolMemoryCaptureHook`：PostTurn 捕获用户 edict（「never…」「don't…」）和重复 tool failure
- `ToolMemoryRulesSection`：Critical 规则 钉在 system prompt，抗 mid-session compression

zen-agent 有 profile facts、approval remembered decision，但没有 per-tool 可执行规则 memory。

### 2.7 写入安全（Safety Redaction）

`memory/safety/` 在 persist 前用正则 redact API key、JWT、PEM private key 等，并产出 `SanitizationReport`。

长期 memory 若会存 tool 输出或用户粘贴内容，这是生产必备能力；zen-agent 目前未见同级模块。

### 2.8 自动提取与后台索引（多路径）

| 路径                     | 机制                                                         | 特点                 |
| :----------------------- | :----------------------------------------------------------- | :------------------- |
| ArchivistHook            | PostTurn → FTS5 episodic + segment 边界 + profile + tree ingest | 不阻塞 hot path      |
| Session memory archivist | 阈值触发后台 sub-agent 写 `MEMORY.md`                        | 与 compaction 分离   |
| transcript_ingest        | 启发式提取 preference/decision/commitment + Importance       | 无 LLM，高 precision |
| Ingestion queue          | 文档 chunk + 实体/关系入 graph                               | 结构化知识           |

zen-agent 的 Learning Intent + Memory Evidence 更偏审核闸门；OpenHuman 更偏多源自动沉淀 + 选择性 surfaced。

### 2.9 Memory Tree（长期分层记忆）

`memory/tree/`：source → chunk → score/embed → topic/global digest → retrieval 工具（query_topic、drill_down、search_entities 等）。

与 `tree_summarizer`（hour/day/month/year 树）配合，形成 时间 + 主题 两级长期 memory，而不只靠 flat SQLite rows。

### 2.10 Sync Status 与可观测性

`sync_status` 改为 pull 式 SQL 聚合（避免 push 事件与真实 chunk 表不一致），对 operator 展示 freshness。

zen-agent 有 memory diagnostics snapshot，但缺少「同步/索引是否跟上」一类面向用户的 freshness 语义。

------

## 3. zen-agent 已领先的部分（借鉴时勿丢）

1. Scope 合同硬约束（USER 不得带 workspace/session）— 比 OpenHuman namespace 自由度高，但边界更清晰，适合单用户 AgentOS
2. Memory Evidence Tree — content-address ID、lifecycle（Admitted/Dropped/Buffered/Sealed）、review（Accepted/Pending/Rejected）、多源 provenance；OpenHuman 的 citation 更轻
3. Service-owned truth — memory 与 runtime event 同源；OpenHuman 更偏 agent 进程内 `Arc<dyn Memory>`
4. Learning Intent 审核链 — HIGH risk 必须 review；OpenHuman 多条自动写入路径需靠 heuristic/importance 自控
5. 明确延后边界 — 不 premature 做 vector plugin / 外部 memory provider，架构文档写得很清楚

------

## 4. 值得 zen-agent 借鉴的地方（按修订后优先级）

### P0 — 检索与注入模型

① Query 驱动 + 有界注入（保留 scope 合同）

借鉴 OpenHuman `MemoryLoader`，建议：

- SESSION scope：仍可全量或 top-K recent（会话内事实不应漏）
- USER / WORKSPACE：改为 `recall(query, limit, min_score)`，而非 `list_memories_for_context` 全灌
- 增加 `max_memory_context_chars`（如 2000）与 `min_relevance_score`
- 可引入 `working.user.*` 式固定前缀 sub-key（或映射到 ProfileFact），承载 sync/profile，与 evidence tree 分工；不应直接放弃 `USER / WORKSPACE / SESSION` 主合同

OpenHuman 教训：盲目 semantic recall 会 echo 用户输入 — zen 应用 score 阈值 + 固定 key 前缀 + 禁止 recall 当前 prompt 原文 等 guard。

② Agent 侧 on-demand memory 工具

在 scope 合同下提供类似 `memory_recall` 的工具（或 service-owned 只读 API），让模型按需查，减少每轮 SubmitPrompt 的 passive bloat。与 OpenHuman 收缩自动注入、保留工具检索的策略一致。

------

### P0 — 写入安全

③ Memory write sanitization

移植 OpenHuman `memory/safety` 思路：在 `create_memory` / evidence ingest / learning intent 落库前做 secret redaction，并写 runtime diagnostic（redaction count）。对个人 agent 存 tool 输出和用户粘贴内容尤其重要。

这一项与 retrieval/recall 无耦合，适合作为最早落地项之一。

------

### P1 — 分层 memory 与工具记忆

④ Tool-scoped memory rules

借鉴 `tool_memory`：

- scope 内固定前缀或结构化 key，如 `tool:native.shell.run`（或 zen 的 tool name 规范）
- PostTurn / tool failure 捕获 Critical 规则（用户 edict、重复失败）
- 在 system prompt 单独 section 注入 Critical 规则（`TOOL_MEMORY_PROMPT_CAP`），避免被 compression 挤掉

与 zen 现有 approval remembered decision 互补：一个管审批模式，一个管工具使用约束。

注意：这里推荐的是“scope 内的工具规则层”，不是把自由 namespace 引入为新的一级 contract。

⑤ Importance 分级自动提取（启发式先行）

OpenHuman `transcript_ingest/extract.rs` 用 phrase 规则 + `Importance::High/Med/Low`，只有 `high.*` 进入 `[Prior conversations]`。

zen-agent 可先在 Learning Intent / evidence ingest 前加 同等 heuristic 层：

- 高 precision 提取 preference/decision/commitment
- 写入 USER/WORKSPACE memory 或 evidence 时打 importance tag
- prompt 只 auto-surface high importance

不必一步上 LLM archivist；与 baseline「延后 auto extraction」可并行：heuristic 不算 heavy summarization。

------

### P1 — 检索基础设施（渐进式）

⑥ Recall 接口预留（首版不做 full hybrid）

即使暂不启用 embedding，也建议在 port 层扩展：

*// 概念性扩展 MemoryStorePort*

async fn recall_for_context(

​    workspace_id, session_id, query, limit, min_score

) -> Result<Vec<MemoryRecord>>;

首版可用 FTS5 / keyword，后续再接 vector，而不破坏 USER/WORKSPACE/SESSION 合同。

⑦ RetrievalScoreBreakdown 式 diagnostics

借鉴 OpenHuman 的 score breakdown，在 zen memory diagnostics 中暴露：为何选中某 evidence chunk / memory block（scope、score、goal 绑定等），方便 TUI/operator 调试。

------

### P2 — 长期记忆与后台任务

⑧ 后台 Archivist（与 context compaction 分离）

OpenHuman 明确区分：

- Compaction = 改 in-flight history
- Session memory / Archivist = 写持久 substrate（MEMORY.md、FTS5、tree）

zen-agent 若推进自动 memory，应：

- 用 token + tool_calls + turns 三阈值 触发（见 `session_memory.rs`）
- `extraction_in_progress` 防重入
- 后台 task 写 USER/WORKSPACE memory 或 seal evidence，不阻塞 SubmitPrompt

⑨ Memory Tree Lite（文件/时间分层）

不必一次做 OpenHuman 全量 tree + entity index；可先借鉴：

- 按 session/goal 的 markdown 摘要文件 + content-address chunk
- 与现有 `MemoryEvidenceChunk` 对齐，逐步演进到 topic/global digest

zen baseline 曾延后 file-based long memory docs；可作为 P3+ 增量，而非推翻 SQLite substrate。

------

### P2 — 可插拔与运维

⑩ Memory trait + 外部 backend 可选

OpenHuman `AgentMemoryBackend` 对接 agentmemory REST。zen-agent 若未来接 Honcho/mem0 类 provider，可在 port 层 做类似适配，但应坚持：

- service 仍是 truth owner
- scope 合同在 adapter 内映射，不泄漏到 agent prompt 组装

这一项明确不应进入近期主线；它是 recall port 稳定之后的远期扩展位。

⑪ Freshness / sync 可观测性

借鉴 `MemorySyncStatus`：对 evidence ingest queue、learning intent pending、index 滞后给出 pull 式状态，避免「显示已记忆但实际未索引」。

⑫ MemoryCitation 面向 UI

zen 已有 evidence provenance；可像 OpenHuman 一样为 prompt 注入的 memory 块生成 citation snippet（id、scope、score、timestamp），供 TUI 展示「这条回复参考了哪些记忆」。

------

## 5. 不宜直接照搬的部分

| OpenHuman 做法                    | 为何 zen-agent 要谨慎                                   |
| :-------------------------------- | :------------------------------------------------------ |
| 自由 namespace 替代 scope         | 会破坏 P4-M1 frozen contract；应映射而非替换            |
| 全量 hybrid vector+graph 一步到位 | baseline 已延后 embeddings；应分阶段                    |
| 大量 PostTurn 自动写入 global     | 与 learning intent 审核哲学冲突；需 importance + review |
| Agent 内 `Arc<dyn Memory>` 为真相 | zen 应坚持 SQLite + runtime event 为 service truth      |
| Memory tree 全套 RPC/工具面       | zen 工具面已很大；可先 internal retrieval，再暴露工具   |

------

## 6. 修订后的近期实施建议

如果目标是按当前仓库边界推进，而不是做长期愿景堆叠，建议把近期工作收敛为以下 5 项：

1. `MemoryStorePort` 增加 `recall_for_context(query, limit, min_score)`，首版用 keyword / FTS。
2. prompt 注入从“全量 scope 灌入”改成“SESSION recent + USER/WORKSPACE selective recall + char budget”。
3. 在 `create_memory`、memory evidence ingest、learning intent 路由前加 write sanitization。
4. 增加 retrieval diagnostics / citation，解释为何注入某条 memory。
5. 在 scope 合同内增加 tool-scoped rules 与 importance heuristic。

而以下内容应明确后置：

- vector / embedding
- graph / entity index
- full memory tree
- external memory backend
- 大规模自动 archivist / LLM summarization

------

## 7. 对照表：能力矩阵

| 能力                    | OpenHuman                  | zen-agent              | 借鉴建议                         |
| :---------------------- | :------------------------- | :--------------------- | :------------------------------- |
| Scope/namespace 合同    | 灵活 namespace             | 严格 USER/WS/SESSION   | 在 scope 内加 sub-key/importance |
| Semantic recall         | ✅ hybrid                   | ❌ 延后                 | Port 预留 + FTS 首版             |
| Prompt 注入             | Query + budget             | Scope 全量             | P0：selective injection          |
| Agent memory 工具       | ✅                          | ❌                      | P0：recall 工具                  |
| Write sanitization      | ✅                          | ❌                      | P0：redaction                    |
| Tool memory             | ✅                          | ❌                      | P1：tool-* rules                 |
| Evidence + review       | 轻量 citation              | ✅ 完整 MEL             | 加 UI citation                   |
| Auto extract            | 多路径 heuristic+archivist | 延后 + learning intent | P1：heuristic + 阈值 archivist   |
| External memory backend | agentmemory                | 无                     | P2：port adapter                 |
| Graph/entity            | ✅                          | ❌                      | P2+ 可选                         |
| Memory tree             | ✅ 大型                     | ❌                      | P2+ lite 版                      |

------

## 8. 总结

OpenHuman 记忆系统的核心是：trait 统一读写检索、namespace 分层、hybrid recall、选择性注入、工具可主动查、写入前 redaction、PostTurn/Archivist 多路沉淀、importance 控制 auto-surface。

zen-agent 的核心是：scope 合同、evidence 生命周期与 provenance、service-owned 写入、learning 审核链、确定性 injection 顺序。

最值得 zen-agent 借鉴的，不是立刻复制 vector/graph/tree，而是：

1. 从「全量 scope 灌 prompt」改为「query + score + char budget + on-demand 工具」
2. 补齐 memory write safety 与 tool-scoped rules
3. 用 heuristic importance + 阈值后台 archivist 启动自动沉淀，且与 compaction 严格分离
4. 在 port/diagnostics 层为 future hybrid recall 留接口，分阶段落地

换句话说，这篇对比文档若用于近期实施，应服务于 `selective recall + sanitization + diagnostics + tool rules`，而不是把 OpenHuman 的长期 memory 形态整体搬进 zen-agent。

若你希望下一步落地，我可以按 zen-agent 现有 crate 结构，草一版「`MemoryRecallPort` + selective injection + redaction hook」的最小改动设计（只设计、不改代码）。
