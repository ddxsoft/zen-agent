# v0.22.3 记忆检索与历史证据增强

日期：2026-10-29。状态：**M0 阶段验收已完成；语料、模型锁人工复核及 Windows 禁网验证已由用户确认**。分析基线 `bb5ee4c262b0892c96d31792438e54a8b3d48bcf`；实际 Cargo 版本仍为 `0.20.0-alpha.1`，`m0_acceptance_complete=true`、`implementation_complete=false`、`release_ready=false`。

## 版本安排

用户于 2026-10-29 确认调整：**v0.22.3 记忆检索与历史证据增强优先开发 → v0.22.4 日常编程代理后续开发**。原编程代理的设计、里程碑及三份实施计划已迁移到 v0.22.4，本目录不再承载编程代理任务。

| 文档 | 用途 |
| --- | --- |
| [优化方案](../../superpowers/specs/2026-10-29-memory-knowledge-evidence-optimization-proposal.md) | 源码依据、协作方式、模块改动落点、验收和上线回退策略 |
| [增量设计](../../architecture/v0.22/v0.22.3/2026-10-29-zen-agent-v0.22.3-memory-evidence-design.md) | ME01–ME10、模型与索引决策、接口、授权和预算 |
| [里程碑与任务台账](../../architecture/v0.22/v0.22.3/2026-10-29-zen-agent-v0.22.3-development-milestones.md) | 20项任务、依赖、状态和需求覆盖 |
| [验证记录与后续边界](2026-10-29-zen-agent-v0.22.3-validation-notes.md) | M0 实际测试、基线差异、模型实验及用户验收确认 |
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

## 下一步

已在当前主工作区顺序执行 M0，未使用子代理。M0-T1 的语料与评测器已落地，语料人工复核已由用户确认；M0-T2 的共享边界、FTS v2 回填与降级测试通过；M0-T3 已有 Windows/Linux 真实模型推理及 native 中止证据，模型锁人工复核及 Windows 进程禁网验证均已由用户确认，Linux 完成禁网实验。[人工复核确认记录](evidence/human-review-confirmation.json)绑定冻结文件摘要；[Windows 禁网确认记录](evidence/windows-network-verification-confirmation.json)保留用户确认及证据边界，详细实验见验证记录。

2026-10-30 更新：M0 阶段验收已收口，M1 本地语义记忆七项工程及定向检索资格验证已在主工作区顺序完成，137 项定向回归通过。[M1 实施与验证记录](2026-10-29-zen-agent-v0.22.3-m1-validation-notes.md)单独记录新实现，保留 M0 的历史实验摘要。M2–M3 尚未开始；当前改动未提交，整版 240 题回答质量及 M2/M3 性能门槛未验收；Windows M1 新可执行文件的独立禁网负测未采集，版本与发行状态保持未完成。
