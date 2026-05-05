# Zen Agent Resume And Interrupt Baseline

**Purpose:** 冻结 `P2-M4` 的 `ResumeSession` / `InterruptSession` control-plane 基线，使 session lifecycle gate 与 reconnect recovery 成为后端持久化事实。

**Scope:** 本文档只描述单会话的 lifecycle gate、`InterruptSession`、`ResumeSession`、reconnect recovery 与 thin-client 消费方式，不覆盖真正的 mid-flight provider cancellation、approval queue、tool activity lane、task timeline、background job 或 scheduler。

## What P2-M4 Establishes

- service-owned `InterruptSession` / `ResumeSession` control-plane
- persisted session lifecycle gate with `IDLE` and `INTERRUPTED`
- interrupted session blocks new `SubmitPrompt`
- reconnect recovery from backend `GetSession` + `GetSessionTranscript` + `WatchSessionEvents(after_sequence_no)`
- thin clients read lifecycle state from backend snapshot instead of local gate memory

## Session Lifecycle Gate Semantics

`P2-M4` 只建立最小 lifecycle 子集：

- `IDLE`
- `INTERRUPTED`

语义如下：

- `IDLE` 表示 session 允许继续提交新 turn
- `INTERRUPTED` 表示 session 被后端 gate 住，不允许继续 `SubmitPrompt`
- `ResumeSession` 把 gate 从 `INTERRUPTED` 解除回 `IDLE`
- `InterruptSession` / `ResumeSession` 都必须由 service 持久化，而不是由前端本地记忆

本阶段的 interrupt 不表示“取消一个已经在执行中的 provider 调用”。它只表示“阻止后续新 turn 继续提交”。

## Runtime Event Facts

`P2-M4` 在 persisted `runtime_events` 上新增两个最小事实：

- `SessionInterrupted`
- `SessionResumed`

语义如下：

- `SessionInterrupted` 表示服务端成功把 session 切到 `INTERRUPTED`
- `SessionResumed` 表示服务端成功把 session 从 `INTERRUPTED` 切回 `IDLE`
- 两类事件都进入既有 event log，并继续复用 `sequence_no`

这些事件不投影为 transcript item，也不修改 `P2-M3` 已冻结的 transcript shape。

## InterruptSession Contract

`InterruptSession(session_id)` 返回：

- `session_id`
- `lifecycle_state`
- `workspace_id`
- `runtime_event_count`
- `last_event_type`

行为要求：

1. session 不存在时返回 not found。
2. session 当前为 `IDLE` 时，service 将其持久化更新为 `INTERRUPTED`，并追加一条 `SessionInterrupted` event。
3. session 已经是 `INTERRUPTED` 时保持幂等，不重复追加 event。

## ResumeSession Contract

`ResumeSession(session_id)` 返回：

- `session_id`
- `lifecycle_state`
- `workspace_id`
- `runtime_event_count`
- `last_event_type`

行为要求：

1. session 不存在时返回 not found。
2. session 当前为 `INTERRUPTED` 时，service 将其持久化更新为 `IDLE`，并追加一条 `SessionResumed` event。
3. session 已经是 `IDLE` 时保持幂等，不重复追加 event。

## SubmitPrompt Gating

`P2-M4` 之后：

- `SubmitPrompt` 在 `INTERRUPTED` session 上必须失败
- gRPC 层将该失败映射为 `FailedPrecondition`
- gate 只控制“是否允许提交后续 turn”，不控制已经完成的 transcript 和 event 查询

因此，前端不能绕过 service 本地继续推进 turn。

## Reconnect Recovery Semantics

`P2-M4` 明确 reconnect recovery 继续建立在既有 control-plane surfaces 上：

1. `GetSession(session_id)` 读取当前 lifecycle snapshot。
2. `GetSessionTranscript(session_id)` 读取当前 transcript snapshot。
3. `WatchSessionEvents(session_id, after_sequence_no)` 回补断线期间错过的 persisted events。

这意味着：

- reconnect 后的 session state 来自后端 snapshot
- reconnect 后的 event delta 来自 persisted event log
- 不引入第二套本地恢复事实源
- 不引入 durable cursor、resume token 或 ack 协议

## Thin Client Surface

`P2-M4` 之后：

- `zen-agent-cli` 新增 interrupt / resume 命令
- `zen-agent-tui` 可在 session panel 中同时渲染 backend lifecycle state 与 transcript
- `status` / dashboard 输出反映 `phase: p2-m4`
- `supported_rpcs` 包含 `InterruptSession` 与 `ResumeSession`

## Why Mid-Flight Cancellation Is Deferred

真正的 mid-flight model cancellation 需要额外 contract：

- provider call ownership
- cancellation token propagation
- in-flight turn state model
- partial output / cleanup semantics

这些能力超出 `P2-M4` 的“最小持久化 gate + reconnect baseline”范围，因此明确后置。

## Still Deferred

以下内容明确后置到 `P2-M5` / `Phase 3+`：

- mid-flight provider cancellation
- approval queue
- tool activity lane
- task lifecycle / task timeline
- background job runtime
- scheduler
- multi-task console
- durable stream cursor / ack protocol

## Acceptance Evidence

当前基线的主要验收命令：

```bash
cargo test -p zen-agent-app --test resume_interrupt_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test -p zen-agent-proto proto_exposes_phase2_resume_interrupt_contract -- --exact
```
