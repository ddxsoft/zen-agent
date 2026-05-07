# V0.3.1-M1 Compression Policy Recovery Projection Lifecycle Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make the existing v0.3 compression and recovery baseline expose stable trigger policy, projection lifecycle, and rebuild explanation semantics without expanding runtime surface area.

**Architecture:** Keep recovery truth service-owned in app/runtime code and persisted runtime/projection stores. Domain owns stable compression and projection lifecycle vocabulary; core computes deterministic compression decisions; app decides persisted/rebuilt/degraded recovery behavior; adapters only persist the latest projection contract.

**Tech Stack:** Rust workspace, `tokio`, `sqlx` SQLite adapters, existing `ContextCompressionPolicy`, `SessionContextProjectionRecord`, `load_or_rebuild_session_prompt_context`, `assemble_turn_messages_with_trace`, and existing smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`

## M1 Scope

In scope:

- Stable compression trigger reason naming and priority.
- Explicit projection lifecycle states: no projection, rebuilt projection, persisted projection, degraded recovery.
- Stable diagnostics for source range, through sequence, replay event count, trigger reason, and rebuild/degrade note.
- Regression tests proving persisted reuse, rebuild, and degraded recovery semantics.

Out of scope:

- No model-based summarizer.
- No provider routing, fallback matrix, setup wizard, MCP, plugin runtime, browser, voice, or new tool family.
- No CLI/TUI ownership of session, task, context, or recovery truth.
- No new projection history table; M1 keeps the existing latest-projection store.

## Current Baseline

- `crates/zen-agent-core/src/compression.rs` currently returns `compression_reason: Some("threshold_exceeded")` when transcript count exceeds `max_inline_transcript_items`.
- `crates/zen-agent-domain/src/context_projection.rs` validates source range, through sequence, event count, and non-empty `compression_reason`, but these are still free-form strings.
- `crates/zen-agent-app/src/context_recovery.rs` prefers persisted projection and rebuilds from events when no projection exists, but projection lifecycle/degraded reasons are not first-class.
- `crates/zen-agent-app/src/prompt_assembly.rs` renders `RECOVERY INPUTS`, but does not yet include a stable lifecycle note for rebuilt or degraded recovery.
- `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs` round-trips projection metadata.

## Task 1: Freeze Domain Vocabulary For Compression And Projection Lifecycle

**Files:**

- Modify: `crates/zen-agent-domain/src/context_projection.rs`
- Modify: `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`

**Step 1: Write failing domain vocabulary test**

Add this focused test:

```rust
#[test]
fn projection_contract_exposes_stable_lifecycle_and_reason_names() {
    assert_eq!(CompressionTriggerReason::ThresholdExceeded.as_str(), "threshold_exceeded");
    assert_eq!(ProjectionLifecycleSource::Persisted.as_str(), "persisted");
    assert_eq!(ProjectionLifecycleSource::Rebuilt.as_str(), "rebuilt");
    assert_eq!(ProjectionLifecycleSource::Degraded.as_str(), "degraded");
    assert_eq!(ProjectionLifecycleSource::None.as_str(), "none");
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-domain projection_contract_exposes_stable_lifecycle_and_reason_names -q
```

Expected: FAIL because the enum/constant vocabulary does not exist yet.

**Step 3: Add minimal domain vocabulary**

In `crates/zen-agent-domain/src/context_projection.rs`, add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionTriggerReason {
    ThresholdExceeded,
}

impl CompressionTriggerReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThresholdExceeded => "threshold_exceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectionLifecycleSource {
    None,
    Rebuilt,
    Persisted,
    Degraded,
}

impl ProjectionLifecycleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Rebuilt => "rebuilt",
            Self::Persisted => "persisted",
            Self::Degraded => "degraded",
        }
    }
}
```

Keep `SessionContextProjectionRecord.compression_reason` as `String` for persistence compatibility. Do not add a migration for enum storage.

**Step 4: Use vocabulary in constructor tests**

Update existing projection tests to use:

```rust
CompressionTriggerReason::ThresholdExceeded.as_str().to_owned()
```

instead of literal `"threshold_exceeded"` when constructing records.

**Step 5: Run domain tests**

Run:

```bash
cargo test -p zen-agent-domain --test context_projection_domain_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/context_projection.rs crates/zen-agent-domain/tests/context_projection_domain_smoke.rs
git commit -m "feat: freeze context projection lifecycle vocabulary"
```

## Task 2: Make Compression Trigger Policy Explicit And Tested

**Files:**

- Modify: `crates/zen-agent-core/src/compression.rs`
- Modify: `crates/zen-agent-core/tests/compression_smoke.rs` or create `crates/zen-agent-core/tests/compression_policy_smoke.rs`
- Test: `crates/zen-agent-core/tests/compression_policy_smoke.rs`

**Step 1: Write failing policy boundary tests**

Create `crates/zen-agent-core/tests/compression_policy_smoke.rs` if no focused compression test file exists:

```rust
use zen_agent_core::{compress_transcript_for_context, ContextCompressionPolicy};
use zen_agent_domain::{CompressionTriggerReason, TranscriptItem};

#[test]
fn compression_does_not_trigger_at_inline_threshold() {
    let policy = ContextCompressionPolicy {
        max_inline_transcript_items: 4,
        tail_items: 2,
        max_chars_per_item: 20,
    };
    let items = transcript_items(4);

    let decision = compress_transcript_for_context(&items, &policy);

    assert!(decision.compressed_block.is_none());
    assert!(decision.compression_reason.is_none());
    assert_eq!(decision.tail_items.len(), 4);
}

#[test]
fn compression_triggers_above_inline_threshold_with_stable_metadata() {
    let policy = ContextCompressionPolicy {
        max_inline_transcript_items: 4,
        tail_items: 2,
        max_chars_per_item: 20,
    };
    let items = transcript_items(6);

    let decision = compress_transcript_for_context(&items, &policy);

    assert!(decision.compressed_block.expect("compressed").contains("COMPRESSED CONTEXT"));
    assert_eq!(decision.through_sequence_no, Some(4));
    assert_eq!(decision.source_first_sequence_no, Some(1));
    assert_eq!(decision.source_event_count, 4);
    assert_eq!(
        decision.compression_reason.as_deref(),
        Some(CompressionTriggerReason::ThresholdExceeded.as_str())
    );
    assert_eq!(decision.tail_items.len(), 2);
}

fn transcript_items(count: i64) -> Vec<TranscriptItem> {
    (1..=count)
        .map(|sequence_no| TranscriptItem {
            sequence_no,
            role: zen_agent_domain::TranscriptRole::User,
            text: format!("turn-{sequence_no}"),
        })
        .collect()
}
```

Adjust field names only if `TranscriptItem` differs from this constructor shape.

**Step 2: Run tests to verify current behavior**

Run:

```bash
cargo test -p zen-agent-core --test compression_policy_smoke -q
```

Expected: FAIL until imports and stable domain vocabulary are wired into core.

**Step 3: Replace compression reason literal**

In `crates/zen-agent-core/src/compression.rs`, import the domain vocabulary:

```rust
use zen_agent_domain::{CompressionTriggerReason, TranscriptItem};
```

Then replace:

```rust
Some("threshold_exceeded".to_owned())
```

with:

```rust
Some(CompressionTriggerReason::ThresholdExceeded.as_str().to_owned())
```

Do not change the deterministic compression algorithm.

**Step 4: Run core tests**

Run:

```bash
cargo test -p zen-agent-core -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/compression.rs crates/zen-agent-core/tests/compression_policy_smoke.rs
git commit -m "test: lock compression trigger policy"
```

## Task 3: Make Recovery Lifecycle Explicit In App Context Loading

**Files:**

- Modify: `crates/zen-agent-app/src/context_recovery.rs`
- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Test: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`

**Step 1: Write failing rebuilt lifecycle test**

Add to `crates/zen-agent-app/tests/compression_recovery_smoke.rs`:

```rust
#[tokio::test]
async fn recovery_rebuild_exposes_lifecycle_source_range_and_reason() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m1-rebuilt-recovery");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("RECOVERY INPUTS"));
    assert!(captured[0].content.contains("projection=rebuilt"));
    assert!(captured[0].content.contains("source_range="));
    assert!(captured[0].content.contains("reason=threshold_exceeded"));
}
```

This test intentionally uses the same service instance so the first compressed prompt path proves rebuild semantics before reopen/persisted reuse.

**Step 2: Run test to verify failure or characterize current gap**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke recovery_rebuild_exposes_lifecycle_source_range_and_reason -q
```

