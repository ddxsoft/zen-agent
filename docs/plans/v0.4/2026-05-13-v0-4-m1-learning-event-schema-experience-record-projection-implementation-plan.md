# V0.4-M1 Learning Event Schema Experience Record Projection Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build the first v0.4 learning loop layer by projecting terminal task runtime evidence into persisted, inspectable experience records without changing v0.3.3 runtime truth.

**Architecture:** Keep learning truth service-owned. Add a small domain vocabulary for experience records and learning signals, a port/store contract, a SQLite-backed store, and an app-layer projector that derives records from existing runtime events, tasks, tool calls, approvals, provider diagnostics, transcript projection, and diagnostics summaries. M1 must not introduce profile facts, skill candidates, skill lifecycle behavior, or client-owned inference; CLI/TUI/gRPC may only expose service-owned extraction status.

**Tech Stack:** Rust workspace, `serde`, `time`, `uuid`, `async-trait`, `sqlx` SQLite, existing `SessionRuntimeAppService`, existing runtime/task/tool/approval stores, existing diagnostics snapshots, `tonic` gRPC smoke tests.

## Source Documents

- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`
- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- `docs/architecture/v0.4/2026-05-07-zen-agent-gap-analysis-and-v0.4-v0.5-roadmap.md`
- `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m3-operator-diagnostics-explainability-implementation-plan.md`
- `docs/plans/v0.3/2026-05-08-v0-3-3-m4-task-tool-degradation-projection-store-resilience-implementation-plan.md`

## Current Code Baseline

- `crates/zen-agent-domain/src/runtime_event.rs` already defines runtime event kinds and payloads for user prompts, model calls, provider errors, approvals, tool calls, task state, context signals, session interrupt/resume, and recovery-adjacent signals.
- `crates/zen-agent-domain/src/task.rs` and `crates/zen-agent-domain/src/tool_call.rs` already expose task terminal states and tool outcome contract vocabulary.
- `crates/zen-agent-app/src/session_runtime.rs` already owns task execution, event writes, transcript projection, diagnostics, and task terminal transitions.
- `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`, `tool_turn_loop_smoke.rs`, `resume_interrupt_smoke.rs`, and `compression_recovery_smoke.rs` already create source evidence M1 can reuse.
- `crates/zen-agent-adapters/src/sqlite/schema.rs` centralizes SQLite schema application and additive migrations.
- `crates/zen-agent-adapters/src/sqlite/mod.rs` exposes `SqliteRuntimeStateStore`, which currently implements all SQLite runtime store ports.
- `bins/zen-agent-service/src/grpc.rs` already maps app diagnostics into gRPC replies and is the only service control-plane owner.

## M1 Scope

In scope:

- Define experience record domain vocabulary.
- Persist experience records in SQLite with source session/task/event range.
- Derive one experience record after each task terminal path.
- Capture learning signals for success, failure, blocked approval, denied approval, remembered approval, provider failure, tool failure, resume, and degraded recovery evidence.
- Expose latest experience extraction status through service-owned diagnostics.
- Make extraction degraded non-fatal for task/transcript/runtime truth.
- Keep all new behavior behind service/app/store boundaries.

Out of scope:

- No user profile facts, profile update rules, risk profile, or profile prompt injection.
- No skill candidate generation, review queue, skill registry, skill versioning, or skill activation.
- No multi-channel ingress, ACP, MCP, browser, voice, plugin runtime, persistent shell, or provider router expansion.
- No CLI/TUI direct SQLite reads.
- No mutation of existing runtime events, transcript projection, task lifecycle, approval lifecycle, or tool outcome contract.

## Contract Vocabulary

Use these values consistently:

- `ExperienceOutcome::Succeeded` renders as `SUCCEEDED`.
- `ExperienceOutcome::Failed` renders as `FAILED`.
- `ExperienceOutcome::Blocked` renders as `BLOCKED`.
- `ExperienceOutcome::Abandoned` renders as `ABANDONED`.
- `ExperienceExtractionStatus::Extracted` renders as `EXTRACTED`.
- `ExperienceExtractionStatus::Degraded` renders as `DEGRADED`.
- `ExperienceExtractionStatus::Skipped` renders as `SKIPPED`.
- Learning signal kinds render as snake_case strings, including `task_succeeded`, `task_failed`, `approval_pending`, `approval_denied`, `approval_remembered`, `tool_failed`, `provider_failed`, `session_resumed`, `recovery_degraded`, and `operator_correction`.
- `source_first_sequence_no` and `source_last_sequence_no` must be inclusive runtime event sequence bounds.
- `confidence` is an integer `0..=100`; deterministic M1 extraction should use `100` unless source evidence is partial or degraded.

## Task 1: Add Learning Domain Vocabulary

**Files:**

- Create: `crates/zen-agent-domain/src/learning.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/learning_domain_smoke.rs`

**Step 1: Write the failing domain tests**

Create `crates/zen-agent-domain/tests/learning_domain_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind, SessionId, TaskId,
};

