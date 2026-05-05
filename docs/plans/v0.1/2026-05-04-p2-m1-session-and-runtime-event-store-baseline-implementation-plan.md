# P2-M1 Session 与 Runtime Event Store 基线 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在既有 `Phase 1` workspace、gRPC control-plane 和 thin client 边界上，建立 `zen-agent` 的第一套后端持久化 session/runtime state 基线，使 service 不再只是 shell，而是可以创建、持久化、查询单会话及其初始 runtime event。

**Architecture:** 本计划只服务于 `P2-M1`，因此只补齐单会话所需的最小持久化基础：`Session` 领域对象、`RuntimeEvent` 领域对象、SQLite state store、应用层 session runtime service，以及 `SessionControl.StartSession` / `GetSession` 的最小增量 surface。`SubmitPrompt`、LLM turn loop、transcript/streaming、resume/interrupt、投影重建、任务/审批/后台 job 语义全部保持后置。

**Tech Stack:** Rust workspace, tokio, tonic, prost, SQLite, sqlx, uuid, time, serde, serde_json, cargo test

**Phase 编号约束：** 本计划采用冻结后的 `Phase 1-5` 编号体系；`Phase 0` 仅表示已完成的架构冻结前置阶段，不再作为执行中阶段编号。

## 当前代码基线

截至当前仓库实现状态：

- `Phase 1` 文档收口已经完成，`zen-agent-service` 是唯一运行时真相源。
- `zenagent.control.v1` 当前只暴露 `HealthControl.Check`、`RuntimeControl.GetVersion`、`SessionControl.GetSessionShell`。
- `crates/zen-agent-domain` 仍只有 `WorkspaceId` 占位类型。
- `crates/zen-agent-ports` 仍只有 `WorkspacePort` 占位 trait。
- `crates/zen-agent-adapters` 仍只有 `InMemoryWorkspacePort` 占位实现。
- `crates/zen-agent-app` 仍只有 `ServiceShellAppService`，并且 `session_store_ready = false`。
- `cargo test --workspace` 当前已全部通过，说明 `P2-M1` 可以直接从稳定骨架增量推进。

因此，`P2-M1` 的真实缺口不是“重做 Phase 1”，而是把后端从 shell 推进到最小可持久化 session/runtime state。

## P2-M1 约束摘要

- 只证明 session store 与 runtime event store 成立，不证明聊天闭环。
- 必须继续复用 `zenagent.control.v1` package、`zen-agent-service` binary ownership、`zen-agent-cli` / `zen-agent-tui` thin client 假设。
- 至少要有一条“创建 session -> 写入初始 runtime event -> 重新查询”的可执行集成路径。
- `runtime_events` 只做 append/query 基线，不提前演化成 replay platform 或复杂投影体系。
- 不在本计划中实现 `SubmitPrompt`、LLM adapter、transcript read model、stream subscribe、resume、interrupt。

## 推荐切片

推荐把 `P2-M1` 落成 6 个窄任务：

1. 先用失败测试冻结 `P2-M1` contract，避免后续实现偏成纯内部重构。
2. 再补 `domain + ports`，把 session/runtime event 变成一等对象。
3. 再补 `SQLite adapters`，证明状态能跨调用和跨进程持久化。
4. 再补 `app service`，把“创建 session 并记录初始 event”编排到 service 侧。
5. 最后在 gRPC 上增量开放 `StartSession` / `GetSession`，并让 `GetSessionShell` 反映 store readiness。
6. 用文档和回归测试冻结 `P2-M1` 的收口产物，为 `P2-M2` 进入最小 turn loop 留出稳定入口。

### Task 1: 冻结 P2-M1 runtime state contract 的失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/session_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写 proto / gRPC / app 层的失败测试**

Representative tests:

```rust
// crates/zen-agent-app/tests/session_runtime_smoke.rs
#[tokio::test]
async fn start_session_creates_persisted_session_with_initial_event() {
    let service = build_sqlite_backed_app_service().await;

    let snapshot = service.start_session().await.expect("session starts");

    assert_eq!(snapshot.lifecycle_state, "IDLE");
    assert_eq!(snapshot.runtime_event_count, 1);
    assert_eq!(snapshot.last_event_type.as_deref(), Some("SessionStarted"));
}
```

