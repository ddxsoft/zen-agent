# v0.20.1 — Memory Reliability Fixes

原方案日期：2026-10-04；复审修正日期：2026-10-05。当前复审修正本机验证 819 passed、0 failed、3 ignored，正式资格待集成，`release_ready=false`。

## 文档入口

- [修复设计](../../architecture/v0.20/v0.20.1/2026-10-04-zen-agent-v0.20.1-memory-reliability-design.md)
- [分阶段实施计划](2026-10-04-zen-agent-v0.20.1-memory-reliability-implementation-plan.md)
- [实施进度与实际测试证据](2026-10-04-zen-agent-v0.20.1-implementation-progress.md)
- [最终开发验证记录](2026-10-04-zen-agent-v0.20.1-validation-notes.md)
- [15项修复收尾与发布阻断](2026-10-04-zen-agent-v0.20.1-release-closure.md)
- [机器可读本机验证摘要](v0201-local-validation.json)
- [复审修正验证摘要（2026-10-05）](v0201-review-validation.json)
- [数据库升级与恢复说明](memory-migration-operations.md)
- [审评基线与原始证据](2026-10-04-zen-agent-memory-review-baseline.md)

## 发行边界

本版本只修复记忆可靠性。当前源版本 `0.20.0-alpha.1`，审查提交 `2fba1dbdab05f7ffc92f8b8f3b0861d49b346acf`。可独立开发；正式资格验证在 stable v0.20.0 完成后，对集成提交重新执行。本次实施保留 Cargo 版本，正式版本身份和集成资格在发行阶段建立。

## 分阶段里程碑

| 阶段 | 交付物 | 依赖 | 退出条件 | 状态 |
| --- | --- | --- | --- | --- |
| M1 写入安全 | 统一脱敏、可信来源权限、历史读取保护 | 审评基线 | MR01/MR15 反例通过，普通文本不退化，无可信权限提升 | 开发验证通过 |
| M2 持久化与去重 | v2 key、canonical admission、事务关联、迁移基础 | M1 | MR02/MR03，双连接并发、注入失败与旧库恢复通过 | 开发验证通过 |
| M3 后台归档 | 正确 gate、session progress、CAS、有界页和预算 | M2 | MR04/MR05/MR06，多会话/重启/重复 backlog 不丢事件 | 开发验证通过 |
| M4 召回可靠性 | optional failure 隔离、FTS guards/BM25、vector freshness、importance | M1/M2 | MR07/MR10/MR11/MR12/MR13，三模式与回退路径通过 | 开发验证通过 |
| M5 证据与发行验收 | 实际 diagnostics/Evidence/Shadow、真实语料、迁移演练、release closure | M3/M4 | MR08/MR09/MR14，全 15 项与最终资格 gate 通过 | 开发验证通过；正式资格待集成 |

实施顺序 M1→M2→M3→M4→M5；M4 的 adapter 工作可以在 M2 后独立开展，但不要求并行代理。每项独立测试和提交，阶段完成后保留检查点，不用一次大提交隐藏行为变更。M1/M2 的数据保护无需等待所有召回优化完成才评审。

## 缺陷到任务的追踪矩阵

编号沿用审评次序；P1/P2 是审评优先级，状态不因方案编写而关闭。