#[test]
fn experience_contract_names_are_stable() {
    assert_eq!(ExperienceOutcome::Succeeded.as_str(), "SUCCEEDED");
    assert_eq!(ExperienceOutcome::Failed.as_str(), "FAILED");
    assert_eq!(ExperienceOutcome::Blocked.as_str(), "BLOCKED");
    assert_eq!(ExperienceOutcome::Abandoned.as_str(), "ABANDONED");

    assert_eq!(ExperienceExtractionStatus::Extracted.as_str(), "EXTRACTED");
    assert_eq!(ExperienceExtractionStatus::Degraded.as_str(), "DEGRADED");
    assert_eq!(ExperienceExtractionStatus::Skipped.as_str(), "SKIPPED");

    assert_eq!(LearningSignalKind::TaskSucceeded.as_str(), "task_succeeded");
    assert_eq!(LearningSignalKind::ToolFailed.as_str(), "tool_failed");
    assert_eq!(LearningSignalKind::ProviderFailed.as_str(), "provider_failed");
}

#[test]
fn experience_record_validates_source_range_and_confidence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        outcome: ExperienceOutcome::Succeeded,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no: 1,
        source_last_sequence_no: 4,
        summary: "Task succeeded after one model turn.".to_owned(),
        signals: vec![LearningSignal {
            kind: LearningSignalKind::TaskSucceeded,
            detail: "task_state=SUCCEEDED".to_owned(),
        }],
        confidence: 100,
        created_at: now,
        updated_at: now,
    };

    record.validate().expect("valid experience record");
}

#[test]
fn experience_record_rejects_invalid_range_and_confidence() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        outcome: ExperienceOutcome::Failed,
        extraction_status: ExperienceExtractionStatus::Degraded,
        source_first_sequence_no: 5,
        source_last_sequence_no: 4,
        summary: String::new(),
        signals: Vec::new(),
        confidence: 101,
        created_at: now,
        updated_at: now,
    };

    assert!(record.validate().is_err());

    record.source_first_sequence_no = 1;
    record.source_last_sequence_no = 1;
    record.confidence = 100;
    record.summary = "degraded extraction".to_owned();
    record.validate().expect("fixed record");
}
```

**Step 2: Run the domain test to verify failure**

Run:

```bash
cargo test -p zen-agent-domain --test learning_domain_smoke -q
```

Expected: FAIL because `learning.rs` and the exported types do not exist.

**Step 3: Implement the minimal domain module**

Create `crates/zen-agent-domain/src/learning.rs`:

```rust
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExperienceRecordId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExperienceOutcome {
    Succeeded,
    Failed,
    Blocked,
    Abandoned,
}

impl ExperienceOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Blocked => "BLOCKED",
            Self::Abandoned => "ABANDONED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExperienceExtractionStatus {
    Extracted,
    Degraded,
    Skipped,
}

impl ExperienceExtractionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Extracted => "EXTRACTED",
            Self::Degraded => "DEGRADED",
            Self::Skipped => "SKIPPED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LearningSignalKind {
    TaskSucceeded,
    TaskFailed,
    ApprovalPending,
    ApprovalDenied,
    ApprovalRemembered,
    ToolFailed,
    ProviderFailed,
    SessionResumed,
    RecoveryDegraded,
    OperatorCorrection,
}

