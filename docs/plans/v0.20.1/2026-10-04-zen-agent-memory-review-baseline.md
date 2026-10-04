# v0.20.1 审评基线归档

以下保留 2026-10-04 原始审评内容。基线提交为 `2fba1dbdab05f7ffc92f8b8f3b0861d49b346acf`，focused smoke 的 162 passed 属于修复前审查记录，不是 v0.20.1 验收证据。报告中“本次只评审”和 target 路径是原始审查时的状态；现归档至版本计划目录。编号 1—15 对应 [追踪矩阵](README.md) 的 MR01—MR15；能力增强章节不自动纳入补丁范围。

---

# zen-agent 记忆功能设计与实现评审

日期：2026-10-04。审查基线：`master`，`2fba1dbdab05f7ffc92f8b8f3b0861d49b346acf`。

## 总体判断

基础架构方向合理：领域对象、持久化端口、SQLite 适配器、服务编排、客户端投影分层清楚；USER / WORKSPACE / SESSION 的作用域有正式约束；候选沉淀与已写入记忆分开；会话压缩保留为上下文投影；新召回路径按 identity 合并，再执行相关性门槛、重要性加权和预算选择。

实现成熟度存在差异：存储、基础召回、人工 importance override 已具备产品入口；后台沉淀仍是显式开启的 pilot；importance 的自动提案没有接入正常生产流程。脱敏、去重、归档进度和诊断证据存在可定位缺陷。因此，目前不宜把它评价为已经可靠闭环的长期记忆系统。

本次只评审，没有修改产品源码。复现材料与本报告放在被忽略的 `target/memory-review/` 内。

## 已确认的实现问题

P1 表示应优先修复；P2 表示应纳入正常修复计划。涉及显式启用功能的条目注明了适用条件。

### 1. [P1] 写入脱敏漏掉 JSON 与带空格的密钥

