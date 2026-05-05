# P4-M2 Compression And Recovery Hardening Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经落地的 `P4-M1` persisted memory substrate 之上，为 `zen-agent` 建立最小可验证的 context compression 与 recovery hardening，使长会话不再每次全量重放 transcript，且 service reopen / resume 后可以从持久化 projection 稳定恢复模型上下文。

**Architecture:** `P4-M2` 只做“deterministic compression policy + persisted session context projection + projection-first recovery”这条最短闭环，不引入新的 gRPC surface、LLM-generated summarization、memory 自动提取回写、skills/context files 注入、tool compatibility adapter 或 policy/budget/sandbox contract。运行时真相仍然是 `runtime_events` + `memories`；compression 只是为 `SubmitPrompt -> prompt_assembly -> chat_model` 提供可持久化的 context projection，但 `SubmitPrompt` 在 reopen / resume 后必须先尝试读取 persisted projection，再只回放 `through_sequence_no` 之后的 tail events，缺失或过期时才允许退回 full rebuild。`GetSessionTranscript` / `WatchSessionEvents(after_sequence_no)` 继续暴露完整后端事实。

**Tech Stack:** Rust workspace, tokio, SQLite, sqlx, serde, serde_json, uuid, time, async-trait, tonic, cargo test

## 当前代码基线

截至 `P4-M1` 已落地状态：

- `crates/zen-agent-app/src/session_runtime.rs` 的 `submit_prompt()` 会读取 persisted memory，但仍会把全部 `runtime_events` 重建为完整消息历史后再送入模型
- `crates/zen-agent-app/src/prompt_assembly.rs` 当前只有：
  - 基础 system prompt
  - persisted memory block
  - 全量 transcript replay
  - 当前 user prompt
- `crates/zen-agent-app/src/transcript_projection.rs` 可以从 `runtime_events` 投影完整 transcript，但没有 compression policy
- `crates/zen-agent-adapters/src/sqlite/schema.rs` 已有 `memories` 表，但没有任何 session context projection / compression checkpoint 表
- `ResumeSession` / `InterruptSession` 已有稳定的 lifecycle gate，但恢复仍然依赖 reopen 后重新扫描完整 runtime event log，而不是复用持久化 projection
- `zen-agent-service`、CLI、TUI 继续只消费 control-plane；前端不拥有运行时事实

因此，`P4-M2` 的真实缺口不是做新 UI 或 memory authoring，而是：

1. 把 deterministic compression policy 作为一等纯函数能力引入 `core`
2. 把 persisted session context projection 引入 `domain / ports / adapters`
3. 让 `SubmitPrompt` 使用 projection + tail replay 代替全量 transcript replay
4. 让 reopen / resume 后的上下文恢复不再是“重新扫全量历史”的脆弱最佳努力行为
5. 在不新增 RPC 的前提下冻结 `p4-m2` phase 与 baseline 文档

## P4-M2 约束摘要

- 只服务于个人长期使用的长会话 / 长任务恢复，不扩展成企业级 projection 平台
- 不做 LLM-generated summarization；compression 必须 deterministic 且可测试
- 不做 memory 自动提取、memory flush 回写或 memory ranking；这些继续后移
- 不做新的 gRPC / CLI / TUI recovery surface；复用已有 `GetSession`、`GetSessionTranscript`、`WatchSessionEvents(after_sequence_no)` 与 `SubmitPrompt`
- 不改变 `runtime_events` 作为唯一会话事实源；projection 只是持久化读优化层
- 不重开 task lifecycle、approval、background job、scheduler 的 `Phase 3` 合同
- 不引入 model-specific token accounting；`P4-M2` 先用固定 transcript item / character budget 冻结最小 compression policy
- transcript / event stream 对外继续提供完整事实，不对 thin client 暴露压缩后的“伪 transcript”

## 推荐切片

推荐把 `P4-M2` 落成 6 个窄任务：

1. 先用失败测试冻结 compression policy、projection persistence 与 recovery contract
2. 再建立 `core/domain/ports` 中的 compression + projection 基础模型
3. 再让 SQLite adapter 支持 session context projection 持久化
4. 再把 app service 接入 projection refresh / prompt injection / tail replay
5. 最后冻结 `p4-m2` phase marker、baseline 文档和外层 smoke，不引入新 surface
6. 用统一回归证明 compression/recovery 已成为 `Phase 4` 的正式入口能力