impl LearningSignalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TaskSucceeded => "task_succeeded",
            Self::TaskFailed => "task_failed",
            Self::ApprovalPending => "approval_pending",
            Self::ApprovalDenied => "approval_denied",
            Self::ApprovalRemembered => "approval_remembered",
            Self::ToolFailed => "tool_failed",
            Self::ProviderFailed => "provider_failed",
            Self::SessionResumed => "session_resumed",
            Self::RecoveryDegraded => "recovery_degraded",
            Self::OperatorCorrection => "operator_correction",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningSignal {
    pub kind: LearningSignalKind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperienceRecord {
    pub experience_id: ExperienceRecordId,
    pub session_id: SessionId,
    pub task_id: TaskId,
    pub outcome: ExperienceOutcome,
    pub extraction_status: ExperienceExtractionStatus,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub summary: String,
    pub signals: Vec<LearningSignal>,
    pub confidence: u8,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ExperienceRecord {
    pub fn validate(&self) -> Result<()> {
        if self.source_first_sequence_no < 1 {
            return Err(anyhow!("experience source_first_sequence_no must be >= 1"));
        }
        if self.source_last_sequence_no < self.source_first_sequence_no {
            return Err(anyhow!("experience source_last_sequence_no must be >= source_first_sequence_no"));
        }
        if self.summary.trim().is_empty() {
            return Err(anyhow!("experience summary must not be empty"));
        }
        Ok(())
    }
}
```

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod learning;

pub use learning::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind,
};
```

Keep the new `mod learning;` near the other domain module declarations.

**Step 4: Run the domain test**

Run:

```bash
cargo test -p zen-agent-domain --test learning_domain_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/learning.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/learning_domain_smoke.rs
git commit -m "feat: add experience record domain contract"
```

## Task 2: Add Experience Record Store Port

**Files:**

- Create: `crates/zen-agent-ports/src/learning_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/learning_ports_smoke.rs`

**Step 1: Write the failing port smoke test**

Create `crates/zen-agent-ports/tests/learning_ports_smoke.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind, SessionId, TaskId,
};
use zen_agent_ports::ExperienceRecordStorePort;

struct InMemoryLearningStore;

#[async_trait]
impl ExperienceRecordStorePort for InMemoryLearningStore {
    async fn create_experience_record(
        &self,
        record: ExperienceRecord,
    ) -> Result<ExperienceRecord> {
        Ok(record)
    }

    async fn get_experience_record(
        &self,
        _experience_id: &ExperienceRecordId,
    ) -> Result<Option<ExperienceRecord>> {
        Ok(None)
    }

    async fn get_experience_record_for_task(
        &self,
        _task_id: &TaskId,
    ) -> Result<Option<ExperienceRecord>> {
        Ok(None)
    }

    async fn list_experience_records_for_session(
        &self,
        _session_id: &SessionId,
        _limit: usize,
    ) -> Result<Vec<ExperienceRecord>> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn experience_record_store_port_exposes_task_and_session_queries() -> Result<()> {
    let store = InMemoryLearningStore;
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        outcome: ExperienceOutcome::Succeeded,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no: 1,
        source_last_sequence_no: 3,
        summary: "Task succeeded.".to_owned(),
        signals: vec![LearningSignal {
            kind: LearningSignalKind::TaskSucceeded,
            detail: "task_state=SUCCEEDED".to_owned(),
        }],
        confidence: 100,
        created_at: now,
        updated_at: now,
    };

    let stored = store.create_experience_record(record.clone()).await?;
    assert_eq!(stored.task_id, record.task_id);
    assert!(store
        .get_experience_record_for_task(&record.task_id)
        .await?
        .is_none());
    assert!(store
        .list_experience_records_for_session(&record.session_id, 16)
        .await?
        .is_empty());

    Ok(())
}
```

**Step 2: Run the port test to verify failure**

Run:

```bash
cargo test -p zen-agent-ports --test learning_ports_smoke -q
```

Expected: FAIL because `ExperienceRecordStorePort` does not exist.

**Step 3: Implement the minimal port**

Create `crates/zen-agent-ports/src/learning_store.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ExperienceRecord, ExperienceRecordId, SessionId, TaskId};

#[async_trait]
pub trait ExperienceRecordStorePort {
    async fn create_experience_record(
        &self,
        record: ExperienceRecord,
    ) -> Result<ExperienceRecord>;

    async fn get_experience_record(
        &self,
        experience_id: &ExperienceRecordId,
    ) -> Result<Option<ExperienceRecord>>;

    async fn get_experience_record_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ExperienceRecord>>;

    async fn list_experience_records_for_session(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<Vec<ExperienceRecord>>;
}
```

Modify `crates/zen-agent-ports/src/lib.rs`:

```rust
mod learning_store;

pub use learning_store::ExperienceRecordStorePort;
```

Keep the module declaration and export near the other store ports.

**Step 4: Run the port test**

Run:

```bash
cargo test -p zen-agent-ports --test learning_ports_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-ports/src/learning_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/learning_ports_smoke.rs
git commit -m "feat: add experience record store port"
```

## Task 3: Add SQLite Experience Record Store

**Files:**

- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/learning_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_learning_store_smoke.rs`

**Step 1: Write the failing SQLite store test**

Create `crates/zen-agent-adapters/tests/sqlite_learning_store_smoke.rs`:

```rust
use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind, SessionId, SessionLifecycleState, SessionRecord, TaskId,
    TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{ExperienceRecordStorePort, SessionStorePort, TaskStorePort};

#[tokio::test]
async fn sqlite_learning_store_persists_experience_record_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("learning-store");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_session();
    let task = make_task(session.session_id.clone());
    first.create_session(session.clone()).await?;
    first.create_task(task.clone()).await?;

    let record = make_experience(session.session_id.clone(), task.task_id.clone());
    first.create_experience_record(record.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let by_task = reopened
        .get_experience_record_for_task(&task.task_id)
        .await?
        .expect("experience by task");
    assert_eq!(by_task.experience_id, record.experience_id);
    assert_eq!(by_task.outcome.as_str(), "SUCCEEDED");
    assert_eq!(by_task.signals[0].kind.as_str(), "task_succeeded");

    let by_session = reopened
        .list_experience_records_for_session(&session.session_id, 8)
        .await?;
    assert_eq!(by_session.len(), 1);
    Ok(())
}

#[tokio::test]
async fn sqlite_learning_store_rejects_duplicate_task_experience() -> Result<()> {
    let db_url = temp_sqlite_database_url("learning-store-duplicate");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_session();
    let task = make_task(session.session_id.clone());
    store.create_session(session.clone()).await?;
    store.create_task(task.clone()).await?;

    let first = make_experience(session.session_id.clone(), task.task_id.clone());
    let mut second = make_experience(session.session_id, task.task_id);
    second.experience_id = ExperienceRecordId(Uuid::new_v4());

    store.create_experience_record(first).await?;
    let err = store
        .create_experience_record(second)
        .await
        .expect_err("one experience per task in M1");
    assert!(err.to_string().contains("UNIQUE") || err.to_string().contains("unique"));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn make_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_task(session_id: SessionId) -> TaskRecord {
    let now = OffsetDateTime::now_utc();
    TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id,
        workspace_id: "default".to_owned(),
        input_text: "hello learning".to_owned(),
        lifecycle_state: TaskLifecycleState::Succeeded,
        created_at: now,
        updated_at: now,
    }
}

fn make_experience(session_id: SessionId, task_id: TaskId) -> ExperienceRecord {
    let now = OffsetDateTime::now_utc();
    ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id,
        task_id,
        outcome: ExperienceOutcome::Succeeded,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no: 1,
        source_last_sequence_no: 3,
        summary: "Task succeeded.".to_owned(),
        signals: vec![LearningSignal {
            kind: LearningSignalKind::TaskSucceeded,
            detail: "task_state=SUCCEEDED".to_owned(),
        }],
        confidence: 100,
        created_at: now,
        updated_at: now,
    }
}
```

If `TaskRecord` fields differ when implementing, adjust the fixture to match the current struct exactly.

**Step 2: Run the SQLite test to verify failure**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_learning_store_smoke -q
```

Expected: FAIL because the store and table do not exist.

**Step 3: Add the SQLite schema**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs` after `task_events` or near related task-owned tables:

```rust
sqlx::query(
    r#"
    CREATE TABLE IF NOT EXISTS experience_records (
        experience_id TEXT PRIMARY KEY,
        session_id TEXT NOT NULL,
        task_id TEXT NOT NULL UNIQUE,
        outcome TEXT NOT NULL,
        extraction_status TEXT NOT NULL,
        source_first_sequence_no INTEGER NOT NULL,
        source_last_sequence_no INTEGER NOT NULL,
        summary TEXT NOT NULL,
        signals_json TEXT NOT NULL,
        confidence INTEGER NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        FOREIGN KEY(session_id) REFERENCES sessions(session_id),
        FOREIGN KEY(task_id) REFERENCES tasks(task_id),
        CHECK (source_first_sequence_no >= 1),
        CHECK (source_last_sequence_no >= source_first_sequence_no),
        CHECK (confidence >= 0 AND confidence <= 100)
    );
    "#,
)
.execute(pool)
.await?;
```

Add indexes:

```rust
sqlx::query(
    r#"
    CREATE INDEX IF NOT EXISTS idx_experience_records_session_updated
    ON experience_records(session_id, updated_at DESC, experience_id DESC);
    "#,
)
.execute(pool)
.await?;

sqlx::query(
    r#"
    CREATE INDEX IF NOT EXISTS idx_experience_records_source_range
    ON experience_records(session_id, source_first_sequence_no, source_last_sequence_no);
    "#,
)
.execute(pool)
.await?;
```

**Step 4: Implement the SQLite store**

Create `crates/zen-agent-adapters/src/sqlite/learning_store.rs` implementing `ExperienceRecordStorePort` for `SqliteRuntimeStateStore`. Store `signals` as JSON using `serde_json::to_string` and parse with `serde_json::from_str`.

Use helper parsing functions:

```rust
fn parse_outcome(value: &str) -> Result<ExperienceOutcome> {
    match value {
        "SUCCEEDED" => Ok(ExperienceOutcome::Succeeded),
        "FAILED" => Ok(ExperienceOutcome::Failed),
        "BLOCKED" => Ok(ExperienceOutcome::Blocked),
        "ABANDONED" => Ok(ExperienceOutcome::Abandoned),
        _ => Err(anyhow!("unknown experience outcome: {value}")),
    }
}

fn parse_extraction_status(value: &str) -> Result<ExperienceExtractionStatus> {
    match value {
        "EXTRACTED" => Ok(ExperienceExtractionStatus::Extracted),
        "DEGRADED" => Ok(ExperienceExtractionStatus::Degraded),
        "SKIPPED" => Ok(ExperienceExtractionStatus::Skipped),
        _ => Err(anyhow!("unknown experience extraction status: {value}")),
    }
}
```

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod learning_store;
```

**Step 5: Run the SQLite store test**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_learning_store_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/learning_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/tests/sqlite_learning_store_smoke.rs
git commit -m "feat: persist experience records in sqlite"
```

## Task 4: Wire Experience Store Into App Service

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/src/learning_projection.rs`
- Create: `crates/zen-agent-app/tests/learning_projection_smoke.rs`

**Step 1: Write the failing app learning projection test**

Create `crates/zen-agent-app/tests/learning_projection_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn terminal_success_creates_extracted_experience_record() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "hello learning".to_owned())
        .await?;

    let experience = service
        .get_experience_record_for_task(submitted.task_id.clone())
        .await?
        .expect("experience record");

    assert_eq!(experience.task_id, submitted.task_id);
    assert_eq!(experience.session_id, started.session_id);
    assert_eq!(experience.outcome, "SUCCEEDED");
    assert_eq!(experience.extraction_status, "EXTRACTED");
    assert!(experience.source_first_sequence_no >= 1);
    assert!(experience.source_last_sequence_no >= experience.source_first_sequence_no);
    assert!(experience.summary.contains("SUCCEEDED"));
    assert!(experience.signals.iter().any(|signal| signal == "task_succeeded"));
    Ok(())
}

#[tokio::test]
async fn terminal_tool_failure_creates_failed_experience_record_without_hiding_runtime_failure() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("tool failure should still be returned to caller");
    assert!(err.to_string().contains("missing field"));

    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task_id = session.latest_task_id.expect("latest task");
    let experience = service
        .get_experience_record_for_task(task_id.clone())
        .await?
        .expect("experience record");

    assert_eq!(experience.task_id, task_id);
    assert_eq!(experience.outcome, "FAILED");
    assert_eq!(experience.extraction_status, "EXTRACTED");
    assert!(experience.signals.iter().any(|signal| signal == "task_failed"));
    assert!(experience.signals.iter().any(|signal| signal == "tool_failed"));

    let diagnostics = service.inspect_session(started.session_id, 0, 16).await?;
    assert_eq!(diagnostics.latest_tool_outcome.as_deref(), Some("FAILED"));
    Ok(())
}
```

Define the app-facing snapshot shape in the implementation as `ExperienceRecordSnapshot` with string fields:

```rust
pub struct ExperienceRecordSnapshot {
    pub experience_id: String,
    pub session_id: String,
    pub task_id: String,
    pub outcome: String,
    pub extraction_status: String,
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
    pub summary: String,
    pub signals: Vec<String>,
    pub confidence: u8,
}
```

**Step 2: Run the app test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
```

Expected: FAIL because app snapshots and projection APIs do not exist.

**Step 3: Add the learning projection module**

Create `crates/zen-agent-app/src/learning_projection.rs`. Implement a deterministic helper:

```rust
pub(crate) fn build_experience_record_from_terminal_task(
    session_id: SessionId,
    task: &TaskRecord,
    runtime_events: &[RuntimeEventRecord],
    latest_tool_outcome: Option<&str>,
    latest_provider_error_category: Option<&str>,
    now: OffsetDateTime,
) -> ExperienceRecord
```

Rules:

- `TaskLifecycleState::Succeeded` -> `ExperienceOutcome::Succeeded` and `task_succeeded`.
- `TaskLifecycleState::Failed` -> `ExperienceOutcome::Failed` and `task_failed`.
- `TaskLifecycleState::WaitingApproval` -> `ExperienceOutcome::Blocked` and `approval_pending`.
- `TaskLifecycleState::Canceled` -> `ExperienceOutcome::Abandoned`; add `approval_denied` when the runtime event stream includes an `ApprovalResolved` payload with `decision = "deny"`.
- Add `tool_failed` when latest tool outcome is `FAILED` or a `ToolCallCompleted` payload has `outcome = "FAILED"`.
- Add `provider_failed` when provider error category exists or a `ProviderErrorClassified` runtime event exists.
- Add `session_resumed` when a `SessionResumed` runtime event exists in source range.
- Add `recovery_degraded` when a `ContextSignalEmitted` note contains `degraded`.
- `source_first_sequence_no` is the first runtime event sequence for the task if available; otherwise the first session event.
- `source_last_sequence_no` is the latest runtime event sequence observed at terminal extraction time.
- `summary` should be compact and deterministic, for example `Task <task_id> ended as SUCCEEDED with signals: task_succeeded`.

Do not call the model or add LLM summarization in M1.

**Step 4: Wire the store into `SessionRuntimeAppService`**

Modify `crates/zen-agent-app/src/session_runtime.rs`:

- Add `ExperienceRecordStorePort` to the generic service bounds.
- Store the experience record store as a field. For the current SQLite service builders, the same `SqliteRuntimeStateStore` can satisfy this port.
- Add `ExperienceRecordSnapshot`.
- Add `get_experience_record_for_task(&self, task_id: String) -> Result<Option<ExperienceRecordSnapshot>>`.
- Add `list_experience_records_for_session(&self, session_id: String, limit: usize) -> Result<Vec<ExperienceRecordSnapshot>>`.
- After terminal success, failure, cancel, or waiting approval paths are persisted, call a private `project_terminal_experience_for_task`.
- If projection fails, catch the error, write a degraded extraction record if possible, and never change task lifecycle or returned runtime error.

The private projection method should be idempotent:

```rust
if self
    .experience_record_store
    .get_experience_record_for_task(&task.task_id)
    .await?
    .is_some()
{
    return Ok(());
}
```

**Step 5: Export the module and snapshot builders**

Modify `crates/zen-agent-app/src/lib.rs` only where needed to wire builders and public snapshots. Do not expose `learning_projection` as a public module unless tests require it.

**Step 6: Run the app learning test**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
```

Expected: PASS.

**Step 7: Run adjacent runtime tests**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
```

Expected: PASS. These prove M1 did not regress v0.3.3 diagnostics, tool outcome, or resume/interrupt behavior.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/learning_projection.rs crates/zen-agent-app/tests/learning_projection_smoke.rs
git commit -m "feat: project terminal tasks into experience records"
```

## Task 5: Add Extraction Status To Session Diagnostics And gRPC

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write the failing app diagnostics test**

Add to `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_surfaces_latest_experience_extraction_status() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    service
        .submit_prompt(started.session_id.clone(), "hello learning diagnostics".to_owned())
        .await?;

    let snapshot = service.inspect_session(started.session_id, 0, 16).await?;

    assert_eq!(
        snapshot.latest_experience_extraction_status.as_deref(),
        Some("EXTRACTED")
    );
    assert_eq!(
        snapshot.latest_experience_outcome.as_deref(),
        Some("SUCCEEDED")
    );
    assert!(snapshot.latest_experience_summary.is_some());
    Ok(())
}
```

**Step 2: Run the app diagnostics test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_latest_experience_extraction_status -q
```

Expected: FAIL because diagnostics fields do not exist.

**Step 3: Add app diagnostics fields**

Modify `SessionDiagnosticsSnapshot` in `crates/zen-agent-app/src/session_runtime.rs`:

```rust
pub latest_experience_id: Option<String>,
pub latest_experience_outcome: Option<String>,
pub latest_experience_extraction_status: Option<String>,
pub latest_experience_summary: Option<String>,
```

In `inspect_session`, query `list_experience_records_for_session(session_id, 1)` and map the latest record into these fields. If the query fails, return diagnostics with `latest_experience_extraction_status = Some("DEGRADED".to_owned())` and leave runtime diagnostics intact.

**Step 4: Run the app diagnostics test**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_latest_experience_extraction_status -q
```

Expected: PASS.

**Step 5: Write the failing gRPC diagnostics test**

Add to `bins/zen-agent-service/tests/grpc_smoke.rs` near existing diagnostics tests:

```rust
#[tokio::test]
async fn grpc_session_diagnostics_reports_latest_experience_extraction_status() -> Result<()> {
    let fixture = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(fixture.endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(fixture.endpoint).await?;

    let started = session_client
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    session_client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello learning diagnostics".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;

    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 16,
        })
        .await?
        .into_inner();

    assert_eq!(diagnostics.latest_experience_extraction_status, "EXTRACTED");
    assert_eq!(diagnostics.latest_experience_outcome, "SUCCEEDED");
    assert!(diagnostics.latest_experience_summary.contains("SUCCEEDED"));
    Ok(())
}
```

Use the actual fixture helper names from `grpc_smoke.rs`; do not create a parallel server fixture.

**Step 6: Run the gRPC test to verify failure**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_latest_experience_extraction_status -q
```

Expected: FAIL because proto/gRPC fields are missing.

**Step 7: Add proto fields and gRPC mapping**

Modify `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` in `GetSessionDiagnosticsReply`:

```proto
string latest_experience_id = <next_field_number>;
string latest_experience_outcome = <next_field_number>;
string latest_experience_extraction_status = <next_field_number>;
string latest_experience_summary = <next_field_number>;
```

Use the next available field numbers in that message. Then update `bins/zen-agent-service/src/grpc.rs` to forward the app snapshot fields unchanged, using empty strings for `None` to match existing proto style.

**Step 8: Run proto and gRPC tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_latest_experience_extraction_status -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose learning extraction status in diagnostics"
```

## Task 6: Add Learning Projection Degradation Coverage

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/learning_projection.rs`
- Modify: `crates/zen-agent-app/tests/learning_projection_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_learning_store_smoke.rs`

**Step 1: Add idempotency and degraded-source tests**

Add to `crates/zen-agent-app/tests/learning_projection_smoke.rs`:

```rust
#[tokio::test]
async fn repeated_inspection_does_not_duplicate_experience_record_for_task() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "hello idempotent learning".to_owned())
        .await?;

    let first = service
        .get_experience_record_for_task(submitted.task_id.clone())
        .await?;
    service.inspect_session(started.session_id.clone(), 0, 16).await?;
    let second = service
        .get_experience_record_for_task(submitted.task_id)
        .await?;

    assert_eq!(first, second);
    let records = service
        .list_experience_records_for_session(started.session_id, 8)
        .await?;
    assert_eq!(records.len(), 1);
    Ok(())
}
```

Add one focused test for a terminal canceled or waiting-approval task to prove `BLOCKED` or `ABANDONED` outcome mapping. Reuse existing approval prompt strings such as `approval:deploy prod` or `tool:legacy.echo hello` from current smoke tests.

**Step 2: Run the learning projection tests**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
```

