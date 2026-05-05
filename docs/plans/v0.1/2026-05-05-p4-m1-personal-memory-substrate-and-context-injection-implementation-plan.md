# P4-M1 Personal Memory Substrate And Context Injection Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经冻结的 `Phase 3` task/session runtime truth 之上，建立 `zen-agent` 的最小个人记忆基座，使 `USER`、`WORKSPACE`、`SESSION` 三层 memory 可以被后端持久化、按确定性顺序加载，并在 `SubmitPrompt -> prompt_assembly -> chat_model` 主路径中注入模型上下文。

**Architecture:** `P4-M1` 只做“memory object + backend-owned write/read path + SQLite storage + context injection”这条最短内部闭环，不引入 embeddings/vector search、自动记忆提取、compression/recovery、tool migration、policy/budget/sandbox 或新的 memory 管理 RPC / UI。`USER` memory 在本阶段明确建模为“单用户本地运行时的 workspace-agnostic personal memory”；`WORKSPACE`/`SESSION` memory 才与 workspace/session 绑定。task 与 memory 的关系通过 `source_task_id` 和 “task 读取 memory，但不拥有独立 task-memory scope” 来冻结，避免过早扩张成通用知识平台。

**Tech Stack:** Rust workspace, tokio, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, tonic, cargo test

## 当前代码基线

截至当前仓库 `P3-M5` 已落地状态：

- `crates/zen-agent-app/src/session_runtime.rs` 已拥有稳定的 session/task/approval/background-job runtime
- `crates/zen-agent-app/src/prompt_assembly.rs` 当前只会组装：
  - 基础 system prompt
  - runtime event 重建出的 transcript
  - 当前 user prompt
- `crates/zen-agent-domain` / `crates/zen-agent-ports` / `crates/zen-agent-adapters` 中还没有 memory object、memory store 或 memory query contract
- `crates/zen-agent-adapters/src/sqlite/schema.rs` 当前只有 `sessions`、`runtime_events`、`tasks`、`task_events`、`tool_calls`、`approval_requests`、`background_jobs`
- `zen-agent-service`、CLI、TUI 已经只消费 control-plane；前端并不持有运行时真相

因此，`P4-M1` 的真实缺口不是做 memory UI，也不是做恢复算法，而是：

1. 把 memory 作为一等对象引入 domain / ports / adapters
2. 把 user/workspace/session 三层 memory 以最小结构存入 SQLite，并显式冻结 scope 不变量
3. 让 `SubmitPrompt` 在现有主路径中加载并注入 memory block
4. 提供后端内部 memory 写入路径，避免 memory 只能由测试直接绕过 app 写 store
5. 明确 memory 与 session/task 的关系，但不新增 task-memory scope 或 memory RPC

## P4-M1 约束摘要

- 只实现个人场景 memory，不扩展成企业知识平台
- 只做结构化 memory block，不做 embedding、召回排序、向量数据库
- 不做自动记忆提取、总结回写、compression flush；这些留给 `P4-M2+`
- 不做新的 gRPC memory control surface；memory 先作为 service 内部 substrate 成立
- 不做 skills/context files 注入；`P4-M1` 只覆盖 persisted memory block 注入
- task 可以引用 memory 来源，但 memory 不拥有独立 `TASK` scope
- `service` 继续是唯一 runtime truth source；memory 也必须后端持久化
- `USER` memory 在 `P4-M1` 不按 workspace 过滤；当前范围默认单用户本地运行时，不提前引入 principal / tenant 模型
- `WORKSPACE` memory 必须绑定 `workspace_id`；`SESSION` memory 必须同时绑定 `workspace_id` 与 `session_id`
- `P4-M1` 只建立后端内部 memory 写入能力，不建立外部 memory authoring surface；这不是用户可操作的 memory 产品面

## 推荐切片

推荐把 `P4-M1` 落成 6 个窄任务：

1. 先用失败测试冻结 memory object、storage filter 与 context injection contract
2. 再建立 domain / ports 中的 memory 基础模型
3. 再让 SQLite adapter 支持 `memories` 表和 context query
4. 再把 app service 接入 memory 读写与 prompt injection
5. 最后冻结 phase marker、基线文档和外层 smoke，不引入新 RPC
6. 用统一回归证明 memory substrate 已成为 `Phase 4` 入口能力

