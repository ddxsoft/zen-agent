# v0.22.3 记忆检索与历史证据增强

日期：2026-10-29，更新：2026-10-31。状态：**M0验收、M1定向资格、M2/M3工程及M3-T5文档演练已完成；M3-T4整体资格仍未通过**。分析基线 `bb5ee4c262b0892c96d31792438e54a8b3d48bcf`；实际 Cargo 版本仍为 `0.20.0-alpha.1`，`m0_acceptance_complete=true`、`implementation_complete=false`、`release_ready=false`。

## 版本安排

用户于 2026-10-29 确认调整：**v0.22.3 记忆检索与历史证据增强优先开发 → v0.22.4 日常编程代理后续开发**。原编程代理的设计、里程碑及三份实施计划已迁移到 v0.22.4，本目录不再承载编程代理任务。

| 文档 | 用途 |
| --- | --- |
| [优化方案](../../superpowers/specs/2026-10-29-memory-knowledge-evidence-optimization-proposal.md) | 源码依据、协作方式、模块改动落点、验收和上线回退策略 |
| [增量设计](../../architecture/v0.22/v0.22.3/2026-10-29-zen-agent-v0.22.3-memory-evidence-design.md) | ME01–ME10、模型与索引决策、接口、授权和预算 |
| [里程碑与任务台账](../../architecture/v0.22/v0.22.3/2026-10-29-zen-agent-v0.22.3-development-milestones.md) | 20项任务、依赖、状态和需求覆盖 |
| [验证记录与后续边界](2026-10-29-zen-agent-v0.22.3-validation-notes.md) | M0 实际测试、基线差异、模型实验及用户验收确认 |
| [M3-T4整体验证记录](2026-10-31-zen-agent-v0.22.3-m3-t4-validation-notes.md) | 自动验证已完成；回答质量未验证，文件/历史效果缺口保留，整体未通过 |
| [M3-T5操作指南](../../operations/2026-10-29-zen-agent-v0.22.3-retrieval-guide.md) / [演练记录](2026-10-31-zen-agent-v0.22.3-m3-t5-validation-notes.md) | 文档与新profile演练已交付；全关闭、模型/门禁、重建、历史回读、反馈保留、备份恢复和具名回退 |
| [模型锁与本地准备](../../../packaging/embeddings/v0.22.3/README.md) | 精确 revision、文件摘要、许可证和两平台布局 |
| [实施总计划](../../superpowers/plans/2026-10-29-v0.22.3-memory-evidence-implementation-plan.md) | M0三项基础任务、M3两项整体验收任务及执行约束 |
| [语义记忆子计划](../../superpowers/plans/2026-10-29-v0.22.3-semantic-memory-implementation-plan.md) | M1七项：真实嵌入、数值索引、融合、生产接线与资格验证 |
| [历史证据子计划](../../superpowers/plans/2026-10-29-v0.22.3-history-evidence-implementation-plan.md) | M2五项：逐turn授权、投影、搜索、锚点回读及工具 |
| [知识反馈子计划](../../superpowers/plans/2026-10-29-v0.22.3-knowledge-feedback-implementation-plan.md) | M3前三项：使用关联、模型观察、人工反馈和报告 |
| [v0.22.4 编程代理规划](../v0.22.4/README.md) | 推后的编程代理设计与18项未实施任务 |
| [v0.22.2 文档交付](../v0.22.2/README.md) | 已有文档交付及其独立验证边界 |

## 本版范围

| 阶段 | 交付 |
| --- | --- |
| M0 | 中文、混合语言及英文基线、独立验收留出集和文本处理契约 |
| M1 | 实际本地嵌入、版本化向量索引、召回融合、重建与故障降级 |
| M2 | 模型可用的跨授权会话搜索、消息锚点原文回读和有界引用 |
| M3 | 搜索、读取、引用和显式反馈关联，区分使用信号与正确性 |

任务数量为 M0 3项、M1 7项、M2 5项、M3 5项，共20项；每项列出文件、接口、前置依赖、反例、验证命令和完成条件。推荐从M0评测基线及模型可行性开始，再推进语义记忆、历史证据和反馈，最后整体验收。