Expected: PASS if Task 4 already handled these cases; otherwise FAIL with a focused outcome/idempotency gap.

**Step 3: Fix only projection logic if needed**

Update `crates/zen-agent-app/src/learning_projection.rs` and the private projection call site in `session_runtime.rs` only if the new tests fail. Do not change task lifecycle semantics to satisfy learning tests.

**Step 4: Add SQLite ordering coverage**

Add to `crates/zen-agent-adapters/tests/sqlite_learning_store_smoke.rs`:

```rust
#[tokio::test]
async fn sqlite_learning_store_lists_latest_experience_first_with_limit() -> Result<()> {
    // Create one session, two tasks, two records with increasing updated_at,
    // then assert limit=1 returns the later record.
    // Reuse helper constructors from this test file.
    Ok(())
}
```

Fill in the fixture fully when implementing; keep the assertion concrete:

```rust
assert_eq!(records.len(), 1);
assert_eq!(records[0].summary, "Second task succeeded.");
```

**Step 5: Run SQLite ordering test**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_learning_store_smoke sqlite_learning_store_lists_latest_experience_first_with_limit -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/learning_projection.rs crates/zen-agent-app/tests/learning_projection_smoke.rs crates/zen-agent-adapters/tests/sqlite_learning_store_smoke.rs
git commit -m "test: harden learning projection idempotency and ordering"
```

## Task 7: M1 Documentation And Release Evidence

**Files:**

- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md` only if the implementation contract changed
- Create: `docs/operations/2026-05-13-zen-agent-v0.4-learning-event-operator-notes.md`

