# V0.3.1-M2 Memory Explainability Long Session Degradation Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make memory recall/write success, degraded, skipped, and failure paths explainable in diagnostics and transcript-visible recovery notes while preserving long-session continuity.

**Architecture:** Keep memory truth service-owned in `zen-agent-app` and persisted through existing runtime events and diagnostics. Domain owns stable memory state vocabulary; app/runtime uses that vocabulary to build operator-facing notes; prompt assembly continues to consume memory blocks and M1 recovery projections without adding new providers or client-owned state.

**Tech Stack:** Rust workspace, `tokio`, `serde_json`, existing `MemoryRecord`, `ContextSignalEmittedPayload`, `SessionRuntimeAppService`, M1 `ProjectionLifecycleSource`, existing SQLite-backed test services, and current smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md`
- `docs/plans/v0.3/2026-05-07-v0-3-1-m1-compression-policy-recovery-projection-lifecycle-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`

## M1 Baseline To Preserve

M1 is implemented in commit `cb23651` and establishes stable compression/recovery lifecycle vocabulary:

- `CompressionTriggerReason::ThresholdExceeded.as_str() == "threshold_exceeded"`.
- `ProjectionLifecycleSource` exposes `none`, `rebuilt`, `persisted`, and `degraded`.
- Projection store read failure degrades to full event replay.
- Required M1 evidence passes:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```

M2 must build on this baseline and must not reopen workspace/crate/binary/gRPC ownership, provider routing, plugin runtime, or CLI/TUI runtime truth.

## Current Code Baseline

- `crates/zen-agent-domain/src/memory.rs` currently defines `MemoryScope` and `MemoryRecord`, but no stable recall/write state vocabulary.
- `crates/zen-agent-app/src/memory_context.rs` renders memory blocks into the system message as `Known memory blocks`.
- `crates/zen-agent-app/src/session_runtime.rs` currently uses lower-case ad hoc recall state strings (`ok`, `degraded`) in `build_recovery_note`.
- `attempt_session_memory_write_for_test` currently emits `memory_write=OK` or `memory_write=DEGRADED` through `ContextSignalEmitted`.
- `inspect_session` parses memory recall/write state out of context signal note tokens.
- `memory_context_smoke.rs` already proves memory context injection, context pressure trace, and non-terminal memory recall degradation.
- `diagnostics_runtime_smoke.rs` already proves degraded memory write diagnostics and M3 context/memory/compression/recovery diagnostics.

## M2 Scope

In scope:

- Stable domain vocabulary for memory recall/write state and memory failure category.
- Operator-facing note tokens that explain memory used, skipped, degraded, write ok, write skipped, write degraded, and terminal write failure.
- Diagnostics fields that surface stable uppercase state while preserving existing context pressure/recovery fields.
- Long-session degradation priority: compression/recovery first, memory fallback second, model turn continuation third.
- Clear non-terminal vs terminal memory failure policy.

Out of scope:

- No vector/semantic recall.
- No remote memory provider, Honcho, mem0, Supermemory, MCP, or plugin memory runtime.
- No new database table.
- No CLI/TUI direct SQLite reads or client-owned memory diagnostics.
- No model-generated memory summarizer.

## Task 1: Freeze Domain Memory State Vocabulary

**Files:**

- Modify: `crates/zen-agent-domain/src/memory.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/memory_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/memory_domain_smoke.rs`

**Step 1: Write failing domain vocabulary test**

Add this test to `crates/zen-agent-domain/tests/memory_domain_smoke.rs`:

