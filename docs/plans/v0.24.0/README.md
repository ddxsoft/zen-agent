# v0.24.0 架构收敛与减法重构

日期：2026-11-17。状态：**设计与实施计划已就绪，开发未开始，0/12 项（M1–M3）**。分析与源码基线 `00d7a7c7`（紧接 `v0.23.1` S0–S3 收口）；实际 Cargo 版本 `0.20.0-alpha.1`、`implementation_complete=false`、`release_ready=false`。

## 版本定位与开发次序

基于 [整体架构审评报告](../../architecture/2026-11-17-zen-agent-architecture-overdesign-and-overlap-review.md)，本版（`v0.24.0`）定位为**架构减法收敛与核心缺陷修复专项版本**，覆盖 `M1` / `M2` / `M3` 三个里程碑。

**开发次序约定**：先集中完成 **`v0.24.0`（`M1` → `M2` → `M3`）** 的结构收敛与核心缺陷修复，再基于收敛后的清晰代码基线推进此前顺延的 [v0.22.4 日常编程代理](../v0.22.4/README.md) 等新特性开发。

## 文档入口

| 文档 | 用途 |
|---|---|
| [架构审评报告](../../architecture/2026-11-17-zen-agent-architecture-overdesign-and-overlap-review.md) | 20 个包体量统计、五维评分、五大过度设计症状与八大重叠域取证 |
| [重构设计方案](../../architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-architecture-convergence-design.md) | RD01–RD09 核心重构决策、量化收敛目标与风险回退措施 |
| [里程碑与任务台账](../../architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-development-milestones.md) | M1–M3 阶段硬出口、12 项任务台账、需求覆盖与工程纪律 |
| [分步实施计划](2026-11-17-v0.24.0-architecture-convergence-implementation-plan.md) | 12 项任务逐文件修改清单、验证命令与 Git 提交步骤 |
| [前置版本：v0.23.1 验收报告](../../architecture/v0.23/v0.23.1/2026-11-16-zen-agent-v0.23.1-acceptance-report.md) | 团队平台稳定化 S0–S3 既有成果与基线边界 |
| [后续版本：v0.22.4 编程代理](../v0.22.4/README.md) | 待 `v0.24.0` 收敛完成后重启的新特性规划 |

## 本版范围（M1–M3）

| 阶段 | 任务数 | 核心交付 | 阶段硬出口 |
|---|---:|---|---|
| **M1 (P0)** | 4 (`M1-T1`~`M1-T4`) | 解绑源码文本断言测试；清理 45 个空壳文件与退役通道；修复 `memory.recall_on_demand` 空正文与 `BoundedFrontier` 抹除对话缺陷 | 全工作区编译 0 警告；记忆召回与长会话压缩可用 |
| **M2 (P1)** | 4 (`M2-T1`~`M2-T4`) | Workspace 收敛至 14 包并切断客户端后端依赖；拍平 `zen-agent-app` 6 层转发与拆分上帝服务；聚合 79 Store Port；统一上下文压缩与审批模型 | `zen-agent-client` 脱离后端依赖；6 层转发与 24 泛型签名消除 |
| **M3 (P2–P3)** | 4 (`M3-T1`~`M3-T4`) | 泛型 `BoundedHandleCache<K, V>` 合并 5 套缓存；收敛 Prompt 记忆注入消除 N+1；合并 3 张异步作业表；宏化 DTO 映射、统一 HTTP 入口并移除 16MiB 线程栈 | 冗余缓存/作业表/手工映射收敛；默认栈测试全绿 |

## 下一步

准备启动实施时，建议按 **M1 → M2 → M3** 顺序在隔离工作区或子代理驱动下逐项执行 [分步实施计划](2026-11-17-v0.24.0-architecture-convergence-implementation-plan.md) 中的 Task，并在每个里程碑出口更新 [里程碑与任务台账](../../architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-development-milestones.md) 状态与验证记录。