```rust
// crates/zen-agent-app/tests/service_shell_smoke.rs
#[test]
fn service_shell_reports_phase2_runtime_state_baseline() {
    let service = ServiceShellAppService::for_phase2_ready();
    let shell = service.session_shell();

    assert_eq!(shell.phase, "p2-m1");
    assert!(shell.session_store_ready);
    assert_eq!(
        shell.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
        ]
    );
}
```

```rust
// bins/zen-agent-service/tests/grpc_smoke.rs
#[tokio::test]
async fn grpc_start_session_returns_backend_owned_session() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server_with_temp_db().await?;

    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = client.start_session(StartSessionRequest {}).await?.into_inner();
    let fetched = client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(fetched.session_id, started.session_id);
    assert_eq!(fetched.runtime_event_count, 1);
    assert_eq!(fetched.last_event_type, "SessionStarted");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_session_contract -- --exact`
Expected: FAIL with unresolved generated types such as `StartSessionRequest` / `GetSessionRequest`.

Run: `cargo test -p zen-agent-app start_session_creates_persisted_session_with_initial_event -- --exact`
Expected: FAIL because session runtime app service and SQLite-backed persistence do not exist yet.

Run: `cargo test -p zen-agent-service grpc_start_session_returns_backend_owned_session -- --exact`
Expected: FAIL because `SessionControl` still only exposes `GetSessionShell`.

**Step 3: 记录 `P2-M1` contract 的最小外显结果**

本任务结束前，测试中应当已经把下面这些结果固定下来：

- service 端可以创建 session
- 创建 session 会同时写入第一条 `SessionStarted` runtime event
- 同一个 session 可以被重新查询
- `GetSessionShell` 不再宣称 `session_store_ready = false`

**Step 4: Commit**

```bash
git add crates/zen-agent-app/tests/session_runtime_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p2 m1 runtime state contract"
```

### Task 2: 建立 session 与 runtime event 的领域模型和 ports contract

**Files:**
- Modify: `Cargo.toml`
- Modify: `crates/zen-agent-domain/Cargo.toml`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/src/session.rs`
- Create: `crates/zen-agent-domain/src/runtime_event.rs`
- Create: `crates/zen-agent-domain/tests/session_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/Cargo.toml`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/src/session_store.rs`
- Create: `crates/zen-agent-ports/src/runtime_event_store.rs`
- Create: `crates/zen-agent-ports/tests/runtime_state_ports_smoke.rs`

**Step 1: 增加 `P2-M1` 所需 workspace 依赖**

Add to `Cargo.toml`:

```toml
[workspace.dependencies]
async-trait = "0.1"
serde_json = "1"
sqlx = { version = "0.8", features = ["runtime-tokio", "sqlite"] }
time = { version = "0.3", features = ["formatting", "macros", "parsing", "serde"] }
uuid = { version = "1", features = ["serde", "v4"] }
```

**Step 2: 为 `zen-agent-domain` 写最小 session/runtime event 对象**

```rust
// crates/zen-agent-domain/src/session.rs
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLifecycleState {
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub session_id: SessionId,
    pub workspace_id: String,
    pub lifecycle_state: SessionLifecycleState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
```

```rust
// crates/zen-agent-domain/src/runtime_event.rs
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::session::SessionId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeEventKind {
    SessionStarted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeEventRecord {
    pub event_id: RuntimeEventId,
    pub session_id: SessionId,
    pub sequence_no: i64,
    pub event_kind: RuntimeEventKind,
    pub payload_json: String,
    pub recorded_at: OffsetDateTime,
}
```

**Step 3: 定义最小 persistence ports**

```rust
// crates/zen-agent-ports/src/session_store.rs
use async_trait::async_trait;
use zen_agent_domain::session::{SessionId, SessionRecord};

#[async_trait]
pub trait SessionStorePort: Send + Sync {
    async fn create_session(&self, session: SessionRecord) -> anyhow::Result<SessionRecord>;
    async fn get_session(&self, session_id: &SessionId) -> anyhow::Result<Option<SessionRecord>>;
}
```