```rust
#[test]
fn memory_runtime_contract_exposes_stable_state_and_failure_names() {
    assert_eq!(MemoryRuntimeState::Ok.as_str(), "OK");
    assert_eq!(MemoryRuntimeState::Skipped.as_str(), "SKIPPED");
    assert_eq!(MemoryRuntimeState::Degraded.as_str(), "DEGRADED");
    assert_eq!(MemoryRuntimeState::Failed.as_str(), "FAILED");

    assert_eq!(MemoryFailureCategory::Store.as_str(), "store");
    assert_eq!(MemoryFailureCategory::Io.as_str(), "io");
    assert_eq!(MemoryFailureCategory::Validation.as_str(), "validation");
    assert_eq!(MemoryFailureCategory::Unknown.as_str(), "unknown");
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-domain memory_runtime_contract_exposes_stable_state_and_failure_names -q
```

Expected: FAIL because the vocabulary does not exist.

**Step 3: Add minimal domain vocabulary**

In `crates/zen-agent-domain/src/memory.rs`, add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryRuntimeState {
    Ok,
    Skipped,
    Degraded,
    Failed,
}

impl MemoryRuntimeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Skipped => "SKIPPED",
            Self::Degraded => "DEGRADED",
            Self::Failed => "FAILED",
        }
    }

    pub fn as_note_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Skipped => "skipped",
            Self::Degraded => "degraded",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryFailureCategory {
    Store,
    Io,
    Validation,
    Unknown,
}

impl MemoryFailureCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Store => "store",
            Self::Io => "io",
            Self::Validation => "validation",
            Self::Unknown => "unknown",
        }
    }
}
```

Keep this vocabulary in domain. Do not create a new runtime event kind.

**Step 4: Re-export the vocabulary**

In `crates/zen-agent-domain/src/lib.rs`, update the memory export:

```rust
pub use memory::{
    MemoryFailureCategory, MemoryId, MemoryRecord, MemoryRuntimeState, MemoryScope,
};
```

**Step 5: Run domain memory tests**

Run:

```bash
cargo test -p zen-agent-domain --test memory_domain_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/memory.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/memory_domain_smoke.rs
git commit -m "feat: define memory runtime state vocabulary"
```

## Task 2: Use Stable Memory Recall Notes In Runtime Context Signals

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Test: `crates/zen-agent-app/tests/memory_context_smoke.rs`

**Step 1: Write failing success-state note test**

Extend `submit_prompt_emits_memory_recall_and_context_pressure_trace` in `crates/zen-agent-app/tests/memory_context_smoke.rs`:

```rust
assert!(context_event.payload_json.contains("memory_recall=ok"));
assert!(context_event.payload_json.contains("memory_recall_count=2"));
assert!(context_event.payload_json.contains("memory_recall_note=used"));
```

Keep the existing `memory=2` assertion for backward compatibility until all diagnostics consumers move to `memory_recall_count=`.

**Step 2: Write failing skipped-state test**

Add:

```rust
#[tokio::test]
async fn memory_recall_empty_context_is_explained_as_skipped() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .submit_prompt(started.session_id.clone(), "hello without memory".to_owned())
        .await?;

    let diagnostics = service.inspect_session(started.session_id, 0, 16).await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("SKIPPED"));
    assert_eq!(diagnostics.memory_recall_count, Some(0));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=skipped")
            && event.payload_json.contains("memory_recall_note=no_memory_blocks")
    }));
    Ok(())
}
```

**Step 3: Run tests to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
```

Expected: FAIL because notes do not yet include stable count/note tokens and empty memory recall currently reports `ok`.

**Step 4: Update recall state assignment**

In `crates/zen-agent-app/src/session_runtime.rs`, import:

```rust
MemoryFailureCategory, MemoryRuntimeState,
```

Replace the current recall match:

```rust
Ok(memories) => (memories, "ok".to_owned(), None),
Err(error) => (...),
```

with:

```rust
Ok(memories) if memories.is_empty() => (
    memories,
    MemoryRuntimeState::Skipped.as_note_str().to_owned(),
    None,
    "no_memory_blocks".to_owned(),
),
Ok(memories) => (
    memories,
    MemoryRuntimeState::Ok.as_note_str().to_owned(),
    None,
    "used".to_owned(),
),
Err(error) => (
    Vec::new(),
    MemoryRuntimeState::Degraded.as_note_str().to_owned(),
    Some(classify_memory_error_category(&error.to_string())),
    "fallback_without_memory".to_owned(),
),
```