Expected: FAIL if prompt diagnostics still omit rebuilt lifecycle details; PASS only if M3 already covers this exact behavior.

**Step 3: Use stable lifecycle names in context recovery**

In `crates/zen-agent-app/src/context_recovery.rs`, import:

```rust
use zen_agent_domain::{CompressionTriggerReason, ProjectionLifecycleSource, RuntimeEventRecord, SessionContextProjectionRecord, SessionId};
```

Replace literal projection sources with:

```rust
ProjectionLifecycleSource::Persisted.as_str().to_owned()
ProjectionLifecycleSource::Rebuilt.as_str().to_owned()
ProjectionLifecycleSource::None.as_str().to_owned()
```

Replace fallback reason:

```rust
CompressionTriggerReason::ThresholdExceeded.as_str().to_owned()
```

**Step 4: Run focused smoke test**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/context_recovery.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs
git commit -m "feat: expose rebuilt recovery lifecycle"
```

## Task 4: Add Degraded Recovery Semantics For Projection Store Failures

**Files:**

- Modify: `crates/zen-agent-app/src/context_recovery.rs`
- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Test: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`

**Step 1: Write failing degraded recovery test**

Add a test-local projection store wrapper that fails `get_latest_session_projection` but allows the event store to remain readable. If existing test builders make this awkward, put a small in-memory fake in the test file that implements `ContextProjectionStorePort`.