```rust
// crates/zen-agent-ports/src/runtime_event_store.rs
use async_trait::async_trait;
use zen_agent_domain::runtime_event::RuntimeEventRecord;
use zen_agent_domain::session::SessionId;

#[async_trait]
pub trait RuntimeEventStorePort: Send + Sync {
    async fn append_event(&self, event: RuntimeEventRecord) -> anyhow::Result<RuntimeEventRecord>;
    async fn list_session_events(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Vec<RuntimeEventRecord>>;
}
```

**Step 4: 运行 domain / ports smoke**

Run: `cargo test -p zen-agent-domain session_domain_smoke -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-ports runtime_state_ports_smoke -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add Cargo.toml crates/zen-agent-domain crates/zen-agent-ports
git commit -m "feat: add p2 m1 session and runtime event contracts"
```

### Task 3: 实现 SQLite session store 与 runtime event store

**Files:**
- Modify: `crates/zen-agent-adapters/Cargo.toml`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/session_store.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_runtime_state_smoke.rs`

**Step 1: 先写失败的 SQLite 集成测试**

```rust
// crates/zen-agent-adapters/tests/sqlite_runtime_state_smoke.rs
#[tokio::test]
async fn sqlite_store_persists_session_and_initial_event_across_reopen() {
    let db_url = temp_sqlite_database_url("runtime_state");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    first.append_event(make_session_started_event(&session, 1)).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_session(&session.session_id).await?;
    let events = reopened.list_session_events(&session.session_id).await?;

    assert!(loaded.is_some());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, RuntimeEventKind::SessionStarted);
}
```

**Step 2: 建立最小 schema bootstrap**

```rust
// crates/zen-agent-adapters/src/sqlite/schema.rs
pub async fn apply_schema(pool: &sqlx::SqlitePool) -> anyhow::Result<()> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS sessions (
            session_id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            lifecycle_state TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS runtime_events (
            event_id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            sequence_no INTEGER NOT NULL,
            event_kind TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            recorded_at TEXT NOT NULL,
            FOREIGN KEY(session_id) REFERENCES sessions(session_id),
            UNIQUE(session_id, sequence_no)
        );
        "#,
    )
    .execute(pool)
    .await?;

    sqlx::query(
        r#"
        CREATE INDEX IF NOT EXISTS idx_runtime_events_session_sequence
        ON runtime_events(session_id, sequence_no);
        "#,
    )
    .execute(pool)
    .await?;

    Ok(())
}
```

**Step 3: 实现 `SqliteRuntimeStateStore`**

```rust
// crates/zen-agent-adapters/src/sqlite/mod.rs
#[derive(Debug, Clone)]
pub struct SqliteRuntimeStateStore {
    pool: sqlx::SqlitePool,
}

impl SqliteRuntimeStateStore {
    pub async fn connect(database_url: &str) -> anyhow::Result<Self> {
        let pool = sqlx::SqlitePool::connect(database_url).await?;
        schema::apply_schema(&pool).await?;
        Ok(Self { pool })
    }
}
```

实现要求：

- `SessionStorePort` 的 `create_session` / `get_session` 可用
- `RuntimeEventStorePort` 的 `append_event` / `list_session_events` 可用
- 时间统一写成 RFC3339 文本
- `sequence_no` 按 `(session_id, sequence_no)` 唯一约束

**Step 4: 运行 adapter 集成测试**

Run: `cargo test -p zen-agent-adapters sqlite_store_persists_session_and_initial_event_across_reopen -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_state_smoke`
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters
git commit -m "feat: add sqlite session and runtime event stores"
```

### Task 4: 组装 app 层 session runtime service，并让 service shell 反映真实 readiness

**Files:**
- Modify: `crates/zen-agent-app/Cargo.toml`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Create: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/tests/session_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: 先写失败的 app service 测试**