This requires changing the tuple binding to:

```rust
let (memories, memory_recall_state, memory_recall_error, memory_recall_note) = ...
```

Apply the same change in the second model-turn path around the existing recall match near the tool continuation branch.

**Step 5: Extend `build_recovery_note`**

Change `build_recovery_note` signature to:

```rust
fn build_recovery_note(
    prompt_context: &crate::context_recovery::SessionPromptContext,
    memory_recall_state: &str,
    memory_recall_count: usize,
    memory_recall_note: &str,
    memory_recall_error: Option<&str>,
) -> String
```

Append stable tokens:

```rust
note.push_str(" memory_recall_count=");
note.push_str(&memory_recall_count.to_string());
note.push_str(" memory_recall_note=");
note.push_str(memory_recall_note);
```

Keep existing `memory_recall=` and `memory_recall_error=` tokens.

**Step 6: Update both callers**

Both prompt assembly call sites must pass:

```rust
memories.len(),
&memory_recall_note,
memory_recall_error.as_deref(),
```

**Step 7: Run memory context smoke**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/memory_context_smoke.rs
git commit -m "feat: explain memory recall state in context signals"
```

## Task 3: Stabilize Memory Write Diagnostics And Failure Classification

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Strengthen degraded write diagnostics test**

In `memory_write_failure_is_visible_in_diagnostics_without_blocking_turn`, add:

```rust
assert!(diagnostics.runtime_events.iter().any(|event| {
    event.event_kind == "ContextSignalEmitted"
        && event.payload_json.contains("memory_write=degraded")
        && event.payload_json.contains("memory_write_error=unknown")
        && event.payload_json.contains("memory_write_note=write_failed_non_terminal")
}));
```

Update the existing snapshot assertion to expect stable uppercase diagnostics:

```rust
assert_eq!(diagnostics.memory_write_state.as_deref(), Some("DEGRADED"));
```

**Step 2: Add successful write diagnostics test**

Add:

```rust
#[tokio::test]
async fn memory_write_success_is_visible_in_diagnostics() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(started.session_id.clone(), "remember success".to_owned())
        .await?;
    service
        .attempt_session_memory_write_for_test(
            started.session_id.clone(),
            submitted.task_id,
            "post-turn".to_owned(),
            "remember success".to_owned(),
        )
        .await?;

    let diagnostics = service.inspect_session(started.session_id, 0, 24).await?;
    assert_eq!(diagnostics.memory_write_state.as_deref(), Some("OK"));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_write=ok")
            && event.payload_json.contains("memory_write_note=written")
    }));
    Ok(())
}
```

**Step 3: Run diagnostics test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke memory_write -q
```

Expected: FAIL because write note tokens and casing are not stable yet.

**Step 4: Update write signal emission**

In `attempt_session_memory_write_for_test`, replace:

```rust
let write_state = match self.memory_store.create_memory(record).await {
    Ok(_) => "OK",
    Err(_) => "DEGRADED",
};
```

with:

```rust
let (write_state, write_note, write_error) = match self.memory_store.create_memory(record).await {
    Ok(_) => (
        MemoryRuntimeState::Ok,
        "written".to_owned(),
        None,
    ),
    Err(error) => (
        MemoryRuntimeState::Degraded,
        "write_failed_non_terminal".to_owned(),
        Some(classify_memory_error_category(&error.to_string())),
    ),
};
```

Change the emitted note to:

```rust
let mut note = format!(
    "memory_write={} memory_write_note={}",
    write_state.as_note_str(),
    write_note
);
if let Some(error_category) = write_error {
    note.push_str(" memory_write_error=");
    note.push_str(error_category.as_str());
}
```

**Step 5: Update memory error classifier**

