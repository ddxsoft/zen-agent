# Zen Agent 项目路线图

**目的：** 在总体设计方案之上定义更高一层的项目路线图，使 `zen-agent` 的后续开发始终围绕个人 Agent 后端平台的长期目标推进，而不是退化为局部功能重写。

**范围：** 本文档描述项目阶段、阶段目标、进入与退出条件，以及设计方案、阶段里程碑文档之间的关系。它不是实施计划。

## 规划分层

Zen Agent 的规划分为两层：

### Layer 1：项目路线图

路线图回答：

- 项目的主要开发阶段有哪些？
- 每个阶段要证明什么能力？
- 进入下一个阶段之前，哪些能力必须先稳定？

### Layer 2：阶段里程碑

阶段里程碑文档回答：

- 某个阶段内部有哪些里程碑？
- 每个里程碑需要什么验收证据？
- 哪些内容必须明确延后到后续阶段？

## 项目定位

`zen-agent` 的目标不是做企业级组织编排平台，也不是把现有 `hermes-agent` 逐文件翻译成 Rust。它的长期目标是构建一套面向单用户、长期常驻、后台多任务运行、前后端解耦、可观测可恢复的个人 Agent 后端平台。

因此，这份路线图必须同时守住两件事：

- 在近期保持工程纪律，避免基础阶段无限膨胀
- 在长期保持产品边界，避免把企业版 `multi-agent` 的治理语义误带入个人版底座

## Phase 编号冻结

自本版起，项目正式开发阶段统一冻结为 `Phase 1` 到 `Phase 5`。

- `Phase 0` 保留为已完成的前置阶段，只表示架构冻结，不再作为执行中阶段编号。
- 原总体设计方案中的 `Phase 6` 被并入 `Phase 5`，统一收口到产品化、兼容退休、发布稳定性和运维契约。
- 因此，后续路线图、里程碑和实施计划一律按 `Phase 1-5` 编号，不再出现并行的 `Phase 0-6` 执行口径。

## 阶段路线图

### Phase 1：Workspace、Control Plane 与运行时骨架

**目标：** 建立 `zen-agent` 的 Rust workspace、gRPC control-plane、`service/tui/cli` 二进制边界，以及最小可运行的后端骨架。

**核心产出：**

- Rust workspace 和 crate 图稳定
- gRPC proto 与 control-plane 边界成立
- `zen-agent-service` 可以独立启动
- `zen-agent-tui` 与 `zen-agent-cli` 成为真正的 thin client

**关键里程碑文档：**

- [2026-05-04-zen-agent-phase-1-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md)
- [2026-05-04-zen-agent-phase-1-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md)
- [2026-05-04-zen-agent-phase-2-entry-surface.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md)

**退出条件：**

- `P1-M1` 到 `P1-M4` 已完成
- 前后端解耦边界已明确
- Phase 2 不需要重新打开 workspace、proto、binary ownership 的基本假设

**不要把 Phase 1 误解为：**

- 真正可用的聊天 Agent
- 完整工具系统迁移
- memory / compression / plugin 体系建设

### Phase 2：最小聊天运行时与会话闭环

**目标：** 建立第一条端到端的个人 Agent 闭环，使 service 可以独立处理单会话、模型调用、会话持久化、事件流和基本恢复。

**核心产出：**

- Session 与 runtime event store 成立
- LLM turn loop 成立
- TUI/CLI 能通过 control-plane 驱动会话
- transcript、streaming、resume、interrupt 成立

**关键里程碑文档：**

- [2026-05-04-zen-agent-phase-2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md)
- [2026-05-04-zen-agent-session-runtime-store-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-session-runtime-store-baseline.md)
- [2026-05-04-zen-agent-minimal-turn-loop-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-minimal-turn-loop-baseline.md)
- [2026-05-04-zen-agent-transcript-and-streaming-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-transcript-and-streaming-baseline.md)
- [2026-05-04-zen-agent-resume-and-interrupt-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-resume-and-interrupt-baseline.md)

**退出条件：**

- service 已具备最小单会话可用性
- 会话不是前端内存态，而是后端运行时事实
- Phase 3 可以在稳定的 session/runtime contract 上扩展任务语义

**不要把 Phase 2 误解为：**

- 多任务调度平台
- 完整审批与后台任务编排
- 全量 Hermes 工具迁移

### Phase 3：任务/事件运行时与后台多任务能力

**目标：** 将系统从“会话型 Agent”提升为“个人后台任务运行时”，让任务、工具活动、审批、后台 job 和多任务观测成为一等能力。

**核心产出：**

