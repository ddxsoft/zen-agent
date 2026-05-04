# Zen Agent Multi-Task Observability And Control Baseline

**Purpose:** 冻结 `P3-M4` 的 task-centric control-plane 基线，使 `zen-agent` 不再只能通过 session 间接观察任务，而是能够跨 session 列出任务、读取单任务详情、取消可取消任务，并按 task 维度观察增量事件。

**Scope:** 本文档只定义 `P3-M4` 已建立的最小多任务观察与控制 contract，不描述 `Phase 4+` 的 retry、priority、分页、复杂 dashboard 或 hard-kill 方案。

## What P3-M4 Establishes

- `TaskControl` 已成为正式 gRPC surface
- `ListTasks` 可以跨 session 统一列出任务
- `GetTask` 可以返回 task-centric snapshot，而不是只能依赖 `GetSession` 的 latest task 字段
- `WatchTaskEvents` 已基于 `task_events` 建立独立增量观察面
- `CancelTask` 已建立最小可实现 contract
- CLI / TUI 已具备最小多任务观察入口

## TaskControl RPC Surface

`P3-M4` 新增以下 task-centric RPC：

- `ListTasks`
- `GetTask`
- `CancelTask`
- `WatchTaskEvents`

它们与既有 `SessionControl` 的关系是：

- `SessionControl` 继续服务单 session 视角
- `TaskControl` 负责跨 session 的 task 视角
- 两者共享同一个 service-owned runtime truth source

## Task Snapshot Contract

`TaskSnapshot` 当前至少暴露：

- `task_id`
- `session_id`
- `lifecycle_state`
- `workspace_id`
- `input_text`
- `task_event_count`
- `last_event_type`
- `latest_approval_request_id`
- `latest_approval_request_state`
- `latest_background_job_id`
- `latest_background_job_state`

这使客户端可以区分：

- 普通已完成 task
- `WAITING_APPROVAL` 阻塞 task
- 带 pending / canceled / succeeded background job 的 task

## Minimal Cancel Contract

`P3-M4` 只冻结以下取消能力：

- `QUEUED -> CANCELED`
- `PLANNED -> CANCELED`
- `WAITING_APPROVAL -> CANCELED`

联动语义如下：

- 当 `PLANNED` task 挂着 `PENDING` background job 时，`CancelTask` 会把关联 job 一并改成 `CANCELED`
- 当 `WAITING_APPROVAL` task 挂着 `PENDING` approval request 时，`CancelTask` 会把该 approval 改成 `DENIED`
- 已经处于 `COMPLETED` / `FAILED` / `CANCELED` 的 task 不能重复取消
- 正在 `EXECUTING` 或 `WAITING_TOOL` 的 task 不承诺 hard-kill，只返回 failed-precondition

## Multi-Task Observability Baseline

`P3-M4` 的多任务可观察性由三部分组成：

- `ListTasks`：跨 session 全局任务列表
- `GetTask`：单任务当前快照
- `WatchTaskEvents`：单任务增量事件流

这意味着 task 已经不再是“隐藏在 session 里的内部细节”，而是正式运行时对象。

## Thin Client Baseline

CLI 当前最小 task surface：

- `tasks`
- `task <task_id>`
- `cancel-task <task_id>`
- `watch-task <task_id>`

TUI 当前最小 task surface：

- `--view tasks` 只读任务面板

`P3-M4` 不要求：

- 交互式 task cockpit
- timeline drill-down
- hotkey cancel
- 分页 / filter / sort policy UI

## Still Deferred

以下能力明确后移：

- task retry
- task priority / fairness policy
- filter / pagination / search
- interactive task dashboard
- approval inbox
- running model/tool hard-kill

## Acceptance Evidence

本基线对应的主要验收命令：

```bash
cargo test -p zen-agent-proto proto_exposes_phase3_task_control_contract -- --exact
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```