Change `classify_memory_error_category` to return `MemoryFailureCategory`:

```rust
fn classify_memory_error_category(message: &str) -> MemoryFailureCategory
```

Add validation classification:

```rust
} else if lower.contains("validation") || lower.contains("invalid") || lower.contains("must ") {
    MemoryFailureCategory::Validation
```

Use `.as_str()` when rendering notes.

**Step 6: Normalize diagnostics parser**

In `inspect_session`, update memory write parsing:

```rust
.find_map(|payload| {
    parse_note_token(&payload.note, "memory_write=")
        .map(|value| value.to_ascii_uppercase())
})
```

**Step 7: Run diagnostics tests**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: stabilize memory write diagnostics"
```

## Task 4: Prove Long-Session Degradation Priority

**Files:**

- Modify: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs` only if tests expose a bug
- Test: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Add long-session memory recall failure test**

Add to `memory_context_smoke.rs`:

```rust
#[tokio::test]
async fn long_session_uses_projection_and_continues_when_memory_recall_degrades() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m2-long-session-memory-degraded");
    let service =
        zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let degraded =
        zen_agent_app::build_memory_recall_failing_test_service_with_database_url(&db_url).await?;
    let captured = degraded
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(captured[0].content.contains("projection=persisted"));

    let diagnostics = degraded.inspect_session(started.session_id, 0, 32).await?;
    assert_eq!(diagnostics.memory_recall_state.as_deref(), Some("DEGRADED"));
    assert_eq!(diagnostics.recovery_projection_state.as_deref(), Some("PERSISTED"));
    assert!(diagnostics.runtime_events.iter().any(|event| {
        event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall_note=fallback_without_memory")
    }));
    Ok(())
}
```

If `build_memory_recall_failing_test_service_with_database_url` does not exist yet, create it in Task 4 Step 3.

**Step 2: Run the test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke long_session_uses_projection_and_continues_when_memory_recall_degrades -q
```

Expected: FAIL because the database-url builder for recall-failing service does not exist and note tokens are not complete until earlier tasks land.

**Step 3: Add database-url recall failing builder**

In `crates/zen-agent-app/src/lib.rs`, add:

```rust
pub async fn build_memory_recall_failing_test_service_with_database_url(
    database_url: &str,
) -> anyhow::Result<RecallFailingTestAppService> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let workspace_root = unique_temp_workspace_root("zen-agent-memory-recall-failing-workspace");
    std::fs::create_dir_all(&workspace_root)?;
    let memory_store = FaultInjectingMemoryStore::recall_failing(store.clone());

    Ok(SessionRuntimeAppService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        store.clone(),
        memory_store,
        store.clone(),
        StaticToolRegistry::for_p4_m3(),
        NativeAndLegacyToolExecutor::for_p4_m3(),
        RecordingChatModel::default(),
        StaticPersonalPolicyEvaluator::for_p4_m4(),
        store.clone(),
        StaticSandboxProfileCatalog::for_p4_m4(),
        StaticExtensionCatalog::for_p5_m1(),
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}
```

Then make existing `build_memory_recall_failing_test_service()` call this helper after creating its temp DB URL.

**Step 4: Add temp DB helper to memory context smoke**

If `memory_context_smoke.rs` does not already have one, add:

```rust
fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
```

**Step 5: Run focused test**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke long_session_uses_projection_and_continues_when_memory_recall_degrades -q
```

Expected: PASS.

