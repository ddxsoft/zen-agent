# Zen Agent 后台 Job 与调度基线

**目的：** 冻结 `P3-M3` 的最小后台 job 与 service-owned scheduler contract，使任务可以脱离前端请求生命周期，在后端独立排队、启动、完成。

**范围：** 本文档只定义 `P3-M3` 已经建立的 one-shot deferred work baseline。它不是完整 task control-plane、cron 系统或后台 job 管理 API 设计。

## What P3-M3 Establishes

- persisted `background_jobs` records 已成为正式聚合，而不是隐藏在 runtime event payload 中
- `SubmitPrompt` 已支持 deterministic `background:echo ...` route
- `background:echo ...` 提交时只注册 pending background job，不在请求内同步完成
- `zen-agent-service` 已持有 scheduler tick，并周期性推进 due background jobs
- 已注册 background job 在前端断开后仍会继续推进
- background progress 已能通过 persisted records 与既有 `WatchSessionEvents` 观察

## Persisted Background Job Definition

`P3-M3` 将 background job 冻结为最小正式聚合：

- `background_job_id`
- `task_id`
- `session_id`
- `job_type`
- `payload_json`
- `due_at`
- `lifecycle_state`
- `output_json`
- `last_error`
- `created_at`
- `updated_at`
- `started_at`
- `finished_at`

当前生命周期：

- `PENDING`
- `RUNNING`
- `SUCCEEDED`
- `FAILED`
- `CANCELED`

当前只支持 one-shot deferred work，不包含 recurrence rule、lease token 或 distributed claim protocol。

## Scheduler Ownership

`P3-M3` 的关键语义是 scheduler 由 `zen-agent-service` 持有，而不是由 CLI/TUI 轮询驱动。

当前实现：

- service 启动后会创建后台 scheduler loop
- scheduler 每 `100ms` 调用一次 app service `run_due_background_jobs_once(now)`
- scheduler 在 server shutdown 时停止

这意味着：

- 前端连接不是任务推进前提
- thin client 只消费 control-plane，不负责驱动执行

## Background Prompt Scope

`P3-M3` 只引入一个 deterministic baseline route：

- `background:echo hello world`

其行为是：

1. 创建 task 并推进到 `PLANNED`
2. 创建 `PENDING` background job
3. 追加 `BackgroundJobScheduled` runtime event
4. 立即返回，不做 inline completion
5. 后续由 service-owned scheduler tick 推进到 `COMPLETED` 或 `FAILED`

成功时会写入：

- `BackgroundJobStarted`
- `AssistantTurnCompleted`
- `BackgroundJobCompleted`

## Observability

当前可观察面优先复用既有能力：

- SQLite `background_jobs` persisted records
- `GetSession` 的 latest background job snapshot
- `SubmitPromptReply` 的 background job snapshot
- `WatchSessionEvents` 中的：
  - `BackgroundJobScheduled`
  - `BackgroundJobStarted`
  - `BackgroundJobCompleted`

`P3-M3` 没有新增 `BackgroundJobControl` 或 `WatchBackgroundJobs`。

## Still Deferred

以下内容明确不属于 `P3-M3`：

- `TaskControl` RPC
- `ListTasks` / `GetTask` / `CancelTask`
- `WatchTaskEvents`
- recurring jobs
- cron expression parser
- background job dashboard
- approval queue UI
- distributed scheduler / lease / claim protocol

## Acceptance Evidence

本基线的主要验收命令：

```bash
cargo test -p zen-agent-app --test background_job_runtime_smoke
cargo test -p zen-agent-service grpc_background_prompt_completes_after_scheduler_tick_without_client_connection -- --exact
cargo test -p zen-agent-service grpc_watch_session_events_streams_background_job_progress -- --exact
```

最终回归命令：

```bash
cargo fmt --check
cargo check --workspace
cargo test --workspace
```