- 显式任务生命周期
- 工具活动与审批状态机
- 后台任务与调度能力
- 多任务观察与控制面

**关键里程碑文档：**

- [2026-05-04-zen-agent-phase-3-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md)
- [2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md)
- [2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md)
- [2026-05-04-zen-agent-background-job-and-scheduler-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-background-job-and-scheduler-baseline.md)
- [2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md)
- [2026-05-04-zen-agent-phase-3-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-closure.md)

**退出条件：**

- 后端可长期运行多个任务
- 前端断开不影响任务推进
- 多任务状态可以被观察、恢复和控制

**不要把 Phase 3 误解为：**

- 企业式 workflow orchestration
- multi-role governance
- organization/team projection

### Phase 4：记忆、工具迁移与运行时加固

**目标：** 在稳定的任务运行时之上补齐个人 Agent 的长期使用能力，包括 memory、compression、恢复、工具兼容与策略硬化。

**核心产出：**

- 个人记忆基座
- compression / recovery 语义稳定
- 高频工具可通过兼容层或原生 Rust 工具消费
- policy / budget / sandbox contract 明确

**关键里程碑文档：**

- [2026-05-04-zen-agent-phase-4-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md)
- [2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md)

**退出条件：**

- 长会话不再依赖临时性补丁恢复
- 核心高频工具路径可用
- 个人级策略控制被正式建模

**不要把 Phase 4 误解为：**

- 全量外围生态迁移完成
- 企业级安全合规平台
- 无限扩展的抽象工具框架

### Phase 5：产品化、生态接口与发布姿态

**目标：** 把已经稳定的个人 Agent 后端平台推进到可分发、可运维、可扩展、可发布的产品姿态。

**核心产出：**

- gateway / plugins / skills 的稳定接入路径
- CLI 管理命令、profile/config migration 与 skills/context 产品面收口
- 运维、观测、诊断产品面
- packaging、部署与发布契约
- Python 旧路径的兼容收口与退休计划
- 性能与稳定性优化收口

**关键里程碑文档：**

- [2026-05-04-zen-agent-phase-5-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md)
- [2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md)
- [2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md)
- [2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md)
- [2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md)
- [2026-05-05-zen-agent-v0.1-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md)

**退出条件：**

- v0.1 产品姿态成立
- 个人版项目边界未被破坏
- 发布与运维不再依赖开发期脚手架

**不要把 Phase 5 误解为：**

- 企业版 control-plane 扩张
- 多租户 SaaS 平台
- team / namespace / operator cockpit 产品

## 跨阶段约束

应按以下规则理解这份路线图：

1. 每个阶段必须证明一个能力边界，而不只是增加更多代码。
2. 个人版边界必须在所有阶段保持稳定，不能因为技术借鉴而滑向企业版治理模型。
3. 如果某个工作同时跨越多个阶段的问题域，它大概率就太宽了。
4. `service` 必须始终是运行时真相源，前端只能消费 control-plane。
5. 只有当前阶段的 contract 稳定后，才允许把更多外围能力接到平台上。

## 与现有文档的关系

- 这份路线图是最上层开发文档。
- 阶段级里程碑文档位于它之下。
- 总体设计方案提供架构方向和产品边界。

当前结构如下：

- 总体设计方案：[2026-05-04-zen-agent-rust-refactor-design.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-rust-refactor-design.md)
- 项目路线图：[2026-05-04-zen-agent-project-roadmap.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md)
- Phase 1 里程碑：[2026-05-04-zen-agent-phase-1-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md)
- Phase 2 里程碑：[2026-05-04-zen-agent-phase-2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md)
- Phase 3 里程碑：[2026-05-04-zen-agent-phase-3-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-development-milestones.md)
- Phase 4 里程碑：[2026-05-04-zen-agent-phase-4-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md)
- Phase 5 里程碑：[2026-05-04-zen-agent-phase-5-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md)

## 当前状态

截至 `2026-05-04`，项目当前状态应理解为：

- 总体设计方案已形成
- `Phase 0` 架构冻结已完成，并作为 `Phase 1` 的前置输入存在
- 项目定位、设计原则、设计目标与项目界限已明确
- 开发文档体系已开始建立
- 当前活跃入口应为 `Phase 1`

## 当前规划建议

当前应保持以下重点：

- 项目级路线图：`Phase 1-5` 编号体系已具备冻结条件
- 阶段级里程碑：应围绕 `Phase 1` 到 `Phase 5` 稳定下来
- 后续实现工作：必须先服务于 `Phase 1` 的 control-plane 与运行时骨架，而不是提前展开到 Phase 3+ 的高级能力
