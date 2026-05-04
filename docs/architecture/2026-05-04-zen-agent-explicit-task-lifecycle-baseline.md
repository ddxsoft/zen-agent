# Zen Agent 显式任务生命周期基线

**目的：** 冻结 `P3-M1` 的最小 task runtime contract，使 `zen-agent-service` 从 session-driven chat loop 演进为 service-owned inline task runtime。

**范围：** 本文档只覆盖 `P3-M1` 已建立的任务聚合、任务状态机、session -> task 关联和最小 task event log。它不引入 `TaskControl`、approval store、tool activity store、background job 或 scheduler。

## What P3-M1 Establishes

- explicit task aggregate
- persisted task lifecycle state machine
- session-triggered task creation
- minimal task event log
- session snapshot 上的最新 task 关联

## Task Lifecycle State Machine

`P3-M1` 冻结如下任务状态：

- `Queued`
- `Planned`
- `Executing`
- `WaitingTool`
- `WaitingApproval`
- `Completed`
- `Failed`
- `Canceled`

当前已建立的 happy-path 是：

- `Queued -> Planned -> Executing -> Completed`

同时也冻结了后续阶段要复用的合法等待态 transition：

- `Executing -> WaitingTool`
- `Executing -> WaitingApproval`
- `WaitingTool -> Executing`
- `WaitingApproval -> Planned`
- `WaitingApproval -> Executing`

`WaitingTool` 与 `WaitingApproval` 在本阶段只作为 domain contract 占位，不要求 service 真实进入这些状态。

## Session To Task Association

`P3-M1` 中，task 是一等持久化对象，不藏在 session payload 内。

session snapshot 通过只读关联反映最近一次由该 session 触发的 task：

- `latest_task_id`
- `latest_task_lifecycle_state`

这意味着 session 仍是 control-plane 上的现有入口，但 task 已经成为 service 内部的正式运行时事实。

## Inline Task-Backed SubmitPrompt

`SubmitPrompt` 继续同步返回 assistant reply，但内部行为已经变为：

1. 校验 session 存在且未 interrupted
2. 创建持久化 `TaskRecord`
3. 记录 `TaskCreated`
4. 推进 `Queued -> Planned`
5. 推进 `Planned -> Executing`
6. 执行现有单轮模型调用
7. 成功时推进 `Executing -> Completed`
8. 失败时推进 `Executing -> Failed`

因此，`SubmitPrompt` 已经不再是“无 task 的直接执行”，而是一个同步推进 inline task 的 service-owned 行为。

## Task Event Log

`P3-M1` 只建立最小 task event log：

- `TaskCreated`
- `TaskTransitioned`

这个 event log 的目标不是一次性枚举全部细粒度事件，而是以最小成本冻结 task lifecycle facts，为 `P3-M2+` 的工具、审批和后台任务扩展提供稳定基础。

## Still Deferred

以下能力明确不属于 `P3-M1`：

- `TaskControl` RPC
- task list/get/cancel/watch 外部控制面
- tool activity lane
- approval request persistence
- background job runtime
- scheduler
- 多任务控制台或 task dashboard

## Why Waiting States Are Placeholders

`WaitingTool` 和 `WaitingApproval` 已进入 domain state machine，但没有在本阶段落地完整运行时，原因是：

- 先冻结 task aggregate 和状态机合同，比同时引入工具/审批执行面更小且更稳
- `P3-M2` 可以直接建立在这些状态位之上，而不需要回退到 session-only runtime
- 当前 service 仍保持单轮同步 `SubmitPrompt` 语义，避免在 `P3-M1` 提前引入后台执行膨胀

## Acceptance Evidence

本基线的代表性验收命令：

```bash
cargo test -p zen-agent-domain task_lifecycle_allows_minimal_phase3_happy_path -- --exact
cargo test -p zen-agent-app --test task_runtime_smoke
cargo test -p zen-agent-service grpc_submit_prompt_returns_completed_task_snapshot -- --exact
```
