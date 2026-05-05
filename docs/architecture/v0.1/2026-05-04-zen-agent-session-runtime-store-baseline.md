# Zen Agent Session Runtime Store Baseline

**Purpose:** 冻结 `P2-M1` 已建立的最小后端持久化 session/runtime state contract，使后续 `P2-M2+` 可以在稳定入口之上继续推进。

**Scope:** 本文档只覆盖单会话 `sessions` / `runtime_events` 持久化基线、`StartSession` / `GetSession` control-plane surface，以及对应的 app/adapter/gRPC 验收路径。

## What P2-M1 Establishes

- service-owned `sessions` table
- service-owned `runtime_events` table
- session 与 runtime event 通过 `session_id` 关联
- `StartSession` / `GetSession` 成为第一条持久化 session control-plane path
- `GetSessionShell` 真实报告 `session_store_ready = true`

## Domain Additions

`P2-M1` 新增了最小 session/runtime state 领域对象：

- `SessionId`
- `SessionLifecycleState::Idle`
- `SessionRecord`
- `RuntimeEventId`
- `RuntimeEventKind::SessionStarted`
- `RuntimeEventRecord`

这些对象对应的最小持久化 ports 为：

- `SessionStorePort`
- `RuntimeEventStorePort`

## SQLite Schema Baseline

当前 SQLite state store 由两张表组成：

### `sessions`

- `session_id TEXT PRIMARY KEY`
- `workspace_id TEXT NOT NULL`
- `lifecycle_state TEXT NOT NULL`
- `created_at TEXT NOT NULL`
- `updated_at TEXT NOT NULL`

### `runtime_events`

- `event_id TEXT PRIMARY KEY`
- `session_id TEXT NOT NULL`
- `sequence_no INTEGER NOT NULL`
- `event_kind TEXT NOT NULL`
- `payload_json TEXT NOT NULL`
- `recorded_at TEXT NOT NULL`
- `UNIQUE(session_id, sequence_no)`

并为 `(session_id, sequence_no)` 建立索引以支持按序查询。

## Control-Plane Surface

`zenagent.control.v1` 在 `P2-M1` 暴露以下 session 相关 RPC：

- `SessionControl.GetSessionShell`
- `SessionControl.StartSession`
- `SessionControl.GetSession`

其中：

- `StartSession` 负责创建 `IDLE` session，并写入第一条 `SessionStarted` runtime event
- `GetSession` 返回 service-owned persisted snapshot
- `GetSessionShell` 报告 `phase = p2-m1`、`session_store_ready = true`、`supported_rpcs = GetSessionShell,StartSession,GetSession`

## App and Service Wiring

- `SessionRuntimeAppService` 负责编排 session 创建与初始 event 写入
- `SqliteRuntimeStateStore` 同时实现 `SessionStorePort` 与 `RuntimeEventStorePort`
- `zen-agent-service` 通过 SQLite-backed app service 提供 gRPC handler
- 默认 database URL 为 `sqlite://./.zen-agent/state.sqlite3`

## Still Deferred

以下内容明确后置到 `P2-M2+`：

- `SubmitPrompt`
- provider adapter
- 最小 LLM turn loop
- transcript projection
- streaming subscription
- resume / interrupt
- task lifecycle / approval / background jobs

## Acceptance Evidence

`P2-M1` 基线至少由以下命令验证：

```bash
cargo test -p zen-agent-adapters --test sqlite_runtime_state_smoke
cargo test -p zen-agent-app --test session_runtime_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli status_command_reports_runtime_snapshot -- --exact
cargo test -p zen-agent-tui tui_dashboard_reports_runtime_snapshot -- --exact
```

## Related Docs

- 实施计划：`docs/plans/v0.1/2026-05-04-p2-m1-session-and-runtime-event-store-baseline-implementation-plan.md`
- Phase 2 里程碑：[2026-05-04-zen-agent-phase-2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md)
- 项目路线图：[2026-05-04-zen-agent-project-roadmap.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md)
