# Zen Agent Tool Activity And Approval State Machine Baseline

**Purpose:** 冻结 `P3-M2` 的最小正式 contract，使 `zen-agent` 在 `P3-M1` 显式 task lifecycle 之上，具备 persisted tool activity、persisted approval request 和正式的 `WaitingTool` / `WaitingApproval` runtime 语义。

**Scope:** 本文档只描述 `P3-M2` 已经建立的最小能力边界。它不是后续 `P3-M3` / `P3-M4` 的任务调度、任务控制或审批队列设计。

## What P3-M2 Establishes

- persisted tool activity records
- persisted approval request records
- waiting-tool and waiting-approval runtime transitions
- approval response path
- interrupt / resume preserving pending approval state
- existing `WatchSessionEvents` surfacing tool and approval runtime events

## Tool Activity Lane

`P3-M2` 为 tool activity 引入了正式持久化对象：

- `ToolCallRecord`
- `ToolCallLifecycleState`

当前最小状态机为：

- `REQUESTED -> RUNNING`
- `REQUESTED -> DENIED`
- `RUNNING -> SUCCEEDED`
- `RUNNING -> FAILED`

当前阶段只冻结一条 deterministic route：

- `tool:echo hello world`

该路径会：

1. 创建 task 并进入 `EXECUTING`
2. 创建 persisted `tool_calls` record
3. 让 task 进入 `WAITING_TOOL`
4. 记录 `ToolCallRequested` / `ToolCallStarted` / `ToolCallCompleted`
5. 在 stub executor 成功后让 task 回到 `EXECUTING`
6. 生成 assistant completion 并结束为 `COMPLETED`

## Approval Persistence Semantics

`P3-M2` 为 approval 引入了正式持久化对象：

- `ApprovalRequestRecord`
- `ApprovalRequestState`

当前最小状态机为：

- `PENDING -> APPROVED`
- `PENDING -> DENIED`

当前 deterministic approval route 为：

- `approval:deploy prod`

该路径会：

1. 创建 task 并进入 `EXECUTING`
2. 创建 persisted `approval_requests` record
3. 让 task 进入 `WAITING_APPROVAL`
4. 记录 `ApprovalRequired`
5. 立即返回 waiting snapshot，而不是同步完成 assistant turn

## Waiting State Runtime Ownership

`P3-M2` 明确以下语义：

- `WaitingTool` 与 `WaitingApproval` 是 service-owned runtime state，不是前端临时显示态
- `tool_calls` 与 `approval_requests` 都必须可在 SQLite reopen 后重新读取
- session interrupt / resume 不改变 pending approval 的持久化状态
- approval resolution 必须通过 service 侧 `RespondApproval` 路径推进 task，而不是由前端直接修改 task state

## Approval Response Path

当前阶段只新增最小 control-plane 面：

- `ApprovalControl.RespondApproval`

其语义为：

- `approve`:
  `PENDING -> APPROVED`，task 从 `WAITING_APPROVAL` 推进到 `PLANNED -> EXECUTING -> COMPLETED`
- `deny`:
  `PENDING -> DENIED`，task 从 `WAITING_APPROVAL` 推进到 `CANCELED`

之所以只增加 `RespondApproval`，而不是完整 approval queue / task control 面，是为了先冻结最小可测试 runtime seam，再把任务控制与后台调度延后到后续里程碑。

## Deterministic Prompt Routes

`P3-M2` 只引入两条 deterministic baseline route：

- `tool:echo ...`
- `approval:...`

真实 provider tool-calling、不受限 tool planner、异步后台调度仍然延后。

## Still Deferred

- `TaskControl` RPC
- approval queue UI
- list/get/cancel task control-plane
- watch-task-events API
- background scheduler
- background job execution
- real provider tool-calling

## Acceptance Evidence

以下命令构成 `P3-M2` 当前验收证据：

```bash
cargo test -p zen-agent-domain tool_and_approval_lifecycle_contracts_hold -- --exact
cargo test -p zen-agent-adapters sqlite_store_persists_tool_calls_and_approval_requests_across_reopen -- --exact
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
cargo test -p zen-agent-app --test resume_interrupt_smoke
cargo test -p zen-agent-proto proto_exposes_phase3_tool_activity_and_approval_contract -- --exact
cargo test -p zen-agent-service grpc_respond_approval_completes_waiting_task -- --exact
cargo test -p zen-agent-service grpc_submit_prompt_streams_tool_activity_for_tool_prompt -- --exact
```
