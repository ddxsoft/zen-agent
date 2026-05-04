# Zen Agent Phase 3 Closure

**Purpose:** 正式收口 `Phase 3` 已成立的任务、审批、后台 job、多任务观察与长期后台运行 contract，作为进入 `Phase 4` 的稳定运行时前提。

**Scope:** 本文档只总结 `P3-M1` 到 `P3-M5` 已经成立的事实、当前冻结的 runtime truth source，以及 `Phase 4` 不应再回退重开的边界；不实现 memory、compression、tool migration、policy/budget/sandbox hardening 或更高级 queueing contract。

## What Phase 3 Freezes

- task-centered runtime truth 已成立
- backend-owned long-running execution 已成立
- explicit waiting semantics 已成立
- task/session observation and recovery surfaces 已成立
- thin clients 继续只消费 control-plane，不持有本地运行时真相

## Frozen Runtime Truth Source

- `zen-agent-service` 继续是唯一运行时真相源
- `SessionControl` 负责单 session 视角
- `TaskControl` 负责跨 session 的任务视角
- `ApprovalControl` 负责审批响应
- `zen-agent-cli` 与 `zen-agent-tui` 继续只是 control-plane consumer
- 前端断开不影响 session、approval、background job 或 task state 在后端推进

## Frozen Task Lifecycle

`Phase 3` 已冻结以下 task lifecycle：

```text
QUEUED -> PLANNED -> EXECUTING -> WAITING_TOOL -> WAITING_APPROVAL -> COMPLETED
                                                      \-> FAILED
QUEUED / PLANNED / WAITING_APPROVAL -> CANCELED
```

当前重点不是复杂 queue policy，而是：

- task 是一等对象，不再只是 session 附属信息
- task transitions 会进入持久化 task event log
- task 可以被跨 session 列出、读取、观察增量事件
- 可取消 task 的 contract 已明确，但不承诺 running hard-kill

## Frozen Waiting Semantics

`Phase 3` 明确冻结以下等待态语义：

- `WAITING_TOOL`
  - 表示同步 inline tool execution 正在进行或等待完成
  - 当前不提供 running tool hard-kill
- `WAITING_APPROVAL`
  - 表示 task 已被显式审批 gate 阻塞
  - pending approval 会被持久化
  - `RespondApproval` 或 `CancelTask` 都会推进该等待态
- `PLANNED` with pending background job
  - 表示 task 已注册 deferred work，但尚未由 scheduler 推进
  - 后台 job 属于 service-owned runtime，不依赖 frontend connection
- interrupted session gate
  - `InterruptSession` 会阻止后续 `SubmitPrompt`
  - 但不会抹掉既有 pending approval、pending background job 或 task truth

## Frozen Observation Surfaces

`Phase 3` 已冻结两组观察面：

- session-centric surfaces
  - `GetSession`
  - `GetSessionTranscript`
  - `WatchSessionEvents(after_sequence_no)`
- task-centric surfaces
  - `ListTasks`
  - `GetTask`
  - `WatchTaskEvents(after_sequence_no)`

这些 surface 共同保证：

- reconnect 后 snapshot 来自后端持久化事实
- event delta 来自持久化 event log，而不是前端本地缓存
- 同一个 task 可以跨 session gate、approval waiting、background completion 被持续观察

## Frozen Control Surfaces

`Phase 3` 当前正式冻结的控制面包括：

- `SubmitPrompt`
- `InterruptSession`
- `ResumeSession`
- `RespondApproval`
- `CancelTask`

其中最重要的 `P3-M5` 结论是：

- `CancelTask` 只承诺最小可实现 contract
- pending background job 会随 task cancel 一并进入 `CANCELED`
- pending approval 会在 task cancel 时进入 `DENIED`
- running model/tool execution 仍不提供 hard-kill

## Disconnect And Reconnect Contract

`Phase 3` 把“前端断开后后端继续执行，重连后恢复观察”冻结为正式 contract：

- session/task/background execution 的推进不依赖活跃 gRPC stream
- frontend disconnect 不会停止 service scheduler
- reconnect 后可以通过 snapshot 恢复当前状态
- reconnect 后可以通过 `after_sequence_no` cursor 恢复 event delta
- thin-client recovery 建立在后端持久化事实之上，而不是本地 runtime state

## Unified Regression Evidence

`P3-M5` 收口时的统一回归入口为：

```bash
cargo fmt --check
cargo check --workspace
cargo test -p zen-agent-app --test task_runtime_smoke
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
cargo test -p zen-agent-app --test background_job_runtime_smoke
cargo test -p zen-agent-app --test resume_interrupt_smoke
cargo test -p zen-agent-app --test phase3_closure_runtime_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test --workspace
```

这些命令共同证明：

- task lifecycle、tool activity、approval、background job、task control 已形成统一回归资产
- disconnect / reconnect recovery 已成为正式 smoke evidence
- `service shell` 已进入 `p3-m5`

## Still Deferred To Phase 4

以下内容明确后移到 `Phase 4`，不应在 `Phase 3` 收口时混入实现：

- memory
- compression / context recovery hardening
- tool migration and compatibility hardening
- policy / sandbox / budget contract
- advanced queueing, retry, priority
- running model/tool hard-kill
- pagination / search / richer operator dashboard

## Phase 4 Entry Preconditions

- `Phase 4` 必须建立在既有 task/session runtime truth source 上
- `Phase 4` 不应重新把 runtime facts 塞回 frontend
- `Phase 4` 的 memory、compression、tool hardening 应视 `P3-M5` control-plane 为稳定输入
- 如果某项工作需要重新定义 task lifecycle、waiting semantics 或 reconnect truth，它就不属于 `Phase 4` 增量工作，而是回退重开 `Phase 3`