### Task 1: 冻结 P4-M1 memory substrate 的失败测试

**Files:**
- Create: `crates/zen-agent-domain/tests/memory_domain_smoke.rs`
- Create: `crates/zen-agent-ports/tests/memory_ports_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_memory_runtime_smoke.rs`
- Create: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先把 memory object 和注入顺序写成失败测试**

Representative tests:

```rust
// crates/zen-agent-domain/tests/memory_domain_smoke.rs
use zen_agent_domain::MemoryScope;

#[test]
fn session_memory_requires_session_link_and_scope_order_is_stable() {
    assert_eq!(MemoryScope::User.as_str(), "USER");
    assert_eq!(MemoryScope::Workspace.as_str(), "WORKSPACE");
    assert_eq!(MemoryScope::Session.as_str(), "SESSION");
}
```

```rust
// crates/zen-agent-adapters/tests/sqlite_memory_runtime_smoke.rs
#[tokio::test]
async fn sqlite_store_persists_and_filters_memory_by_context() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session_id = SessionId(Uuid::new_v4());

    store.create_memory(make_user_memory("name", "ddxso")).await?;
    store
        .create_memory(make_workspace_memory("default", "repo", "zen-agent"))
        .await?;
    store
        .create_memory(make_session_memory("default", session_id.clone(), "focus", "p4-m1"))
        .await?;

    let records = store
        .list_memories_for_context("default", Some(&session_id))
        .await?;

    assert_eq!(
        records.iter().map(|item| item.scope.as_str()).collect::<Vec<_>>(),
        vec!["USER", "WORKSPACE", "SESSION"]
    );
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/memory_context_smoke.rs
#[tokio::test]
async fn submit_prompt_injects_user_workspace_and_session_memory_into_system_context() -> Result<()> {
    let service = build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .remember_user_memory("user-name".to_owned(), "The user is ddxso.".to_owned())
        .await?;
    service
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "workspace".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-focus".to_owned(),
            "Current milestone is p4-m1.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;

    assert!(captured[0].content.contains("USER MEMORY"));
    assert!(captured[0].content.contains("WORKSPACE MEMORY"));
    assert!(captured[0].content.contains("SESSION MEMORY"));
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/service_shell_smoke.rs
#[test]
fn service_shell_reports_phase4_memory_baseline() {
    let service = ServiceShellAppService::for_phase3_ready();
    let version = service.version();
    let shell = service.session_shell();

    assert_eq!(version.phase, "p4-m1");
    assert_eq!(shell.phase, "p4-m1");
}
```

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-domain session_memory_requires_session_link_and_scope_order_is_stable -- --exact`  
Expected: FAIL because `MemoryScope` does not yet exist.

Run: `cargo test -p zen-agent-adapters --test sqlite_memory_runtime_smoke`  
Expected: FAIL because `SqliteRuntimeStateStore` does not implement any memory store contract.

Run: `cargo test -p zen-agent-app --test memory_context_smoke`  
Expected: FAIL because app service cannot write or inject memory.

Run: `cargo test -p zen-agent-service grpc_version_reports_workspace_version -- --exact`  
Expected: FAIL after phase assertion is updated from `p3-m5` to `p4-m1`.

**Step 3: 固定本里程碑必须成立的外显结果**

测试里应明确以下结果：

- memory 至少有 `USER` / `WORKSPACE` / `SESSION` 三层 scope
- `USER` memory 不要求也不允许绑定 `workspace_id` / `session_id`
- `WORKSPACE` memory 必须绑定 `workspace_id` 但不得绑定 `session_id`
- session context query 不会泄漏其他 session 的 session memory
- `SESSION` memory 必须绑定 `session_id`，且非法 scope/link 组合不能落库
- prompt 注入顺序固定为 `USER -> WORKSPACE -> SESSION -> transcript -> new prompt`
- `Phase 4` 的进入并不要求新增 memory RPC，只要求现有 submit path 真正消费 memory

**Step 4: Commit**

```bash
git add crates/zen-agent-domain/tests/memory_domain_smoke.rs crates/zen-agent-ports/tests/memory_ports_smoke.rs crates/zen-agent-adapters/tests/sqlite_memory_runtime_smoke.rs crates/zen-agent-app/tests/memory_context_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p4 m1 memory substrate contract"
```

### Task 2: 建立 memory domain object 与 ports 合同

**Files:**
- Modify: `crates/zen-agent-domain/Cargo.toml`
- Create: `crates/zen-agent-domain/src/memory.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/memory_domain_smoke.rs`
- Create: `crates/zen-agent-ports/src/memory_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/memory_ports_smoke.rs`

**Step 1: 定义最小 memory object**

Recommended shape:

```rust
// crates/zen-agent-domain/src/memory.rs
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryScope {
    User,
    Workspace,
    Session,
}