```rust
// crates/zen-agent-app/tests/session_runtime_smoke.rs
#[tokio::test]
async fn get_session_returns_same_backend_state_created_by_start_session() {
    let service = build_sqlite_backed_app_service().await;

    let started = service.start_session().await?;
    let fetched = service.get_session(started.session_id.clone()).await?;

    assert_eq!(Some(started.session_id), fetched.map(|item| item.session_id).flatten());
    Ok(())
}
```

**Step 2: 实现 `SessionRuntimeAppService`**

```rust
// crates/zen-agent-app/src/session_runtime.rs
pub struct SessionRuntimeSnapshot {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

pub struct SessionRuntimeAppService<S, E> {
    session_store: S,
    runtime_event_store: E,
}

impl<S, E> SessionRuntimeAppService<S, E>
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
{
    pub async fn start_session(&self) -> anyhow::Result<SessionRuntimeSnapshot> {
        // 1. build SessionRecord(IDLE)
        // 2. persist session
        // 3. append SessionStarted event with sequence 1
        // 4. return snapshot with event count = 1
    }

    pub async fn get_session(&self, session_id: SessionId) -> anyhow::Result<Option<SessionRuntimeSnapshot>> {
        // read session and its events, then build snapshot
    }
}
```

**Step 3: 让 `ServiceShellAppService` 报告真实的 `P2-M1` readiness**

目标更新：

- `version().phase` 从 `p1-m2` 更新到 `p2-m1`
- `session_shell().phase` 从 `p1-m2` 更新到 `p2-m1`
- `session_shell().session_store_ready` 改为 `true`
- `session_shell().supported_rpcs` 改为 `["GetSessionShell", "StartSession", "GetSession"]`

**Step 4: 为 service 提供最小 database URL wiring**

Suggested config surface:

```rust
// bins/zen-agent-service/src/config.rs
pub fn default_database_url() -> String {
    "sqlite://./.zen-agent/state.sqlite3".to_owned()
}
```

并让测试辅助入口支持显式覆盖：

```rust
pub async fn run_with_listener_shutdown_and_database_url<F>(
    listener: TcpListener,
    database_url: String,
    shutdown: F,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
```

**Step 5: 运行 app / service shell 测试**

Run: `cargo test -p zen-agent-app session_runtime_smoke -- --nocapture`
Expected: PASS

Run: `cargo test -p zen-agent-app service_shell_reports_phase2_runtime_state_baseline -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service service_config_smoke -- --nocapture`
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-app bins/zen-agent-service/src bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: wire sqlite-backed session runtime app service"
```

### Task 5: 在既有 `SessionControl` 上增量扩展 `StartSession` / `GetSession`

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先扩展 proto contract**

Add to `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`:

```proto
message StartSessionRequest {}

message StartSessionReply {
  string session_id = 1;
  string lifecycle_state = 2;
  string workspace_id = 3;
  uint64 runtime_event_count = 4;
  string last_event_type = 5;
}

message GetSessionRequest {
  string session_id = 1;
}

message GetSessionReply {
  string session_id = 1;
  string lifecycle_state = 2;
  string workspace_id = 3;
  uint64 runtime_event_count = 4;
  string last_event_type = 5;
}

service SessionControl {
  rpc GetSessionShell(GetSessionShellRequest) returns (GetSessionShellReply);
  rpc StartSession(StartSessionRequest) returns (StartSessionReply);
  rpc GetSession(GetSessionRequest) returns (GetSessionReply);
}
```

**Step 2: 更新 proto smoke**

```rust
#[test]
fn proto_exposes_phase2_session_contract() {
    let _ = std::any::type_name::<StartSessionRequest>();
    let _ = std::any::type_name::<GetSessionRequest>();
    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
}
```

**Step 3: 在 gRPC handler 中接入 app service**

Implementation requirements:

- `ControlPlaneGrpc` 不再只持有 `ServiceShellAppService`
- 增加 `session_runtime: SessionRuntimeAppService<SqliteRuntimeStateStore, SqliteRuntimeStateStore>`
- `start_session()` 调用 app service 创建 session 并返回 snapshot
- `get_session()` 调用 app service 查询 snapshot；不存在时返回 `tonic::Status::not_found`
- 现有 `check()` / `get_version()` / `get_session_shell()` 逻辑保持兼容

**Step 4: 让 CLI / TUI status smoke 反映新 runtime shell 状态**

`bins/zen-agent-cli` 与 `bins/zen-agent-tui` 暂时不必新增创建 session 的命令/UI，但现有状态输出应更新为：

- `phase: p2-m1`
- `session_store_ready: true`
- `supported_rpcs: GetSessionShell,StartSession,GetSession`

**Step 5: 运行 proto / grpc / thin-client smoke**

Run: `cargo test -p zen-agent-proto proto_exposes_phase2_session_contract -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_start_session_returns_backend_owned_session -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-cli cli_smoke -- --nocapture`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_smoke -- --nocapture`
Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-proto bins/zen-agent-service bins/zen-agent-cli bins/zen-agent-tui
git commit -m "feat: expose p2 m1 session runtime control-plane"
```

### Task 6: 冻结 P2-M1 基线文档并做最终回归

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-session-runtime-store-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`