**Step 1: Update M1 implementation status**

In `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`, update `V0.4-M1`:

- Change `实施状态：未启动` to a completed statement after code lands.
- Add the implemented plan link:
  `[2026-05-13-v0-4-m1-learning-event-schema-experience-record-projection-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.4/2026-05-13-v0-4-m1-learning-event-schema-experience-record-projection-implementation-plan.md)`
- Add concrete evidence commands from this plan.

**Step 2: Create operator notes**

Create `docs/operations/2026-05-13-zen-agent-v0.4-learning-event-operator-notes.md`:

```markdown
# Zen Agent v0.4 Learning Event Operator Notes

## Scope

`v0.4-M1` adds service-owned experience records derived from terminal task runtime evidence.

## Operator Evidence

- Session diagnostics expose latest experience extraction status.
- Each terminal task has at most one experience record.
- Experience records reference source session, task, and runtime event range.

## Limitations

- M1 does not create user profile facts.
- M1 does not generate skill candidates.
- M1 does not activate or mutate skills.
- M1 does not add multi-channel ingress.
```

**Step 3: Run focused M1 verification**

Run:

```bash
cargo test -p zen-agent-domain --test learning_domain_smoke -q
cargo test -p zen-agent-ports --test learning_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_learning_store_smoke -q
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_latest_experience_extraction_status -q
```

Expected: PASS.

**Step 4: Run regression smoke**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md docs/operations/2026-05-13-zen-agent-v0.4-learning-event-operator-notes.md
git commit -m "docs: record v0.4 m1 learning event evidence"
```

## Final Verification

Run:

```bash
cargo test -p zen-agent-domain --test learning_domain_smoke -q
cargo test -p zen-agent-ports --test learning_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_learning_store_smoke -q
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -q
```

Expected: PASS.

## Rollback Boundary

- Rolling back M1 must not delete or alter existing `sessions`, `runtime_events`, `tasks`, `task_events`, `tool_calls`, `approval_requests`, `memories`, or `session_context_projections` tables.
- If learning projection breaks task execution, disable only the projection call site and keep task terminal behavior intact.
- If diagnostics mapping breaks gRPC compatibility, remove only the new diagnostics fields and keep persisted experience records intact.
- Do not bypass a failed learning store by making CLI/TUI read SQLite directly.