impl MemoryScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "USER",
            Self::Workspace => "WORKSPACE",
            Self::Session => "SESSION",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryRecord {
    pub memory_id: MemoryId,
    pub workspace_id: Option<String>,
    pub scope: MemoryScope,
    pub session_id: Option<SessionId>,
    pub source_task_id: Option<TaskId>,
    pub title: String,
    pub content: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl MemoryRecord {
    pub fn new_user(title: String, content: String, now: OffsetDateTime) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: None,
            scope: MemoryScope::User,
            session_id: None,
            source_task_id: None,
            title,
            content,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn new_workspace(
        workspace_id: String,
        title: String,
        content: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: Some(workspace_id),
            scope: MemoryScope::Workspace,
            session_id: None,
            source_task_id: None,
            title,
            content,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn new_session(
        workspace_id: String,
        session_id: SessionId,
        source_task_id: Option<TaskId>,
        title: String,
        content: String,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            memory_id: MemoryId(Uuid::new_v4()),
            workspace_id: Some(workspace_id),
            scope: MemoryScope::Session,
            session_id: Some(session_id),
            source_task_id,
            title,
            content,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self.scope {
            MemoryScope::User => {
                if self.workspace_id.is_some() || self.session_id.is_some() {
                    return Err(anyhow!("USER memory must not carry workspace_id or session_id"));
                }
            }
            MemoryScope::Workspace => {
                if self.workspace_id.is_none() || self.session_id.is_some() {
                    return Err(anyhow!(
                        "WORKSPACE memory must carry workspace_id and must not carry session_id"
                    ));
                }
            }
            MemoryScope::Session => {
                if self.workspace_id.is_none() || self.session_id.is_none() {
                    return Err(anyhow!(
                        "SESSION memory must carry both workspace_id and session_id"
                    ));
                }
            }
        }

        Ok(())
    }
}
```

**Step 2: 在 domain 测试里冻结 task/session 关联边界**

至少固定两件事：

- `SESSION` memory 必须持有 `session_id`
- `USER` memory 不得因为图省事而绑定当前 workspace
- `source_task_id` 只是 provenance，不创造新的 scope
- 非法 scope/link 组合必须在 domain 层被拒绝，而不是依赖调用方自觉

Representative test:

```rust
#[test]
fn session_memory_can_reference_source_task_without_becoming_task_scope() {
    let record = make_session_memory_with_task();
    assert_eq!(record.scope.as_str(), "SESSION");
    assert!(record.session_id.is_some());
    assert!(record.source_task_id.is_some());
}

#[test]
fn user_memory_is_workspace_agnostic_in_p4_m1() {
    let record = make_user_memory();
    assert_eq!(record.scope.as_str(), "USER");
    assert!(record.workspace_id.is_none());
    assert!(record.session_id.is_none());
}
```

**Step 3: 定义最小 memory store port**

Recommended port:

```rust
// crates/zen-agent-ports/src/memory_store.rs
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{MemoryId, MemoryRecord, SessionId};

#[async_trait]
pub trait MemoryStorePort: Send + Sync {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord>;
    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord>;
    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>>;
    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>>;
}
```

`list_memories_for_context()` 的合同应明确为：返回当前本地单用户运行时的全部 `USER` memory，加上匹配 `workspace_id` 的 `WORKSPACE` memory，以及匹配 `workspace_id + session_id` 的 `SESSION` memory。

**Step 4: 跑 domain / ports 测试让合同先成立**

Run: `cargo test -p zen-agent-domain --test memory_domain_smoke`  
Expected: PASS with scope + provenance contract covered.

Run: `cargo test -p zen-agent-ports --test memory_ports_smoke`  
Expected: PASS with a fake store implementing `MemoryStorePort`.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/memory.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/memory_domain_smoke.rs crates/zen-agent-ports/src/memory_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/memory_ports_smoke.rs
git commit -m "feat: add memory domain and port contracts"
```

### Task 3: 让 SQLite adapter 持久化 memory 并支持 context query

**Files:**
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/memory_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_memory_runtime_smoke.rs`

**Step 1: 给 SQLite schema 增加 `memories` 表和索引**

Recommended schema:

```sql
CREATE TABLE IF NOT EXISTS memories (
    memory_id TEXT PRIMARY KEY,
    workspace_id TEXT,
    scope TEXT NOT NULL,
    session_id TEXT,
    source_task_id TEXT,
    title TEXT NOT NULL,
    content TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (scope IN ('USER', 'WORKSPACE', 'SESSION')),
    CHECK (
        (scope = 'USER' AND workspace_id IS NULL AND session_id IS NULL) OR
        (scope = 'WORKSPACE' AND workspace_id IS NOT NULL AND session_id IS NULL) OR
        (scope = 'SESSION' AND workspace_id IS NOT NULL AND session_id IS NOT NULL)
    ),
    FOREIGN KEY(session_id) REFERENCES sessions(session_id),
    FOREIGN KEY(source_task_id) REFERENCES tasks(task_id)
);

CREATE INDEX IF NOT EXISTS idx_memories_workspace_scope_updated
ON memories(workspace_id, scope, updated_at DESC, memory_id DESC);

CREATE INDEX IF NOT EXISTS idx_memories_session_updated
ON memories(session_id, updated_at DESC, memory_id DESC);

CREATE INDEX IF NOT EXISTS idx_memories_scope_updated
ON memories(scope, updated_at DESC, memory_id DESC);

CREATE INDEX IF NOT EXISTS idx_memories_source_task
ON memories(source_task_id);
```

**Step 2: 实现 `MemoryStorePort for SqliteRuntimeStateStore`**

Recommended query shape:

```rust
async fn list_memories_for_context(
    &self,
    workspace_id: &str,
    session_id: Option<&SessionId>,
) -> Result<Vec<MemoryRecord>> {
    let rows = sqlx::query(
        r#"
        SELECT memory_id, workspace_id, scope, session_id, source_task_id, title, content, created_at, updated_at
        FROM memories
        WHERE
            scope = 'USER'
            OR (scope = 'WORKSPACE' AND workspace_id = ?1)
            OR (scope = 'SESSION' AND workspace_id = ?1 AND session_id = ?2)
        ORDER BY
            CASE scope
                WHEN 'USER' THEN 0
                WHEN 'WORKSPACE' THEN 1
                WHEN 'SESSION' THEN 2
                ELSE 9
            END ASC,
            updated_at DESC,
            memory_id DESC
        "#,
    )
    .bind(workspace_id)
    .bind(session_id.map(|id| id.0.to_string()))
    .fetch_all(&self.pool)
    .await?;

    rows.into_iter().map(map_memory_row).collect()
}
```

**Step 3: 验证跨 reopen 持久化与 session 隔离**

至少覆盖：

- 关闭并重开后 memory 仍可读取
- 非法的 `scope/workspace_id/session_id` 组合会被 domain 或 SQLite check constraint 拒绝
- session A 的 session memory 不出现在 session B context 中
- user/workspace memory 会出现在所有同 workspace 的 session context 中
- `USER` memory 不依赖传入 workspace_id 才能被消费

Run: `cargo test -p zen-agent-adapters --test sqlite_memory_runtime_smoke`  
Expected: PASS with reopen + filtering evidence.

**Step 4: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/memory_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/sqlite_memory_runtime_smoke.rs
git commit -m "feat: persist memory records in sqlite runtime store"
```

### Task 4: 把 memory 读写接入 app service 与 prompt assembly

**Files:**
- Modify: `crates/zen-agent-app/Cargo.toml`
- Create: `crates/zen-agent-app/src/memory_context.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/tests/memory_context_smoke.rs`

**Step 1: 给 app service 增加最小 memory 写接口**

建议先提供 app-internal 写接口，供测试和后续 control-plane 接入复用：

```rust
pub async fn remember_user_memory(
    &self,
    title: String,
    content: String,
) -> Result<MemorySnapshot>;

pub async fn remember_workspace_memory(
    &self,
    workspace_id: String,
    title: String,
    content: String,
) -> Result<MemorySnapshot>;

pub async fn remember_session_memory(
    &self,
    session_id: String,
    source_task_id: Option<String>,
    title: String,
    content: String,
) -> Result<MemorySnapshot>;
```

这里的目标不是最终 API，而是先把 memory 写入路径变成正式应用能力，避免测试只能绕过 app 直接写 adapter。`P4-M1` 明确不暴露外部 memory RPC / UI，所以这个写路径的完成定义是“后端内部可用且被测试证明”，不是“终端用户已可手工管理 memory”。

**Step 2: 在 `submit_prompt()` 中加载 memory context**

关键改动应落在 `SessionRuntimeAppService::submit_prompt()`：

```rust
let memories = self
    .memory_store
    .list_memories_for_context(&session.workspace_id, Some(&session.session_id))
    .await?;

let messages = assemble_turn_messages(
    &session.workspace_id,
    &memories,
    &prior_events,
    &prompt_text,
)?;
```

**Step 3: 让 `prompt_assembly` 把 memory 渲染进 system context**

Recommended shape:

```rust
pub fn assemble_turn_messages(
    workspace_id: &str,
    memories: &[MemoryRecord],
    prior_events: &[RuntimeEventRecord],
    new_prompt: &str,
) -> Result<Vec<ModelMessage>> {
    let mut system = format!("You are zen-agent operating in workspace `{workspace_id}`.");

    if !memories.is_empty() {
        system.push_str("\n\nKnown memory blocks:\n");
        for memory in memories {
            system.push_str(&format!(
                "- [{}] {}: {}\n",
                memory.scope.as_str(),
                memory.title,
                memory.content
            ));
        }
    }

    // transcript + new prompt stay unchanged
}
```

注意这里要保持：

- memory 注入在 transcript 之前
- memory block 来自持久化 store，而不是从前端传入
- 不引入压缩/裁剪策略；先完整注入最小 block

**Step 4: 用自定义 test chat model 证明模型真的看到了 memory**

`memory_context_smoke.rs` 不要继续依赖 `StubChatModel`，而要用一个 test-only capturing model：

```rust
#[derive(Clone, Default)]
struct RecordingChatModel {
    last_messages: Arc<Mutex<Vec<ModelMessage>>>,
}

#[async_trait]
impl ChatModelPort for RecordingChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        *self.last_messages.lock().unwrap() = request.messages.clone();
        Ok(ChatCompletionResult {
            assistant_message: ModelMessage {
                role: ModelMessageRole::Assistant,
                content: "captured".to_owned(),
            },
        })
    }
}
```

这样测试可以直接断言 system message 内容，而不是间接猜测。

**Step 5: 跑 app 回归**

Run: `cargo test -p zen-agent-app --test memory_context_smoke`  
Expected: PASS with deterministic memory injection assertions.

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke`  
Expected: PASS with既有 transcript 行为不回退。

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/memory_context.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/memory_context_smoke.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs
git commit -m "feat: inject persisted memory into prompt assembly"
```

### Task 5: 冻结 Phase 4 入口面与 memory baseline 文档

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-personal-memory-substrate-and-context-injection-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md`

**Step 1: 把 service phase marker 升到 `p4-m1`**

`supported_rpcs` 在本里程碑中不需要变化，但 phase 应从 `p3-m5` 升到 `p4-m1`，以便 status / health / dashboard 路径反映系统已进入 memory baseline。

**Step 2: 输出 memory baseline 文档**

该文档至少要冻结以下内容：

- `USER` / `WORKSPACE` / `SESSION` 三层 memory scope
- task 与 memory 的关系：task 读取 memory，session memory 可记录 `source_task_id`，但不新增 task-memory scope
- `SubmitPrompt` 是当前唯一正式 memory consumption path
- `remember_*` 仅是后端内部能力，不构成新的外部 memory authoring surface
- 明确延后项：
  - 自动记忆提取
  - compression / recovery
  - file-based long memory docs
  - search / ranking / embeddings
  - principal / tenant aware identity model
  - memory RPC / UI

**Step 3: 让外层 smoke 只验证 phase 变化，不制造新 surface**

代表性断言：

- `grpc_version_reports_workspace_version` 断言 `phase == "p4-m1"`
- CLI/TUI status 输出包含 `p4-m1`
- `supported_rpcs` 保持不变，证明 `P4-M1` 没有重开 control-plane ownership

**Step 4: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-personal-memory-substrate-and-context-injection-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md
git commit -m "docs: freeze p4 m1 memory baseline"
```

### Task 6: 跑统一回归并确认未提前混入 P4-M2+

**Files:**
- Modify: `docs/plans/v0.1/2026-05-05-p4-m1-personal-memory-substrate-and-context-injection-implementation-plan.md`

**Step 1: 跑定向回归**

Run:

```bash
cargo fmt --check
cargo check --workspace
cargo test -p zen-agent-domain --test memory_domain_smoke
cargo test -p zen-agent-ports --test memory_ports_smoke
cargo test -p zen-agent-adapters --test sqlite_memory_runtime_smoke
cargo test -p zen-agent-app --test memory_context_smoke
cargo test -p zen-agent-app --test submit_prompt_smoke
cargo test -p zen-agent-app --test task_runtime_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```

Expected: PASS with memory substrate covered and existing Phase 3 runtime behavior preserved.

**Step 2: 跑全量回归**

Run: `cargo test --workspace`  
Expected: PASS.

**Step 3: 用 grep 自检没有提前混入后续阶段问题域**

Run: `rg -n "embedding|vector|compression|recovery|budget|sandbox|policy|memory rpc|search|ranking" crates bins docs/architecture docs/plans`  
Expected: 只在文档的 defer/roadmap 语义中出现，不应出现 `P4-M1` 实现代码依赖这些概念。

**Step 4: 回写计划文档中的实际差异**

如果实现过程中发现需要新增/删减文件，必须在本计划中更新真实文件路径、测试命令和 defer 项，确保计划与落地代码一致。

**Step 5: Commit**

```bash
git add docs/plans/v0.1/2026-05-05-p4-m1-personal-memory-substrate-and-context-injection-implementation-plan.md
git commit -m "docs: finalize p4 m1 implementation plan"
```

## 完成定义

`P4-M1` 完成时，应同时满足：

- memory object、port、SQLite storage 已成立
- `SubmitPrompt` 可以读取 `USER` / `WORKSPACE` / `SESSION` memory 并注入 prompt
- `USER` / `WORKSPACE` / `SESSION` 的 link invariants 在 domain 和 SQLite 层同时成立
- session memory 不会跨 session 泄漏
- 既有 task/approval/background-job/runtime control surface 不被重开
- `Phase 4` phase marker、baseline 文档和回归证据齐备

## 明确不在本计划中实现

- 自动 memory 提取或 summarization
- compression / recovery hardening
- embeddings / vector retrieval / search / ranking
- 高频工具迁移或 compatibility adapter
- budget / policy / sandbox contract
- 多用户 / 多租户 principal 身份模型
- 新的 memory gRPC / CLI / TUI 管理面

Plan complete and saved to `docs/plans/v0.1/2026-05-05-p4-m1-personal-memory-substrate-and-context-injection-implementation-plan.md`. Two execution options:

**1. Subagent-Driven (this session)** - I dispatch fresh subagent per task, review between tasks, fast iteration

**2. Parallel Session (separate)** - Open new session with executing-plans, batch execution with checkpoints

**Which approach?**