Target behavior:

```rust
#[tokio::test]
async fn recovery_degrades_to_event_replay_when_projection_store_read_fails() -> Result<()> {
    // Arrange a session with prior runtime events and a projection store fake that returns Err
    // from get_latest_session_projection.
    //
    // Act: call load_or_rebuild_session_prompt_context directly.
    //
    // Assert:
    // - projection_source == "degraded"
    // - compressed_block is None
    // - replay_events contains all prior events
    // - latest_sequence_no reflects the latest event
    // - compression_reason is None
    Ok(())
}
```

Use exact existing constructors from `RuntimeEventRecord` tests rather than adding new app APIs.

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke recovery_degrades_to_event_replay_when_projection_store_read_fails -q
```

Expected: FAIL because `load_or_rebuild_session_prompt_context` currently propagates projection store read errors.

**Step 3: Implement minimal degraded read path**

In `load_or_rebuild_session_prompt_context`:

1. Try `projection_store.get_latest_session_projection(session_id).await`.
2. On `Ok(Some(projection))`, keep existing persisted behavior.
3. On `Ok(None)`, keep existing rebuild behavior.
4. On `Err(_)`, load all session events from `event_store.list_session_events(session_id).await?` and return:

```rust
SessionPromptContext {
    compressed_block: None,
    replay_events: prior_events,
    through_sequence_no: None,
    latest_sequence_no,
    used_persisted_projection: false,
    projection_source: ProjectionLifecycleSource::Degraded.as_str().to_owned(),
    source_first_sequence_no: None,
    source_last_sequence_no: None,
    source_event_count: 0,
    compression_reason: None,
}
```

Do not swallow event-store failures; without events, recovery cannot safely continue.

**Step 4: Include degraded note in prompt diagnostics**

If `RECOVERY INPUTS` only prints `projection=degraded`, keep it minimal for M1. Do not add a new runtime event kind.

**Step 5: Run focused tests**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/context_recovery.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs
git commit -m "feat: degrade recovery on projection read failure"
```