### Task 1: 冻结 P4-M2 compression/recovery 的失败测试

**Files:**
- Create: `crates/zen-agent-core/tests/context_compression_smoke.rs`
- Create: `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`
- Create: `crates/zen-agent-ports/tests/context_projection_ports_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`
- Create: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs`

**Step 1: 先把 compression policy 和 recovery 语义写成失败测试**

Representative tests:

```rust
// crates/zen-agent-core/tests/context_compression_smoke.rs
use zen_agent_core::{compress_transcript_for_context, ContextCompressionPolicy};
use zen_agent_domain::{TranscriptItem, TranscriptItemRole};
use time::OffsetDateTime;

#[test]
fn deterministic_compressor_keeps_tail_items_and_emits_projection_text() {
    let items = vec![
        TranscriptItem {
            sequence_no: 1,
            role: TranscriptItemRole::User,
            text: "turn-1".to_owned(),
            source_event_type: "UserPromptSubmitted".to_owned(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        },
        // ... build enough items to exceed the budget
    ];

    let decision = compress_transcript_for_context(&items, &ContextCompressionPolicy::for_p4_m2());

    assert!(decision.compressed_block.is_some());
    assert_eq!(decision.tail_items.len(), 4);
    assert!(decision
        .compressed_block
        .as_deref()
        .unwrap()
        .contains("Earlier transcript context"));
}
```

```rust
// crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs
#[tokio::test]
async fn sqlite_projection_store_persists_latest_projection_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("context-projection");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();

    store.create_session(session.clone()).await?;
    store
        .upsert_latest_session_projection(make_projection(&session, 8, "Earlier transcript context"))
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection = reopened
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection should exist");

    assert_eq!(projection.through_sequence_no, 8);
    assert!(projection.compressed_transcript.contains("Earlier transcript context"));
    Ok(())
}
```

```rust
// crates/zen-agent-app/tests/compression_recovery_smoke.rs
#[tokio::test]
async fn reopened_submit_prefers_persisted_projection_and_fails_if_full_history_replay_is_attempted() -> Result<()> {
    let db_url = temp_sqlite_database_url("compression-recovery");
    let service = build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let reopened = build_projection_read_test_service_with_database_url(&db_url).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(!captured.iter().any(|item| item.content == "turn-0"));
    assert!(captured.iter().any(|item| item.content == "turn-5"));
    assert!(reopened.full_history_replay_was_blocked());
    Ok(())
}
```

这里的 `build_projection_read_test_service_with_database_url()` 不是假定现成 helper；它是这个 smoke test 自己要提供的测试夹具，要求：

- reopen 后内部使用一个 spy runtime event store
- 如果代码走 `list_session_events()` 全量重放历史，则直接返回错误或 panic
- 如果代码走 `get_latest_session_projection()` + `list_session_events_after(through_sequence_no)`，则允许通过
- 只有这样，测试才能证明“真的读了 persisted projection”，而不是“重新扫完整历史后再压缩也碰巧通过”

**Step 2: 运行测试确认当前 contract 还不存在**

Run: `cargo test -p zen-agent-core deterministic_compressor_keeps_tail_items_and_emits_projection_text -- --exact`  
Expected: FAIL because `compress_transcript_for_context()` and `ContextCompressionPolicy` do not yet exist.

Run: `cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke`  
Expected: FAIL because `SqliteRuntimeStateStore` does not yet implement any projection store contract.

Run: `cargo test -p zen-agent-app --test compression_recovery_smoke`  
Expected: FAIL because app service cannot persist or consume any compressed projection.

**Step 3: 固定本里程碑必须成立的外显结果**

测试里应明确以下结果：

- compression policy 是 deterministic 的，不依赖 provider 或 LLM
- projection 至少绑定 `session_id`、`workspace_id` 和 `through_sequence_no`
- `SubmitPrompt` 的上下文注入顺序固定为：
  `memory -> optional compressed context -> transcript tail -> new prompt`
- 当 projection 已存在时，reopen / resume 后的 `SubmitPrompt` 必须优先走
  `get_latest_session_projection() -> list_session_events_after(through_sequence_no)`
  的恢复链路，而不是先重扫全量 turn 历史再压缩
- transcript / event delta surface 继续暴露完整事实，而不是被压缩 projection 替代

**Step 4: Commit**

```bash
git add crates/zen-agent-core/tests/context_compression_smoke.rs crates/zen-agent-domain/tests/context_projection_domain_smoke.rs crates/zen-agent-ports/tests/context_projection_ports_smoke.rs crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs crates/zen-agent-app/tests/resume_interrupt_smoke.rs crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs
git commit -m "test: freeze p4 m2 compression and recovery contract"
```

### Task 2: 建立 compression policy 与 session context projection 的 core/domain/ports 合同

**Files:**
- Create: `crates/zen-agent-core/src/compression.rs`
- Modify: `crates/zen-agent-core/src/lib.rs`
- Create: `crates/zen-agent-core/tests/context_compression_smoke.rs`
- Create: `crates/zen-agent-domain/src/context_projection.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`
- Create: `crates/zen-agent-ports/src/context_projection_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/context_projection_ports_smoke.rs`

**Step 1: 在 `core` 定义最小 deterministic compression policy**

Recommended shape:

```rust
// crates/zen-agent-core/src/compression.rs
use zen_agent_domain::TranscriptItem;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCompressionPolicy {
    pub max_inline_transcript_items: usize,
    pub tail_items: usize,
    pub max_chars_per_item: usize,
}