位置：[prompt_sanitization.rs:30](../../../crates/zen-agent-app/src/session/workflow/prompt_sanitization.rs#L30)，写入入口：[write.rs:12](../../../crates/zen-agent-app/src/memory/workflow/write.rs#L12)。

处理方式是先按空白分词，再识别 token 起始的 `sk-` 或 `api_key=`、`token=`、`secret=`。实际源码复现：

```text
api_key=synthetic-secret                    -> api_key=[REDACTED]
{"api_key":"sk-synthetic-review-secret"}   -> 原样保留
token= synthetic-review-secret             -> token=[REDACTED] synthetic-review-secret
api_key: synthetic-review-secret           -> 原样保留
```

普通记忆写入调用该函数，随后直接保存。MemoryRecord 的 validation 只校验 scope 组合，未再拒绝这些值；prompt section 清洗也复用相同函数。因此这些常见格式能够进入持久化记忆，并在匹配召回时再次进入模型请求。这不依赖启用向量或后台归档。

建议：统一结构化字段和文本脱敏；覆盖 JSON、引号、冒号、分隔空格、大小写、嵌套凭据等输入，并在写入和模型输出边界验证已清洗结果。

### 2. [P2] 重复候选替换掉已有 Accepted / Proposed 记录

位置：[memory_store.rs:1405](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L1405)，关联 [schema.rs:2175](../../../crates/zen-agent-adapters/src/sqlite/schema.rs#L2175)、[task.rs:3031](../../../crates/zen-agent-app/src/app/services/task.rs#L3031)。适用：启用沉淀后。

重复提案生成新的 candidate ID，并标记 Skipped/Duplicate。数据库的 `duplicate_key UNIQUE` 与 `INSERT OR REPLACE` 组合会删除原候选，然后保存新的 skipped 候选。使用当前源码真实 schema/SQL 的内存 SQLite 复现显示，accepted 行变成 `('duplicate-2', 'skipped', None)`。

原 MemoryRecord 仍在，但 accepted provenance、关联 memory ID、legacy importance signal 和统计丢失；如果原候选是 ToolRule，专用工具规则投影也失去其 accepted 来源。

建议：重复请求返回已有 canonical candidate；重复审计计入 run 或独立记录。状态更新仅按 candidate ID 执行，不允许 duplicate key 替换已有候选。

### 3. [P2] WORKSPACE 去重缺少 workspace ID

位置：[memory.rs:1373](../../../crates/zen-agent-domain/src/memory.rs#L1373)、[memory_store.rs:1470](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L1470)。适用：多个 workspace 共用数据库并启用沉淀。

duplicate key 仅包含 scope、kind、rule sub-key、内容 hash，唯一约束和查询也没有 workspace。A、B 工作区写相同决策时，B 被判断为 A 的重复内容；结合上一条，B 的 skipped 行还能删除 A 的候选。真实 SQL 复现最后只剩 workspace B 的 skipped 行。

建议：WORKSPACE 的去重身份包含 workspace；SESSION 如后续支持应包含 session；USER 保持其已有全局单用户语义。此问题与设计中明确延后的多租户身份模型无关。

### 4. [P2] 未达到 minimum tool calls 也触发归档

位置：[memory.rs:1166](../../../crates/zen-agent-domain/src/memory.rs#L1166)，错误行为已写进 [background_job_runtime_smoke.rs:173](../../../crates/zen-agent-app/tests/background_job_runtime_smoke.rs#L173)。适用：显式启用 threshold archivist。

`tool_call_count < min_tool_calls` 返回 ToolCallCount，但 fired 判定又将 ToolCallCount 作为触发成功。直接调用当前编译的领域函数复现：growth=4000、turns=4、tools=0、最低 tools=8，仍返回 `fired=true`。

建议：为最低工具数不足使用独立的非触发 outcome；保留 legacy 达到工具次数阈值的成功 outcome。修正现有断言零工具调用也触发的测试，补齐各门槛上下界。

### 5. [P2] 归档 cursor 将其他会话的序号用于当前会话

位置：[task.rs:2787](../../../crates/zen-agent-app/src/app/services/task.rs#L2787)。适用：同一 workspace 多会话且启用 threshold archivist。

代码读取当前 session 的事件，却从 workspace 最新归档 run 取得 source_sequence_end。运行事件序号按 session 分配，run 记录没有 session ID。A 归档到 1200 后，B 的 1–100 号事件全部被排除。

B 即使已有 4 次 completed turn、8 次工具调用和超过 4000 字节增长，新 gate 的 growth/turns 仍被清零，转而使用旧门槛；默认旧门槛 20 turns / 12 tools 会使这次本应成功的归档不触发。某些配置下也会绕过新的增长/间隔门槛。

建议：按 `(workspace_id, session_id)` 保存成功归档进度，并排除 degraded/re-entry run 对 cursor 的影响。

### 6. [P2] 归档候选限额先于去重，后续来源可能长期饥饿

位置：[archivist.rs:29](../../../crates/zen-agent-app/src/memory/workflow/archivist.rs#L29)。适用：显式启用 archivist。

归档选择最后一段匹配历史，再从中取最早 max_candidates 条；已有候选的去重发生在后续服务层。默认 64 条来源 / 8 个候选下，前 8 条重复来源反复占用位置，第 9 条独立决策不会被处理，直到旧来源退出窗口。run 的 end 却覆盖整个来源窗口，进一步掩盖未处理内容。

建议：处理尚未扫描的来源，去重后消耗候选限额；仅推进实际扫描完成的 cursor，并记录未完成范围。

### 7. [P2] 可选向量预检查失败导致词法召回也被放弃

位置：[prompt_context.rs:198](../../../crates/zen-agent-app/src/app/services/prompt_context.rs#L198)。适用：显式启用 hybrid recall。

quality snapshot 和 vector index inspection 的 `await?` 位于执行 FTS/keyword 之前。仅索引检查、deposition 统计查询出错，就会提前返回，最终 prompt 使用 fallback_without_memory；独立词法通道尚未获得机会。旧混合路径也存在类似传播方式。

建议：将可选通道的预检查故障转换为向量禁止/降级结果，继续词法召回，并保留明确原因。

### 8. [P2] 归一化召回丢失实际通道与故障状态

位置：[retrieval.rs:164](../../../crates/zen-agent-app/src/memory/workflow/retrieval.rs#L164)、[retrieval.rs:176](../../../crates/zen-agent-app/src/memory/workflow/retrieval.rs#L176)。适用：默认归一化 prompt recall。

结果固定标记 HybridVectorFts、degraded_reason=None，fusion report 中的通道或 authoritative-store 故障没有进入公开 outcome。默认 hybrid 关闭时，诊断仍可显示 vector enabled/candidate_ready；通道或 store 故障导致的空结果又显示 below_min_score。这会误导排障与 memory-quality 统计。

建议：保留实际参与通道、gate、fusion 与 relevance rejection 的 typed evidence；只在确实没有相关结果时报告普通 zero match。

### 9. [P2] Evidence V2 固定记录默认模式，回滚证据不真实

位置：[context_evidence.rs:287](../../../crates/zen-agent-app/src/session/context_evidence.rs#L287)。

score revision 固定为 1，而当前评分 revision 为 2；configured mode 和 runtime reason 固定 ReleaseDefault；production path 仅由 candidate_count 是否存在推断，旧路径也提供此字段。Legacy、Shadow、kill switch 因而可能被记录成 Normalized/ReleaseDefault。merged_candidate_count 又用 candidate-scored 推导，普通成功召回会得到零。

建议：从真实 RecallRuntimeDecision、fusion report、scoring output 构建证据，不从旧版摘要字段猜测运行决策。

### 10. [P2] Raw FTS 绕过禁用开关和索引完整性检查

位置：[memory_store.rs:130](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L130)，调用：[recall_fusion.rs:54](../../../crates/zen-agent-app/src/memory/workflow/recall_fusion.rs#L54)。

旧入口检查 fts_recall_enabled 与 memory_fts_is_ready；新 raw channel 直接查询 FTS。默认 normalized 路径总会加载该通道，导致禁用 FTS 仍参与评分，历史 backfill 未完成时也会使用部分索引而没有 unavailable 证据。现有 disable 测试只检查开关存值。

建议：在 raw adapter 执行同样的可用性检查，返回空且带降级原因的 FTS batch，让独立 keyword channel 继续工作。补充通过真实 raw/normalized recall 验证开关行为的测试。

### 11. [P2] BM25 的标题权重传给了错误列

位置：[memory_store.rs:143](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L143)、[memory_store.rs:610](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L610)，schema：[schema.rs:2116](../../../crates/zen-agent-adapters/src/sqlite/schema.rs#L2116)。

FTS 列顺序是 memory_id UNINDEXED、title、content；`bm25(memory_fts, 4.0, 1.0)` 将 4 分配给 ID，标题与内容实际同为权重 1。内存 SQLite 中等长的标题单独命中和内容单独命中得到相同 rank；改用 `(0.0,4.0,1.0)` 后，标题 rank 更优。

建议：修正两处参数，并以标题/内容不同字段的真实命中验证排序。keyword channel 的标题 boost 不能代替 FTS 的正确配置，尤其是 keyword 扫描范围以外的条目。

### 12. [P2] 记忆变更后向量索引仍被标为 Ready

位置：[memory_store.rs:103](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L103)、[memory_store.rs:659](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L659)、[memory_store.rs:691](../../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L691)。适用：显式启用 vector/hybrid。

create/update 只同步 memories 与 FTS；vector readiness 仅检查是否有任意行，每次 rebuild 的 revision 固定为 1。alpha 记忆更新成 beta 后仍可凭旧 alpha index score 命中，而 authoritative resolution 返回新 beta 内容；新的 beta 也不会自动加入索引。scope 变化同样没有失效处理。

建议：写入事务内使相关索引失效，保存 source revision/content digest，拒绝不匹配当前记录的索引证据；显式重建成功前使用可解释的词法降级。

### 13. [P2] 旧混合路径 importance 加权覆盖向量基础分

位置：[importance.rs:108](../../../crates/zen-agent-app/src/memory/workflow/importance.rs#L108)、[importance.rs:122](../../../crates/zen-agent-app/src/memory/workflow/importance.rs#L122)。适用：hybrid 启用并使用 Legacy/kill-switch 路径。

有 score breakdown 的结果在新增 importance 时重新求和，但求和遗漏 vector/normalized component。基础分 700 的 vector 命中增加 importance=4 后可变成 4，重要记忆反而被截出 top-k。

建议：按 adapter 的评分契约保留基础相关性并追加 boost，补充回滚路径上的 vector + importance 测试。

### 14. [P2] Shadow 运行结果未形成比较证据

位置：[prompt_context.rs:124](../../../crates/zen-agent-app/src/app/services/prompt_context.rs#L124)、[prompt_context.rs:186](../../../crates/zen-agent-app/src/app/services/prompt_context.rs#L186)。适用：显式 Shadow 模式。

normalized 执行结果直接被 `let _ = ...` 丢弃，没有 legacy/normalized 的 identity、排序或故障差异记录。Shadow 增加查询成本，却无法支持计划要求的内部 sanitized diff 和上线回归判断。

建议：保留当前生产结果，同时记录有界、脱敏的比较证据，覆盖 normalized 失败情形。

### 15. [P2] 来源分类可把工具输出当成全局用户偏好

位置：[task.rs:3776](../../../crates/zen-agent-app/src/app/services/task.rs#L3776)、[archivist.rs:56](../../../crates/zen-agent-app/src/memory/workflow/archivist.rs#L56)，另有 memory service 的同类 source builder。

source builder 扫描任意事件 payload JSON，不检查 event kind 或可信字段；分类器遇到 prefer/preference 就产生 ExplicitUserEdict、USER、high。ToolCallCompleted 持久化 output_json，所以工具结果中出现相应措辞也能成为候选。若再显式开启 Preference auto_accept，就会写入全局 USER 记忆。

建议：从 typed user/operator 来源提取明确偏好；工具与 assistant 内容保留来源身份，不能自行获得 ExplicitUserEdict 权限。为否定句、引用、外部输出和模型复述增加来源判定测试。默认关闭沉淀和 auto-accept 限制了当前默认运行的影响面。

## 设计与产品成熟度

### 成立的设计取舍

- 单用户本地 USER 全局记忆、WORKSPACE 与 SESSION 的 scope 约束清楚；多租户身份延后有明文边界。
- SQLite 作为持久化主体合适；base memory 与 FTS 写入使用同一事务。
- candidate、evidence、committed memory、压缩投影分开，避免压缩摘要未经审核变为持久化事实。
- identity-first fusion 与 authoritative record resolution 有价值：多通道命中只能提供身份与评分证据，不能覆盖当前 memory 内容。
- base relevance gate 先于 scope/importance boost，排序稳定，预算与失败行为可显式解释。
- 新能力有 opt-in 与 rollback 控件；可选向量、归档失败不应成为正常对话的硬依赖。

### 应补足的产品能力与质量证据

1. **生产 importance proposal 尚未接通。** `propose_memory_importance_tag` 的唯一调用方是 `_for_test` wrapper；accepted deposition 写入也没有提出 tag。生产 list/commit/override 已有，但正常操作无法产生 heuristic proposal。v0.8.5 release closure 所说“default policy proposes only”超出了实际生产链路。需要接入真实 signal/accepted-deposition workflow，并用正常 API 测试 propose→review→commit。

2. **按需召回工具没有返回可用事实。** on_demand_recall.rs:124 清空标题，citation 没有正文，summary 只有 ID、scope、score、terms。模型获得命中元数据后仍不能读取那条事实。本轮代码中没有对应的 memory.read 工具；如果事实没有在最初 prompt recall 入选，按需 recall 不能补足其内容。模型工具结果应提供有界、已清洗事实，公开诊断保留引用与评分即可。

3. **质量语料目前主要验证规划性质。** v0192_m2_recall_quality_corpus.rs:632 的 run_case 用 `"x".repeat(...)` 建造内容并注入预设 native score，旧结果也是 fixture 提供。它不能证明真实 FTS/keyword 的中文分词、释义召回、索引完整性或实际 I/O 延迟。应增加真实 memory body + query + SQLite adapter hits + 人工相关性标签的端到端语料，再评估 recall@k、关键事实保留和错误注入。

4. **生命周期尚未完整。** 当前 MemoryRecord 没有 TTL、废弃/替代状态或冲突关系，也没有常规 forget/delete 产品入口。人工 candidate accept/reject 和 accepted ToolRule list/expire/reject 明确列为延后项，不能当成本次实现漏交；但这使纠正过时偏好、撤销错误规则和处理矛盾决策依赖后续产品能力。

5. **两套召回路径存在语义漂移。** prompt 默认 normalized；operator/model on-demand 仍调用旧 adapter。session admission、相关性刻度、FTS 可用性与 rollback 行为不同。需要统一共享 coordinator，或清楚描述各入口契约并建立相同输入/不同模式的对照测试。

6. **向量能力仍是候选实现。** 当前 SQLite memory_vector_index 保存 content_terms，召回按词项重叠计分；没有真正 embedding 的语义检索。默认关闭与候选定位是合理边界，应保持准确产品说明，并在替换算法前先解决 freshness 和 privacy admission。

7. **读取预算还需要关注分配成本。** 部分路径在 fetch_all 完整 body 后才应用 payload/candidate budget，工作记忆分区还读取整个可见记忆集合。选择结果有界不等于数据库读取和峰值内存有界；应使用受限字段、分页或 SQL-level bounds，并测试大条目/大量历史记录。

## 验证记录

- 当前源码编译的 domain memory / fusion / scoring 三组：40 passed。
- 当前源码编译的 SQLite memory runtime：45 passed。
- 当前源码编译的应用层 memory context / fusion / scoring / rollout / background job 五组：77 passed。合计 162 passed，0 failed。
- 脱敏最小复现直接 include 当前 prompt_sanitization.rs；验证 JSON、冒号和空格格式漏清洗。
- threshold 最小复现直接调用当前编译的 zen-agent-domain；验证 tools=0 仍触发，并对比正常 gate。
- 独立审查使用当前源码真实 schema/SQL 的内存 SQLite 复现，验证候选 REPLACE、跨 workspace 去重与 BM25 权重。
- 未运行全 workspace 回归；focused smoke 通过不意味着上述未覆盖边界正确。

## 建议修复顺序

1. 写入脱敏与来源权限；候选保留、scope 去重和事务边界。
2. 归档门槛、会话 cursor、候选消费进度，并更正测试中固化的错误行为。
3. 真实 recall evidence、FTS 禁用/完整性、可选向量故障降级及索引 freshness。
4. 接通 importance proposal、按需事实读取、纠错/遗忘能力；建立真实端到端检索质量语料。

以上排序基于数据与记忆语义的正确性优先于增加后端类型。当前架构可以承载这些改进，不需要先重写整个记忆子系统。
