# Zen Agent Transcript And Streaming Baseline

**Purpose:** 冻结 `P2-M3` 的 transcript projection 与最小 persisted-event streaming 基线，使 thin clients 可以通过 control-plane 读取后端事实源。

**Scope:** 本文档只描述 `GetSessionTranscript`、`WatchSessionEvents`、service-owned transcript projection 和 polling-based streaming baseline，不覆盖 token streaming、resume/interrupt、reconnect recovery、tool activity lane 或审批/后台任务状态面。

## What P2-M3 Establishes

- service-owned transcript projection from persisted `runtime_events`
- `GetSessionTranscript` read-only control-plane surface
- `WatchSessionEvents` server-streaming subscription over persisted runtime events
- thin-client transcript consumption through control-plane instead of local fact assembly
- persisted event log as the only fact source for transcript and stream views

## Transcript Projection Semantics

`P2-M3` 不引入独立 transcript 持久化表。transcript 由 service 在读取 `runtime_events` 后即时投影：

- `SessionStarted` 不产生 transcript item
- `UserPromptSubmitted` 投影为 `role = "user"`
- `AssistantTurnCompleted` 投影为 `role = "assistant"`
- transcript item 保留 `sequence_no`、`source_event_type` 和 `recorded_at`

因此，前端不能自行拼接本地 turn 历史，也不能绕开 service 直接定义 transcript 事实。

## GetSessionTranscript Contract

`GetSessionTranscript(session_id)` 返回：

- `session_id`
- `items[]`
- `runtime_event_count`
- `last_event_type`

其中 `items[]` 的最小字段为：

- `sequence_no`
- `role`
- `text`
- `source_event_type`
- `recorded_at`

该接口只读，不改变 session lifecycle，也不承诺未来富文本或 markdown render 语义。

## WatchSessionEvents Contract

`WatchSessionEvents(session_id, after_sequence_no)` 建立最小 server stream：

1. 先校验 session 存在。
2. 先补发 `after_sequence_no` 之后已经持久化的事件。
3. 再继续轮询新的 persisted events。
4. 客户端断开后终止流。

当前 reply 只暴露：

- `session_id`
- `sequence_no`
- `event_type`
- `payload_json`
- `recorded_at`

`P2-M3` 不提供 durable cursor、ack、resume token 或 reconnect recovery。

## Polling Baseline Constraints

`WatchSessionEvents` 当前使用基于持久化 event log 的最小轮询流，不引入消息总线或复杂 fanout hub。

这条基线只证明：

- 后端事件事实可订阅
- thin clients 不必依赖本地状态重建事件视图
- 后续 `P2-M4+` 可以在既有 transcript / event-stream surfaces 之上扩展 resume/reconnect

## Thin Client Surface

`P2-M3` 之后：

- `zen-agent-cli` 可以打印 backend-owned transcript
- `zen-agent-cli` 可以打印最小 streamed runtime events
- `zen-agent-tui` 可以渲染 backend-owned transcript snapshot
- `status` / dashboard 输出反映 `phase: p2-m3` 与新增 RPC

## Still Deferred

以下能力明确后置到 `P2-M4+` 或 `Phase 3+`：

- token-level streaming
- partial assistant chunk
- resume / interrupt
- reconnect recovery / durable cursor
- tool activity lane
- approval queue
- task timeline
- scheduler / background job runtime

## Acceptance Evidence

当前基线的主要验收命令：

```bash
cargo test -p zen-agent-app --test transcript_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test -p zen-agent-proto proto_exposes_phase2_transcript_and_stream_contract -- --exact
```