impl ContextCompressionPolicy {
    pub fn for_p4_m2() -> Self {
        Self {
            max_inline_transcript_items: 6,
            tail_items: 4,
            max_chars_per_item: 160,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCompressionDecision {
    pub compressed_block: Option<String>,
    pub through_sequence_no: Option<i64>,
    pub tail_items: Vec<TranscriptItem>,
}

pub fn compress_transcript_for_context(
    items: &[TranscriptItem],
    policy: &ContextCompressionPolicy,
) -> ContextCompressionDecision {
    if items.len() <= policy.max_inline_transcript_items {
        return ContextCompressionDecision {
            compressed_block: None,
            through_sequence_no: None,
            tail_items: items.to_vec(),
        };
    }

    let split_at = items.len() - policy.tail_items;
    let head = &items[..split_at];
    let tail = items[split_at..].to_vec();

    let mut block = String::from("COMPRESSED CONTEXT\\n");
    for item in head {
        let text = if item.text.chars().count() > policy.max_chars_per_item {
            let truncated = item
                .text
                .chars()
                .take(policy.max_chars_per_item)
                .collect::<String>();
            format!("{truncated}...")
        } else {
            item.text.clone()
        };
        block.push_str(&format!("- {}: {}\\n", item.role.as_str(), text));
    }

    ContextCompressionDecision {
        compressed_block: Some(block),
        through_sequence_no: head.last().map(|item| item.sequence_no),
        tail_items: tail,
    }
}
```

这里故意先用 transcript item 数量 + 字符数预算，而不是 token 预算；当前代码基线还没有稳定的 provider/model metadata，不要在 `P4-M2` 提前引入 token accounting 子系统。

**Step 2: 在 `domain` 定义 persisted projection object**

Recommended shape:

```rust
// crates/zen-agent-domain/src/context_projection.rs
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::SessionId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionContextProjectionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionContextProjectionRecord {
    pub projection_id: SessionContextProjectionId,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub through_sequence_no: i64,
    pub compressed_transcript: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
```

Domain test 至少冻结：

- projection 必须绑定 `session_id`
- `through_sequence_no` 必须大于等于 1
- projection 不替代 `runtime_events`，只表示“此 sequence 之前已被压缩进 block”

**Step 3: 定义最小 projection store port**

Recommended port:

```rust
// crates/zen-agent-ports/src/context_projection_store.rs
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SessionContextProjectionRecord, SessionId};

#[async_trait]
pub trait ContextProjectionStorePort: Send + Sync {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord>;

    async fn get_latest_session_projection(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>>;
}
```

**Step 4: 跑 core/domain/ports 测试让合同先成立**

Run: `cargo test -p zen-agent-core --test context_compression_smoke`  
Expected: PASS with deterministic compression behavior covered.

Run: `cargo test -p zen-agent-domain --test context_projection_domain_smoke`  
Expected: PASS with projection binding and sequence contract covered.

Run: `cargo test -p zen-agent-ports --test context_projection_ports_smoke`  
Expected: PASS with a fake store implementing `ContextProjectionStorePort`.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/compression.rs crates/zen-agent-core/src/lib.rs crates/zen-agent-core/tests/context_compression_smoke.rs crates/zen-agent-domain/src/context_projection.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/context_projection_domain_smoke.rs crates/zen-agent-ports/src/context_projection_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/context_projection_ports_smoke.rs
git commit -m "feat: add p4 m2 compression and projection contracts"
```

### Task 3: 让 SQLite adapter 持久化 session context projection

**Files:**
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`

**Step 1: 给 SQLite schema 增加 `session_context_projections` 表**

Recommended schema:

```sql
CREATE TABLE IF NOT EXISTS session_context_projections (
    projection_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL UNIQUE,
    workspace_id TEXT NOT NULL,
    through_sequence_no INTEGER NOT NULL,
    compressed_transcript TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(session_id) REFERENCES sessions(session_id),
    CHECK (through_sequence_no >= 1)
);

CREATE INDEX IF NOT EXISTS idx_session_context_projections_session_updated
ON session_context_projections(session_id, updated_at DESC, projection_id DESC);
```

这里故意不建通用 `projections` 大表；`P4-M2` 先只服务 session context compression，避免提前抽象成未来所有读模型的统一 substrate。

**Step 2: 实现 `ContextProjectionStorePort for SqliteRuntimeStateStore`**

Recommended query shape:

```rust
async fn upsert_latest_session_projection(
    &self,
    projection: SessionContextProjectionRecord,
) -> Result<SessionContextProjectionRecord> {
    sqlx::query(
        r#"
        INSERT INTO session_context_projections (
            projection_id, session_id, workspace_id, through_sequence_no,
            compressed_transcript, created_at, updated_at
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
        ON CONFLICT(session_id) DO UPDATE SET
            projection_id = excluded.projection_id,
            workspace_id = excluded.workspace_id,
            through_sequence_no = excluded.through_sequence_no,
            compressed_transcript = excluded.compressed_transcript,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(projection.projection_id.0.to_string())
    .bind(projection.session_id.0.to_string())
    .bind(projection.workspace_id.clone())
    .bind(projection.through_sequence_no)
    .bind(projection.compressed_transcript.clone())
    .bind(format_timestamp(projection.created_at)?)
    .bind(format_timestamp(projection.updated_at)?)
    .execute(&self.pool)
    .await?;

    Ok(projection)
}
```

**Step 3: 验证 projection persistence 与 overwrite 语义**

至少覆盖：

- projection 跨 reopen 仍可读取
- 同一 `session_id` 的新 projection 会覆盖旧 projection
- 不同 session 的 projection 不会串线

Run: `cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke`  
Expected: PASS with reopen + overwrite evidence.

**Step 4: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/context_projection_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs
git commit -m "feat: persist session context projections in sqlite"
```

### Task 4: 把 projection-first recovery 接入 app service 与 prompt assembly

**Files:**
- Create: `crates/zen-agent-app/src/context_recovery.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Modify: `crates/zen-agent-app/tests/transcript_smoke.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`

**Step 1: 把 projection read-through / lazy rebuild 逻辑抽到 app helper**

Recommended shape:

```rust
// crates/zen-agent-app/src/context_recovery.rs
use zen_agent_core::{compress_transcript_for_context, ContextCompressionPolicy};
use zen_agent_domain::{
    RuntimeEventRecord, SessionContextProjectionId, SessionContextProjectionRecord, SessionId,
};
use zen_agent_ports::{ContextProjectionStorePort, RuntimeEventStorePort};

pub struct SessionPromptContext {
    pub compressed_block: Option<String>,
    pub replay_events: Vec<RuntimeEventRecord>,
    pub through_sequence_no: Option<i64>,
    pub latest_sequence_no: i64,
    pub used_persisted_projection: bool,
}

pub async fn load_or_rebuild_session_prompt_context<E, P>(
    session_id: &SessionId,
    workspace_id: &str,
    event_store: &E,
    projection_store: &P,
    policy: &ContextCompressionPolicy,
) -> Result<SessionPromptContext>
where
    E: RuntimeEventStorePort,
    P: ContextProjectionStorePort,
{
    if let Some(projection) = projection_store
        .get_latest_session_projection(session_id)
        .await?
    {
        let replay_events = event_store
            .list_session_events_after(session_id, projection.through_sequence_no)
            .await?;
        let latest_sequence_no = replay_events
            .last()
            .map(|event| event.sequence_no)
            .unwrap_or(projection.through_sequence_no);

        return Ok(SessionPromptContext {
            compressed_block: Some(projection.compressed_transcript),
            replay_events,
            through_sequence_no: Some(projection.through_sequence_no),
            latest_sequence_no,
            used_persisted_projection: true,
        });
    }

    let prior_events = event_store.list_session_events(session_id).await?;
    let transcript_items = project_transcript(&prior_events)?;
    let decision = compress_transcript_for_context(&transcript_items, policy);
    let through_sequence_no = decision.through_sequence_no;
    let latest_sequence_no = prior_events.last().map(|event| event.sequence_no).unwrap_or(0);

    if let (Some(through_sequence_no), Some(compressed_transcript)) =
        (through_sequence_no, decision.compressed_block.clone())
    {
        let now = OffsetDateTime::now_utc();
        projection_store
            .upsert_latest_session_projection(SessionContextProjectionRecord {
                projection_id: SessionContextProjectionId(Uuid::new_v4()),
                session_id: session_id.clone(),
                workspace_id: workspace_id.to_owned(),
                through_sequence_no,
                compressed_transcript,
                created_at: now,
                updated_at: now,
            })
            .await?;
    }

    Ok(SessionPromptContext {
        compressed_block: decision.compressed_block,
        replay_events: decision
            .tail_items
            .into_iter()
            .filter_map(|item| prior_events.iter().find(|event| event.sequence_no == item.sequence_no))
            .cloned()
            .collect(),
        through_sequence_no,
        latest_sequence_no,
        used_persisted_projection: false,
    })
}
```

这里要故意把“读 projection”和“扫全量历史”放成两条不同路径：projection 存在时先走读优化；projection 缺失时才允许 full rebuild 并回写最新 projection。不要写成“每次都先扫全量历史，再顺手 upsert projection”的伪 recovery。

**Step 2: 在 `SessionRuntimeAppService` 中显式注入 projection store**

当前 `SessionRuntimeAppService` 还没有 `context_projection_store` 字段；本任务必须同时把它补进 struct、constructor、type alias 和 test builders，而不是在 `submit_prompt()` 里直接假定 `self.context_projection_store` 已经存在。

至少要同步更新：

- `crates/zen-agent-app/src/session_runtime.rs`
- `crates/zen-agent-app/src/lib.rs`
- `SqliteSessionRuntimeAppService` / `MemoryAwareTestAppService` type alias
- `build_sqlite_backed_app_service_with_database_url()`
- 新增 `build_memory_aware_test_service_with_database_url()`

**Step 3: 在 `submit_prompt()` 中优先消费 persisted projection，而不是先扫全量 events**

关键改动应落在 `SessionRuntimeAppService::submit_prompt()`：

```rust
let prompt_context = load_or_rebuild_session_prompt_context(
    &session.session_id,
    &session.workspace_id,
    &self.runtime_event_store,
    &self.context_projection_store,
    &ContextCompressionPolicy::for_p4_m2(),
)
.await?;

let next_sequence_no = prompt_context.latest_sequence_no + 1;
let prior_runtime_event_count = prompt_context.latest_sequence_no as usize;
```

这里的目标是：

- `SubmitPrompt` 不再默认 `list_session_events()` 后全量回放 transcript
- projection 可以在 reopen 后先从 store 读到，再只取 tail events
- 如果 projection 缺失或过时，service 可以从 `runtime_events` 懒重建并刷新 projection
- sequence number 和 `runtime_event_count` 的计算不能再依赖 `prior_events.len()`；要改成基于 `latest_sequence_no`

同时要把 `execute_tool_prompt()`、`execute_approval_prompt()`、`register_background_prompt()` 等分支从“接收 `prior_events: Vec<RuntimeEventRecord>`”改成“接收 `latest_sequence_no` / `prior_runtime_event_count`”，否则这些路径仍会把 full replay 绑死在实现里。

**Step 4: 让 `prompt_assembly` 接受 optional compressed block**

Recommended shape:

```rust
pub fn assemble_turn_messages(
    workspace_id: &str,
    memories: &[MemoryRecord],
    compressed_context: Option<&str>,
    replay_events: &[RuntimeEventRecord],
    new_prompt: &str,
) -> Result<Vec<ModelMessage>> {
    let mut system = format!("You are zen-agent operating in workspace `{workspace_id}`.");
    system.push_str(&render_memory_context(memories));

    if let Some(block) = compressed_context {
        system.push_str("\n\n");
        system.push_str(block);
    }

    // only replay tail events after projection coverage
}
```

注意这里要保持：

- memory block 仍在 compressed context 之前
- compressed block 只进入模型上下文，不改写 transcript surface
- tail replay 来自 persisted event log，而不是前端本地状态

**Step 5: 补测试 builder 和 spy harness，证明 reopen 后真的使用了 projection**

`compression_recovery_smoke.rs` 至少断言：

- system message 包含 `COMPRESSED CONTEXT`
- 最老的 turns 不再以独立 user/assistant message 形式出现
- 最新 tail turns 仍保留为独立消息
- reopen 后继续 submit 时，如果代码调用 full-history `list_session_events()`，测试会显式失败
- 只有走 `get_latest_session_projection()` + `list_session_events_after()` 的路径时测试才通过

`crates/zen-agent-app/src/lib.rs` 在本任务中必须补一个真实存在的 test helper：

```rust
pub async fn build_memory_aware_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<MemoryAwareTestAppService>
```

这样 `compression_recovery_smoke.rs` 和 `resume_interrupt_smoke.rs` 才能在 reopen 场景下复用同一 SQLite 文件，而不是引用当前不存在的 helper。

**Step 6: 跑 app 回归**

Run: `cargo test -p zen-agent-app --test compression_recovery_smoke`  
Expected: PASS with persisted projection read-path evidence, not just compressed output evidence.

Run: `cargo test -p zen-agent-app --test transcript_smoke`  
Expected: PASS with transcript surface still exposing full event-derived history.

Run: `cargo test -p zen-agent-app --test resume_interrupt_smoke`  
Expected: PASS with reopen + resume path still consuming persisted projection correctly.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/context_recovery.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs crates/zen-agent-app/tests/transcript_smoke.rs
git commit -m "feat: use persisted context projections during submit prompt"
```

### Task 5: 硬化 reopen / resume recovery 链路并冻结 P4-M2 baseline

**Files:**
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Modify: `crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-compression-and-recovery-hardening-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md`

**Step 1: 用 reopen / resume smoke 证明 recovery 不再脆弱**

至少新增两类断言：

- interrupted session 在存在 persisted projection 时仍然阻止新 `SubmitPrompt`，但 `ResumeSession` 后可以继续提交 follow-up prompt
- service reopen 后，新的 `SubmitPrompt` 会复用 projection，而不是退回“全量 replay 历史”的旧行为

Representative test:

```rust
#[tokio::test]
async fn resumed_session_can_continue_after_reopen_with_persisted_projection() -> Result<()> {
    let db_url = temp_sqlite_database_url("p4-m2-resume");
    let service = build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    service.interrupt_session(started.session_id.clone()).await?;
    drop(service);

    let reopened = build_memory_aware_test_service_with_database_url(&db_url).await?;
    reopened.resume_session(started.session_id.clone()).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(!captured.iter().any(|item| item.content == "turn-0"));
    Ok(())
}
```

这里的 reopen / resume smoke 要复用 Task 4 里已经建立的 projection-read test harness 或同等级别 spy store，确保它验证的是“resume 后仍然使用 persisted projection”，而不是“resume 后重新扫完整历史也能工作”。

**Step 2: 把 service phase marker 升到 `p4-m2`**

`supported_rpcs` 在本里程碑中不需要变化，但 phase 应从 `p4-m1` 升到 `p4-m2`，以便 status / health / dashboard 路径反映系统已进入 compression/recovery baseline。

**Step 3: 输出 compression/recovery baseline 文档**

该文档至少要冻结以下内容：

- deterministic compression policy 当前使用 transcript item / char budget
- persisted session context projection 的字段和恢复语义
- `SubmitPrompt` 是当前唯一正式 compression consumption path
- transcript / event surfaces 继续暴露完整后端事实
- 明确延后项：
  - LLM-generated summarization
  - memory 自动提取与 flush
  - prompt caching
  - skills/context files 注入
  - tool compatibility / policy / budget / sandbox

**Step 4: 让外层 smoke 只验证 phase 变化，不制造新 surface**

代表性断言：

- `grpc_version_reports_workspace_version` 断言 `phase == "p4-m2"`
- CLI/TUI status 输出包含 `p4-m2`
- `supported_rpcs` 保持不变，证明 `P4-M2` 没有重开 control-plane ownership

这些 phase/outer-surface 断言必须留在 Task 5，而不是提前混入 Task 1 的 red-phase 测试；否则失败原因会把“功能未实现”和“phase marker 尚未升级”混在一起，TDD 信号会变脏。

**Step 5: Commit**

```bash
git add crates/zen-agent-app/tests/resume_interrupt_smoke.rs crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-compression-and-recovery-hardening-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md
git commit -m "docs: freeze p4 m2 compression and recovery baseline"
```

### Task 6: 跑统一回归并确认未提前混入 P4-M3 / P4-M4

**Files:**
- Modify: `docs/plans/v0.1/2026-05-05-p4-m2-compression-and-recovery-hardening-implementation-plan.md`

**Step 1: 跑定向回归**

Run:

```bash
cargo fmt --check
cargo check --workspace
cargo test -p zen-agent-core --test context_compression_smoke
cargo test -p zen-agent-domain --test context_projection_domain_smoke
cargo test -p zen-agent-ports --test context_projection_ports_smoke
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke
cargo test -p zen-agent-app --test compression_recovery_smoke
cargo test -p zen-agent-app --test transcript_smoke
cargo test -p zen-agent-app --test resume_interrupt_smoke
cargo test -p zen-agent-app --test phase3_closure_runtime_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```

Expected: PASS with compression/recovery substrate covered and existing `Phase 3` runtime behavior preserved.

**Step 2: 跑全量回归**

Run: `cargo test --workspace`  
Expected: PASS.

**Step 3: 用 grep 自检没有提前混入后续阶段问题域**

Run: `rg -n "compatibility adapter|tool migration|memory rpc|skills/context|prompt caching|budget|policy|sandbox|embeddings|vector" crates bins docs/architecture docs/plans`  
Expected: 只在 roadmap / defer 文档语义中出现，不应出现在 `P4-M2` 实现代码依赖中。

**Step 4: 回写计划文档中的实际差异**

如果实现过程中发现需要新增/删减文件，必须在本计划中更新真实文件路径、测试命令和 defer 项，确保计划与落地代码一致。

**Step 5: Commit**

```bash
git add docs/plans/v0.1/2026-05-05-p4-m2-compression-and-recovery-hardening-implementation-plan.md
git commit -m "docs: finalize p4 m2 implementation plan"
```

## 完成定义

`P4-M2` 完成时，应同时满足：

- deterministic compression policy 已成立
- session context projection 已可持久化并被 reopen 后复用
- `SubmitPrompt` 可以消费 `memory + compressed context + transcript tail`
- transcript / runtime event surface 继续暴露完整后端事实
- reopen / resume recovery 不再依赖“每次全量 replay 历史”的脆弱最佳努力路径
- `p4-m2` phase marker、baseline 文档和回归证据齐备

## 明确不在本计划中实现

- LLM-generated summarization 或 semantic memory flush
- memory 自动提取、memory 回写、memory ranking
- file-based long memory docs
- prompt caching
- skills/context files 注入
- tool compatibility adapter / 高频工具迁移
- budget / policy / sandbox contract
- 新的 compression / recovery gRPC surface

Plan complete and saved to `docs/plans/v0.1/2026-05-05-p4-m2-compression-and-recovery-hardening-implementation-plan.md`. Two execution options:

**1. Subagent-Driven (this session)** - I dispatch fresh subagent per task, review between tasks, fast iteration

**2. Parallel Session (separate)** - Open new session with executing-plans, batch execution with checkpoints

**Which approach?**