SurfSense 和其他新外部知识服务接入继续暂缓。结构化沉淀、技能维护和缓存优化保留为尚未分配版本的后续方向，不属于本版或 v0.22.4 编程代理。

## 阶段推进记录

已在当前主工作区顺序执行 M0，未使用子代理。M0-T1 的语料与评测器已落地，语料人工复核已由用户确认；M0-T2 的共享边界、FTS v2 回填与降级测试通过；M0-T3 已有 Windows/Linux 真实模型推理及 native 中止证据，模型锁人工复核及 Windows 进程禁网验证均已由用户确认，Linux 完成禁网实验。[人工复核确认记录](evidence/human-review-confirmation.json)绑定冻结文件摘要；[Windows 禁网确认记录](evidence/windows-network-verification-confirmation.json)保留用户确认及证据边界，详细实验见验证记录。

2026-10-30 更新：M0 阶段验收已收口，M1 本地语义记忆七项工程及定向检索资格验证已在主工作区顺序完成，137 项定向回归通过。[M1 实施与验证记录](2026-10-29-zen-agent-v0.22.3-m1-validation-notes.md)单独记录新实现，保留 M0 的历史实验摘要。M0/M1 已提交为 `2b690ca1`。M2 已顺序推进至 T5 生产工具接线，最新187次定向测试执行通过（175个不同测试名，含12次共享私有模块用例重复执行）；history80 Hit@5=14/60，效果缺口未解决，见[M2 验证记录](2026-10-30-zen-agent-v0.22.3-m2-validation-notes.md)。默认关闭、授权、后台投影、请求生命周期和真实服务证据流已验证，记录模型不构成真实回答质量验收。M3-T1反馈合同、存储、聚合和内部服务已验证，105次定向回归通过，见[M3记录](2026-10-30-zen-agent-v0.22.3-m3-validation-notes.md)；M3-T2真实消费/持久引用关联已验证，最终156项定向回归通过，其中tracking 13项；M3-T3工具/RPC/CLI、报告、配置和有界维护于2026-10-31完成工程验证，最终301项定向回归通过，见[T3证据](evidence/m3/t3/README.md)；反馈仍默认关闭，实际profile未改。M3-T4自动部分已于2026-10-31完成：249次组件执行/235个不同测试名通过，40故障、正式20次预热/100次实测性能和具名旧二进制迁移通过；最终门因缺240题回答轨迹独立人工复核而返回unverified，整体未通过。文件29/60（中文0/30）、history14/60质量缺口保留，见[M3-T4验证记录](2026-10-31-zen-agent-v0.22.3-m3-t4-validation-notes.md)。该阶段尚未启动M3-T5；其后交付见文末更新。当前M2/M3改动未提交；Windows M1新进程独立禁网负测未采集，implementation_complete=false、release_ready=false，版本不变。

## 检索效果修补更新（2026-10-31）

已完成中文问句及混合语言节选定位修补，最终279次组件执行/265个不同测试名通过；符号链接子断言因Windows权限跳过1组。文件Hit@5由29/60升至51/60（中文22/30），history由14/60升至39/60（中文25/30、混合仍0/15）；记忆54/60不变。保留首轮组合夹具竞态失败及修正后完整复验，见[修补验证记录](2026-10-31-zen-agent-v0.22.3-retrieval-repair-validation-notes.md)。当时M3-T5待开展；剩余质量缺口及240题回答轨迹独立人工复核仍待完成；整体未通过，版本、profile及未提交状态不变。上文旧数值是对应阶段的历史记录。

## M3-T5交付更新（2026-10-31）

[操作指南](../../operations/2026-10-29-zen-agent-v0.22.3-retrieval-guide.md)与[实际演练记录](2026-10-31-zen-agent-v0.22.3-m3-t5-validation-notes.md)已完成。新profile走通全关闭、锁定模型及空库质量门、nonce重建、历史原文、知识反馈幂等/保留与备份恢复，20项产品测试通过；328份旧证据与1,842个源绑定输入保持一致。M3-T5文档/工程交付完成，现按用户明确指令提交本轮更改；独立回答复核与剩余效果缺口保留，M3-T4整体unverified，implementation_complete=false、release_ready=false。