| 编号 | 优先级 | 缺陷 | 实施任务 | 必需反例/验收 | 状态 |
| --- | --- | --- | --- | --- | --- |
| MR01 | P1 | JSON/空格密钥漏脱敏 | M1-T1 | JSON、嵌套、空格/冒号、引用、UTF-8、历史读取、截断、幂等 | 开发验证通过 |
| MR02 | P2 | duplicate REPLACE canonical candidate | M2-T2 | Accepted/Proposed 均保留 ID、关联、importance；并发与事务回滚 | 开发验证通过 |
| MR03 | P2 | WORKSPACE key 缺 namespace | M2-T1、M2-T3 | 两 workspace 相同内容独立；USER 相同内容全局去重；旧库迁移 | 开发验证通过 |
| MR04 | P2 | minimum tools 不足仍 fired | M3-T1 | tools=0/7/8，growth/turns 边界，零输入不转 legacy | 开发验证通过 |
| MR05 | P2 | workspace run cursor 跨 session | M3-T2、M3-T3 | A=1200 不压制 B=1；失败、重启、CAS、旧无 session run | 开发验证通过 |
| MR06 | P2 | candidate budget 在去重前消费 | M3-T3 | 前 8 个重复之后第 9 个新候选；cursor 不越过未处理事件 | 开发验证通过 |
| MR07 | P2 | vector preflight 硬失败阻断 lexical | M4-T1 | inspect/statistics/timeout/fetch 故障仍得到独立词法命中 | 开发验证通过 |
| MR08 | P2 | normalized diagnostics 虚构 hybrid/无故障 | M5-T1 | hybrid=false、FTS不可用、全部通道失败、authoritative 故障准确 | 开发验证通过 |
| MR09 | P2 | Evidence V2 虚构 mode/revision/counts | M5-T2 | Legacy/Shadow/Canary/Default/kill switch，历史事件缺席不猜测 | 开发验证通过 |
| MR10 | P2 | raw FTS 绕过禁用/完整性 | M4-T2 | 真实 raw+normalized 开关与部分 backfill；Keyword 继续 | 开发验证通过 |
| MR11 | P2 | BM25 权重列偏移 | M4-T2 | 真实等长 title-only 命中优于 body-only；新 revision 绑定 | 开发验证通过 |
| MR12 | P2 | stale vector 仍 Ready | M4-T3 | 新增、修改、scope 移动、USER 影响多 workspace、失败重建、并发变化 | 开发验证通过 |
| MR13 | P2 | importance 覆盖 vector 基础分 | M4-T4 | 700+4=704、重复调用不叠加、committed 优先、kill switch | 开发验证通过 |
| MR14 | P2 | Shadow 结果丢弃 | M5-T3 | 集合/排序差异、failure evidence、4 KiB 上限、production 不变 | 开发验证通过 |
| MR15 | P2 | 任意 tool payload 被提为 USER preference | M1-T2 | Tool/assistant/引用/否定/来源不明均不能自动写 USER | 开发验证通过 |

## 发布阻断项

复审后重新验证 MR08/MR09/MR14，以及 MR03/MR10/MR13 的边界：预算筛选后才生成 evidence/Shadow diff，Legacy 读取失败保留真实 runtime，空查询/无命中/通道不可用准确分类，USER accepted importance 跨工作区一致，FTS 不以行数相同替代 identity 覆盖，Shadow 比较事件单独降级。当前结果以复审修正摘要为准；旧 809/0/3 仅是 8ffbd161 检查点的历史记录。修正提交 `3840d63a` 已保存在主工作区；摘要用提交身份和逐文件 SHA-256 绑定实际测试源。

- 本轮记忆聚焦819 passed、0 failed、3 ignored；M5历史结果809/0/3保留。全量探索退出101，其余阻断详见validation notes。审评时162项旧smoke不能替代新增反例。
- 当前 v0.20.0 尚处于 alpha 源版本；不能宣布 v0.20.1 已具备正式发行基线。
- 数据库迁移必须有一致性备份、重复执行和失败回滚证据；不可将已覆盖的历史候选当作自动恢复。
- 任何必需资格测试未执行或失败、版本/提交/配置变化后证据失效，均保持 `release_ready=false`。

## 后续能力议题（此次不实施）

生产 importance 自动提案、按需事实读取、人工候选审批、遗忘/纠错/冲突生命周期、真正语义向量检索和多租户，需要分别设计与排期；旧文档中明确延后的能力不算本次新增缺陷。真实语料先用于验证本次可靠性，不以统计通过宣称这些能力已经补齐。