**Step 6: Run memory and diagnostics smoke**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/memory_context_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "test: lock long-session memory degradation priority"
```

## Task 5: Formalize Non-Terminal And Terminal Memory Failure Policy

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Test: `crates/zen-agent-app/tests/memory_context_smoke.rs`

**Step 1: Add terminal session lookup failure test**

Add:

```rust
#[tokio::test]
async fn memory_write_session_lookup_failure_remains_terminal() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id, "hello".to_owned())
        .await?;

    let error = service
        .attempt_session_memory_write_for_test(
            uuid::Uuid::new_v4().to_string(),
            submitted.task_id,
            "post-turn".to_owned(),
            "content".to_owned(),
        )
        .await
        .expect_err("missing session should be terminal");

    assert!(error.to_string().contains("session not found"));
    Ok(())
}
```

**Step 2: Add validation failure category test**

Add a small test by making `classify_memory_error_category` visible only if needed. Prefer testing through existing write-failing service if it can produce `unknown`; do not add public API just to test a private helper.

If a direct test is needed, add this private unit test at the bottom of `crates/zen-agent-app/src/session_runtime.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::MemoryFailureCategory;

    #[test]
    fn classifies_memory_validation_errors() {
        assert_eq!(
            classify_memory_error_category("SESSION memory must carry both workspace_id and session_id"),
            MemoryFailureCategory::Validation
        );
    }
}
```

**Step 3: Run tests to verify behavior**

Run:

```bash
cargo test -p zen-agent-app memory_write_session_lookup_failure_remains_terminal -q
cargo test -p zen-agent-app classifies_memory_validation_errors -q
```

Expected: PASS after Task 3 classifier changes. If the session lookup test fails, fix only the terminal path; do not degrade missing session.

**Step 4: Document policy in code via names, not comments**

Ensure non-terminal cases are represented as:

- recall store failure: `memory_recall=degraded`
- write store failure after a completed turn: `memory_write=degraded`
- empty recall: `memory_recall=skipped`
- missing session for memory write: terminal `Err("session not found")`

Avoid adding a separate policy table in code.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/memory_context_smoke.rs
git commit -m "test: define memory failure escalation policy"
```

## Task 6: Final M2 Verification And Optional Milestone Status Note

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md` only if the repo wants implementation status notes in roadmap docs
- Test: workspace commands below

**Step 1: Run M2 acceptance evidence**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 2: Run supporting domain test**

Run:

```bash
cargo test -p zen-agent-domain --test memory_domain_smoke -q
```

Expected: PASS.

**Step 3: Run M1 regression evidence**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-adapters --test sqlite_context_projection_smoke -q
```

Expected: PASS. M2 must not regress M1 lifecycle semantics.

**Step 4: Optional full workspace smoke**

Run if time allows:

```bash
cargo test -q
```

Expected: PASS. If it times out, rerun with a longer timeout before declaring release confidence.

**Step 5: Add milestone status note only after tests pass**

If roadmap docs track implementation status, add this under `V0.3.1-M2`:

```markdown
**Implementation status:** Completed after stable memory recall/write state vocabulary, operator-facing memory notes, long-session memory degradation priority, and memory diagnostics smoke passed.
```

Do not mark `V0.3.1-M3` or later milestones complete.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md
git commit -m "docs: record v0.3.1 m2 completion evidence"
```

Skip this commit if no docs status note is needed.

## Completion Criteria

- `MemoryRuntimeState` exposes stable `OK`, `SKIPPED`, `DEGRADED`, and `FAILED` diagnostics names.
- `MemoryFailureCategory` exposes stable `store`, `io`, `validation`, and `unknown` names.
- Memory recall with blocks emits `memory_recall=ok`, `memory_recall_count=N`, and `memory_recall_note=used`.
- Memory recall with no blocks emits `memory_recall=skipped`, count `0`, and note `no_memory_blocks`.
- Memory recall store failure emits `memory_recall=degraded`, error category, and note `fallback_without_memory`, while the turn completes.
- Memory write success emits `memory_write=ok` and `memory_write_note=written`.
- Memory write store failure emits `memory_write=degraded`, error category, and note `write_failed_non_terminal`, while diagnostics expose `DEGRADED`.
- Missing session for memory write remains terminal.
- Long sessions prefer persisted/rebuilt projection and compression before memory fallback.
- Required M2 evidence passes:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```