**Step 1: 新建 P2-M1 基线文档**

文档至少包含：

- `Purpose` / `Scope`
- 当前新增的 session/runtime event 领域对象
- SQLite schema 概览
- `StartSession` / `GetSession` control-plane surface
- 明确后置到 `P2-M2+` 的内容
- 验收证据命令

Suggested sections:

```md
## What P2-M1 Establishes

- service-owned `sessions` table
- service-owned `runtime_events` table
- session/event association by `session_id`
- `StartSession` / `GetSession` as the first persisted session control-plane path
```

```md
## Still Deferred

- `SubmitPrompt`
- provider adapter
- transcript projection
- streaming subscription
- resume / interrupt
```

**Step 2: 回链里程碑与路线图**

在 `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md` 的 `P2-M1` 段落补齐：

- 实施计划：`docs/plans/v0.1/2026-05-04-p2-m1-session-and-runtime-event-store-baseline-implementation-plan.md`
- 基线文档：`docs/architecture/v0.1/2026-05-04-zen-agent-session-runtime-store-baseline.md`

并在 `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md` 的 `Phase 2` 条目下补一条 `P2-M1` 基线文档回链。

**Step 3: 运行最终验收命令**

Run: `cargo fmt --check`
Expected: PASS

Run: `cargo check --workspace`
Expected: PASS

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_state_smoke`
Expected: PASS

Run: `cargo test -p zen-agent-app --test session_runtime_smoke`
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`
Expected: PASS

Run: `cargo test --workspace`
Expected: PASS

Run: `rg -n "StartSession|GetSession|SessionStarted|session_store_ready" bins crates docs/architecture`
Expected: PASS with code and docs both discoverable.

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "SubmitPrompt|ResumeSession|InterruptSession|WatchSessionEvents|transcript|streaming" bins crates`
Expected: only proto/docs placeholders if any; no real `P2-M2+` runtime implementation yet.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-session-runtime-store-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md
git commit -m "docs: freeze p2 m1 session runtime state baseline"
```

## 交付定义

完成本计划后，`P2-M1` 应具备以下可验收结果：

- `zen-agent-service` 已从 phase1 shell 进入最小持久化 session/runtime state 阶段
- SQLite `sessions` 与 `runtime_events` 两张表已可端到端工作
- session 与 runtime event 可通过 `session_id` 关联并查询
- `StartSession` 与 `GetSession` 已成为第一条 service-owned persisted session surface
- `GetSessionShell` 已能够真实报告 `session_store_ready = true`
- app / adapter / grpc 三层都有可执行 smoke 或 integration tests 固定 contract

## 非目标

- 不在本计划中实现 `SubmitPrompt`
- 不在本计划中实现 provider adapter 或 LLM turn loop
- 不在本计划中实现 transcript read model 或 streaming subscribe
- 不在本计划中实现 resume / interrupt
- 不在本计划中引入任务状态机、审批队列、后台 job 或复杂 projection framework

## 执行方式建议

- 同会话逐任务执行：严格按 `superpowers:executing-plans` 一步一验收推进，每落一层就跑对应最小测试。
- 新会话批量执行：在独立执行会话中按本计划推进，并把 `Task 6` 的完整回归作为单独检查点。
