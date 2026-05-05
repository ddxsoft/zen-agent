# Zen Agent Phase 2 开发里程碑与规划约束

**目的：** 定义 `Phase 2` 的里程碑层，使 `zen-agent` 从空骨架进入第一条端到端单会话 Agent 闭环。

**范围：** 本文档定义 `Phase 2` 的里程碑、验收边界和规划护栏。它不是实施计划。

## Phase 2 的阶段目标

`Phase 2` 的目标不是把 `hermes-agent` 全量迁移，而是证明：

- service 可以独立承载单会话运行时
- 会话、事件、模型调用、streaming、恢复不是前端内存态
- control-plane 已足以支撑最小聊天闭环

## 当前架构约束

## Phase 2 前置依赖

`Phase 2` 的所有里程碑都建立在 `P1-M4` 已冻结的收口产物之上：

- [2026-05-04-zen-agent-phase-1-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md)
- [2026-05-04-zen-agent-phase-2-entry-surface.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md)

这意味着 `Phase 2` 应在既有 workspace、binary ownership、`zenagent.control.v1` package 和 thin client 假设上增量扩展，而不是重新设计 `Phase 1` 骨架。

每一个 `Phase 2` 里程碑都必须保持以下约束：

- session 和 runtime event 必须后端持久化
- LLM turn loop 必须服务于后续任务运行时，而不是再次写成前端型 REPL
- transcript 和 stream 必须来自 service 投影或事件流
- 不提前扩张到多任务调度和复杂工具系统

## Phase 2 里程碑路线图

### P2-M1：Session 与 runtime event store 基线

**目标：** 建立单会话运行所需的后端状态存储基础。

**实施与基线文档：**

- [2026-05-04-p2-m1-session-and-runtime-event-store-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p2-m1-session-and-runtime-event-store-baseline-implementation-plan.md)
- [2026-05-04-zen-agent-session-runtime-store-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-session-runtime-store-baseline.md)

**成功标志：**

- session store 成立
- runtime event store 成立
- 会话与事件可以被关联和查询
- 状态不依赖前端进程内存

**主要验收证据：**

- SQLite 或等价本地状态库可端到端工作
- session/event 集成测试通过
- `StartSession` / `GetSession` gRPC smoke tests 通过

**不要把 P2-M1 扩展成：**

- 多任务事件平台
- 长期 replay 框架
- 复杂投影体系

### P2-M2：最小 LLM turn loop 基线

**目标：** 建立 service 侧的最小模型调用回合。

**实施与基线文档：**

- [2026-05-04-p2-m2-minimal-llm-turn-loop-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p2-m2-minimal-llm-turn-loop-baseline-implementation-plan.md)
- [2026-05-04-zen-agent-minimal-turn-loop-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-minimal-turn-loop-baseline.md)

**成功标志：**

- prompt 组装最小路径成立
- provider adapter 可消费最小消息格式
- 单次 user -> assistant 回合可完成

**主要验收证据：**

- LLM adapter 测试通过
- 最小 turn loop 集成测试通过
- `SubmitPrompt` control-plane smoke tests 通过

**不要把 P2-M2 扩展成：**

- 工具调用平台
- memory 注入体系
- provider 全量兼容

### P2-M3：Transcript 投影与流式返回基线

**目标：** 让前端通过 control-plane 看见后端生成的 transcript 与 streaming 事件。

**实施与基线文档：**

- [2026-05-04-p2-m3-transcript-and-streaming-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p2-m3-transcript-and-streaming-baseline-implementation-plan.md)
- [2026-05-04-zen-agent-transcript-and-streaming-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-transcript-and-streaming-baseline.md)

**成功标志：**

- transcript read model 成立
- streaming 事件可被订阅
- TUI/CLI 不再自己拼装会话事实

**主要验收证据：**

- transcript RPC 测试通过
- stream 订阅测试通过

**不要把 P2-M3 扩展成：**

- 复杂富文本渲染
- tool activity lane
- 审批或后台任务状态面

### P2-M4：Resume 与 interrupt 基线

**目标：** 建立单会话的恢复、中断和重连能力。

**实施与基线文档：**

- [2026-05-04-p2-m4-resume-and-interrupt-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p2-m4-resume-and-interrupt-baseline-implementation-plan.md)
- [2026-05-04-zen-agent-resume-and-interrupt-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-resume-and-interrupt-baseline.md)

**成功标志：**

- session 可恢复
- interrupt 请求可以被处理
- 前端断开再连接可以继续读取状态

**主要验收证据：**

- resume / interrupt 集成测试通过
- 状态一致性测试通过

**不要把 P2-M4 扩展成：**

- 多任务控制台
- 审批挂起队列
- scheduler 语义

### P2-M5：Phase 2 收口与 Phase 3 入口冻结

**目标：** 把单会话运行时 contract 冻结为后续任务运行时的稳定入口。

**成功标志：**

- session/runtime contract 被文档化
- Phase 3 不需要重新改写 Phase 2 的基本持久化语义
- 后续任务模型可以建立在现有 session/runtime surfaces 之上

**主要验收证据：**

- session、event、transcript、resume/interrupt 的集成回归测试通过
- `StartSession`、`SubmitPrompt`、transcript/stream、resume/interrupt 相关 control-plane surfaces 被文档化
- 至少一份阶段收口文档明确列出“进入 `Phase 3` 可复用的 contract”与“明确后置到 `Phase 3` 的任务/审批/后台 job 语义”

## 后续规划规则

1. Phase 2 只证明单会话后端闭环，不证明多任务平台。
2. 任何任务、审批、后台 job 的设计都必须被明确推迟到 Phase 3。
3. transcript 与 stream 必须是后端事实，不允许前端补建事实源。

## 当前建议

当前应将 `Phase 2` 的推进理解为：

- 先让状态落地
- 再让 LLM turn loop 成立
- 再把 transcript/stream 放到 control-plane
- 最后补上 resume / interrupt 与阶段收口