## Task 5: Lock Persisted Projection Reuse And SQLite Metadata Round Trip

**Files:**

- Modify: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs` only if tests expose a bug
- Test: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`

**Step 1: Strengthen latest projection update test**

Add to `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`:

```rust
#[tokio::test]
async fn sqlite_projection_store_replaces_latest_projection_lifecycle_metadata() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m1-projection-replace");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let now = OffsetDateTime::now_utc();

    store.create_session(session.clone()).await?;
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            1,
            4,
            4,
            "threshold_exceeded".to_owned(),
            "old".to_owned(),
            now,
        ))
        .await?;
    store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session.session_id.clone(),
            session.workspace_id.clone(),
            5,
            9,
            5,
            "threshold_exceeded".to_owned(),
            "new".to_owned(),
            now,
        ))
        .await?;

    let loaded = store
        .get_latest_session_projection(&session.session_id)
        .await?
        .expect("projection");

    assert_eq!(loaded.source_first_sequence_no, 5);
    assert_eq!(loaded.source_last_sequence_no, 9);
    assert_eq!(loaded.through_sequence_no, 9);
    assert_eq!(loaded.source_event_count, 5);
    assert_eq!(loaded.compressed_transcript, "new");
}
```

**Step 2: Run adapter test**

Run:

```bash
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```

Expected: PASS if existing upsert is correct; otherwise FAIL and fix only the adapter mapping/upsert.

**Step 3: Fix adapter only if needed**

If the test fails, update `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs` so `ON CONFLICT(session_id)` replaces all latest-projection metadata fields:

- `projection_id`
- `workspace_id`
- `through_sequence_no`
- `source_first_sequence_no`
- `source_last_sequence_no`
- `source_event_count`
- `compression_reason`
- `compressed_transcript`
- `updated_at`

Do not create a projection history table.

**Step 4: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/context_projection_store.rs crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs
git commit -m "test: lock sqlite latest projection metadata"
```

## Task 6: Final M1 Verification And Documentation Note

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md` only if implementation status needs a short note
- Test: workspace commands below

**Step 1: Run M1 acceptance evidence**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```

Expected: PASS.

**Step 2: Run focused supporting tests**

Run:

```bash
cargo test -p zen-agent-domain --test context_projection_domain_smoke -q
cargo test -p zen-agent-core --test compression_policy_smoke -q
```

Expected: PASS.

**Step 3: Optional full workspace smoke**

Run if time allows:

```bash
cargo test -q
```

Expected: PASS. If unrelated failures appear, record exact failing package/test and continue only after confirming they are outside M1.

**Step 4: Update milestone status note only after tests pass**

If the repo tracks implementation status in milestone docs, add a short M1 status note under `V0.3.1-M1`:

```markdown
**Implementation status:** Completed after compression trigger vocabulary, projection lifecycle diagnostics, persisted/rebuilt/degraded recovery tests, and SQLite latest-projection metadata smoke passed.
```

Do not mark `V0.3.1-M2` or later milestones complete.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md
git commit -m "docs: record v0.3.1 m1 completion evidence"
```

Skip this commit if no docs status note is needed.

## Completion Criteria

- `CompressionTriggerReason::ThresholdExceeded.as_str() == "threshold_exceeded"`.
- `ProjectionLifecycleSource` exposes stable `none`, `rebuilt`, `persisted`, and `degraded` names.
- Compression does not trigger at the inline threshold and does trigger above it with stable source range metadata.
- Recovery prompt diagnostics distinguish rebuilt projection, persisted projection, and degraded recovery.
- Projection store read failure degrades to full event replay; event store failure still fails the turn.
- SQLite latest projection replacement round-trips all metadata.
- Required M1 evidence passes:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```
