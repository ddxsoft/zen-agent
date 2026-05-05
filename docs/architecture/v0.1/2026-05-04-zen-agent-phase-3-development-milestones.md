# Zen Agent Phase 3 开发里程碑与规划约束

**目的：** 定义 `Phase 3` 的里程碑层，使 `zen-agent` 从单会话 Agent 演进到长期后台多任务运行时。

**范围：** 本文档定义 `Phase 3` 的里程碑、验收边界和规划护栏。它不是实施计划。

## Phase 3 的阶段目标

`Phase 3` 的目标是把“任务、事件、审批、后台 job、多任务观察”做成正式能力，使 `zen-agent` 真正具备个人后端平台姿态。

## 当前架构约束

每一个 `Phase 3` 里程碑都必须保持以下约束：

- 任务必须是一等对象，而不是会话附属状态
- 后台任务必须由 service 持有，而不是由前端驱动
- 审批与等待态必须是显式状态机
- 不引入企业版 workflow / role / execution team 语义

## Phase 3 里程碑路线图

### P3-M1：显式任务生命周期基线

**目标：** 建立个人版任务聚合和状态机。

**实施计划：**

- [2026-05-04-p3-m1-explicit-task-lifecycle-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p3-m1-explicit-task-lifecycle-baseline-implementation-plan.md)

**基线文档：**

- [2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-explicit-task-lifecycle-baseline.md)

**成功标志：**

- `Queued -> Planned -> Executing -> WaitingTool -> WaitingApproval -> Completed/Failed/Canceled` 成立
- 会话可以触发任务
- 任务与事件可关联

**主要验收证据：**

- task aggregate 测试通过
- session -> task 集成测试通过

### P3-M2：工具活动与审批状态机基线

**目标：** 让工具调用、审批等待、拒绝/通过都成为正式运行时状态。

**实施计划：**

- [2026-05-04-p3-m2-tool-activity-and-approval-state-machine-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p3-m2-tool-activity-and-approval-state-machine-baseline-implementation-plan.md)

**基线文档：**

- [2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-tool-activity-and-approval-state-machine-baseline.md)

**成功标志：**

- tool activity 可观察
- approval request 可持久化
- `waiting_approval` 成为标准任务状态

**主要验收证据：**

- tool activity 与 approval 测试通过
- 中断/恢复后审批状态不丢失

### P3-M3：后台任务与调度基线

**目标：** 引入 service 侧后台任务、cron/job 或 deferred work 的最小运行时语义。

**实施计划：**

- [2026-05-04-p3-m3-background-job-and-scheduler-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p3-m3-background-job-and-scheduler-baseline-implementation-plan.md)

**基线文档：**

- [2026-05-04-zen-agent-background-job-and-scheduler-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-background-job-and-scheduler-baseline.md)

**成功标志：**

- 后台 job 可以注册和推进
- 前端断开不影响 job 存活
- 最小 scheduler 语义成立

**主要验收证据：**

- background job 集成测试通过
- scheduler 基线测试通过

### P3-M4：多任务观察与控制基线

**目标：** 为个人用户提供最小多任务控制面。

**实施计划：**

- [2026-05-04-p3-m4-multi-task-observability-and-control-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p3-m4-multi-task-observability-and-control-baseline-implementation-plan.md)

**基线文档：**

- [2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-multi-task-observability-and-control-baseline.md)

**成功标志：**

- list tasks / get task / cancel task / watch task events 成立
- 多任务状态可被统一观察
- 任务不是隐藏在 session 内部

**主要验收证据：**

- gRPC task control 测试通过
- TUI/CLI 多任务观察 smoke test 通过

### P3-M5：Phase 3 收口与长期后台运行入口冻结

**目标：** 把长期后台多任务运行能力冻结为产品级稳定前提。

**实施计划：**

- [2026-05-04-p3-m5-phase-3-closure-and-long-running-runtime-entry-freeze-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p3-m5-phase-3-closure-and-long-running-runtime-entry-freeze-implementation-plan.md)

**收口文档：**

- [2026-05-04-zen-agent-phase-3-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-3-closure.md)

**成功标志：**

- 前端断开后后端继续执行成为明确 contract
- 多任务状态与等待态语义被文档化
- 后续 memory/tool hardening 可建立在稳定任务运行时之上

**主要验收证据：**

- task lifecycle、tool activity、approval、background job、task control 的集成回归测试通过
- 断开前端后继续执行并在重连后恢复观察的端到端 smoke test 通过
- 至少一份阶段收口文档明确列出任务状态机、等待态语义、可观察/可取消/可恢复 contract，以及明确后移到 `Phase 4` 的 memory、compression、工具加固项

## 后续规划规则

1. Phase 3 是个人后台任务运行时，不是企业 orchestration 引擎。
2. 任何 team/role/workflow topology 语义都应被拒绝进入本阶段。
3. 任何任务状态必须可观察、可恢复、可取消或可继续推进。

## 当前建议

当前应将 `Phase 3` 的推进理解为：

- 先把任务状态机显式化
- 再接入工具和审批
- 再引入后台 job 与 scheduler
- 最后补齐多任务观察与控制
