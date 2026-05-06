# V0.3-M3 Context Memory Compression Recovery Hardening Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make long-running local sessions observable and recoverable by hardening context pressure, memory recall/write, transcript compression, recovery projection, resume prompt rebuild, and diagnostics.

**Architecture:** Keep `zen-agent-service` as the only runtime owner. Context, memory, compression, and recovery remain local single-user runtime substrate owned by app/service code; CLI/TUI only consume gRPC diagnostics/events. The implementation extends existing memory/projection/prompt assembly modules instead of introducing remote memory providers, provider routers, or client-side recovery logic.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `sqlx` SQLite adapters, existing `SessionRuntimeAppService`, existing `RuntimeEventKind::ContextSignalEmitted`, existing memory and context projection ports.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m1-streaming-runtime-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m2-interactive-tui-cli-local-console-implementation-plan.md`

## Current Code Baseline

M2 has landed the interactive thin-client path, so M3 must not move state into CLI/TUI. The current code already has the following primitives:

- `crates/zen-agent-domain/src/memory.rs` defines `MemoryRecord` and `MemoryScope`.
- `crates/zen-agent-domain/src/context_projection.rs` defines `SessionContextProjectionRecord`.
- `crates/zen-agent-core/src/compression.rs` has `ContextCompressionPolicy` and deterministic transcript compression.
- `crates/zen-agent-app/src/context_recovery.rs` loads or rebuilds a session prompt context from events and latest projection.
- `crates/zen-agent-app/src/prompt_assembly.rs` combines workspace, memory, skill context, compressed context, replay events, and the new user prompt.
- `crates/zen-agent-app/src/session_runtime.rs` currently emits `ContextSignalEmitted` with placeholder `used_context_units: 0`, `max_context_units: 0`, and `context accounting not yet enabled`.
- `crates/zen-agent-app/tests/compression_recovery_smoke.rs` already proves persisted projection reuse after reopen, but not projection metadata, diagnostics, memory failure degradation, or resume explanation.

## M3 Scope

In scope:

- Deterministic context pressure accounting before model calls.
- Domain-level pressure threshold policy and stable `OK` / `WARN` / `CRITICAL` states.
- Memory recall report for user/workspace/session memory blocks used in prompt assembly.
- Memory write/recall failure degradation that does not fail the current turn.
- Compression projection metadata explaining source event range, trigger reason, and replay tail.
- Recovery prompt explanation that states whether persisted projection, rebuilt projection, memory, skill context, and replay events were used.
- Session diagnostics fields for latest context pressure, compression, memory recall/write, and recovery state.
- gRPC/proto/service diagnostics exposure for operator-visible M3 facts.
- SQLite schema/store support for added projection metadata.

Out of scope:

- No Honcho, mem0, Supermemory, remote memory namespace, or memory plugin provider.
- No semantic/vector recall.
- No model-based summarizer; compression remains deterministic.
- No provider/profile/model switching.
- No CLI/TUI direct SQLite reads.
- No client-side compression or recovery rebuild.

## Task 1: Freeze Domain Context Pressure And Projection Metadata

**Files:**

- Modify: `crates/zen-agent-core/src/compression.rs`
- Modify: `crates/zen-agent-domain/src/context_projection.rs`
- Modify: `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`

**Step 1: Write failing context pressure policy test**

Add a test to `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs` or a new focused domain smoke test:

```rust
#[test]
fn context_pressure_payload_carries_non_placeholder_accounting() {
    let payload = ContextSignalEmittedPayload {
        task_id: "task-1".to_owned(),
        pressure_state: "WARN".to_owned(),
        used_context_units: 90,
        max_context_units: 100,
        note: "context pressure WARN: 90/100 units; memory=2 projection=persisted replay_events=4".to_owned(),
    };

    assert_eq!(payload.pressure_state, "WARN");
    assert_eq!(payload.used_context_units, 90);
    assert_eq!(payload.max_context_units, 100);
    assert!(payload.note.contains("projection=persisted"));
}
```

**Step 2: Run domain event test to verify it fails or captures current gap**

Run:

```bash
cargo test -p zen-agent-domain context_pressure_payload_carries_non_placeholder_accounting -q
```

Expected: FAIL until imports/test placement are completed, or PASS as a characterization test while later app tests fail on placeholder accounting.

**Step 3: Write failing projection metadata test**

Extend `crates/zen-agent-domain/tests/context_projection_domain_smoke.rs`:

```rust
#[test]
fn session_context_projection_records_compression_range_and_reason() {
    let projection = SessionContextProjectionRecord::new_for_compression(
        SessionId(Uuid::new_v4()),
        "bootstrap-workspace".to_owned(),
        2,
        9,
        6,
        "threshold_exceeded".to_owned(),
        "COMPRESSED CONTEXT".to_owned(),
        OffsetDateTime::now_utc(),
    );

    projection.validate().expect("valid projection");
    assert_eq!(projection.source_first_sequence_no, 2);
    assert_eq!(projection.source_last_sequence_no, 9);
    assert_eq!(projection.source_event_count, 6);
    assert_eq!(projection.compression_reason, "threshold_exceeded");
}
```

**Step 4: Run projection test to verify failure**

Run:

```bash
cargo test -p zen-agent-domain session_context_projection_records_compression_range_and_reason -q
```

Expected: FAIL because `SessionContextProjectionRecord` lacks metadata fields and constructor.

**Step 5: Extend projection domain record minimally**

In `crates/zen-agent-domain/src/context_projection.rs`, add fields:

```rust
pub source_first_sequence_no: i64,
pub source_last_sequence_no: i64,
pub source_event_count: usize,
pub compression_reason: String,
```

Add `new_for_compression(...)` and validation rules:

```rust
if self.source_first_sequence_no < 1 { ... }
if self.source_last_sequence_no < self.source_first_sequence_no { ... }
if self.through_sequence_no != self.source_last_sequence_no { ... }
if self.source_event_count == 0 { ... }
if self.compression_reason.trim().is_empty() { ... }
```

**Step 6: Run domain tests**

Run:

```bash
cargo test -p zen-agent-domain memory_domain_smoke context_projection_domain_smoke runtime_event_domain_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-core/src/compression.rs crates/zen-agent-domain/src/context_projection.rs crates/zen-agent-domain/tests/context_projection_domain_smoke.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs
git commit -m "feat: define m3 context projection metadata"
```

## Task 2: Add Deterministic Prompt Assembly Trace And Context Pressure

**Files:**

- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/memory_context.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Test: `crates/zen-agent-app/tests/memory_context_smoke.rs`

**Step 1: Write failing prompt trace test**

Add to `crates/zen-agent-app/tests/memory_context_smoke.rs`:

```rust
#[tokio::test]
async fn submit_prompt_emits_memory_recall_and_context_pressure_trace() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .remember_user_memory("preference".to_owned(), "Prefer concise plans.".to_owned())
        .await?;
    service
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "repo".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;

    service.submit_prompt(started.session_id.clone(), "hello".to_owned()).await?;
    let diagnostics = service.inspect_session(started.session_id, 0, 16).await?;

    let context_event = diagnostics
        .runtime_events
        .iter()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context event");

    assert!(context_event.payload_json.contains("\"used_context_units\":"));
    assert!(!context_event.payload_json.contains("\"used_context_units\":0"));
    assert!(context_event.payload_json.contains("memory=2"));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke submit_prompt_emits_memory_recall_and_context_pressure_trace -- --exact
```

Expected: FAIL because context accounting is still placeholder `0/0` and note lacks memory recall details.

**Step 3: Add prompt assembly trace type**

In `crates/zen-agent-app/src/prompt_assembly.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAssemblyTrace {
    pub used_context_units: u32,
    pub max_context_units: u32,
    pub pressure_state: String,
    pub memory_count: usize,
    pub skill_block_count: usize,
    pub replay_event_count: usize,
    pub used_compressed_projection: bool,
    pub projection_through_sequence_no: Option<i64>,
    pub recovery_note: String,
}
```

Add `assemble_turn_messages_with_trace(...) -> Result<(Vec<ModelMessage>, PromptAssemblyTrace)>`. Keep existing `assemble_turn_messages(...)` as a wrapper for old tests and callers if needed.

**Step 4: Implement deterministic pressure accounting**

Use a simple deterministic heuristic for M3:

```rust
fn estimate_context_units(messages: &[ModelMessage]) -> u32 {
    messages
        .iter()
        .map(|message| ((message.content.chars().count() + 3) / 4) as u32)
        .sum()
}
```

Use a local M3 max until provider capability lands in M4:

```rust
const M3_DEFAULT_MAX_CONTEXT_UNITS: u32 = 8_000;
const M3_WARN_CONTEXT_PERCENT: u32 = 70;
const M3_CRITICAL_CONTEXT_PERCENT: u32 = 90;
```

State rules:

- `OK` when used is below 70%.
- `WARN` when used is at least 70% and below 90%.
- `CRITICAL` when used is at least 90%.

**Step 5: Use trace in runtime event emission**

In `crates/zen-agent-app/src/session_runtime.rs`, call `assemble_turn_messages_with_trace(...)` before model execution and emit `ContextSignalEmitted` with real trace values. Remove the per-loop placeholder context event from `execute_model_turn_loop`; context pressure is a prompt assembly fact, not a model retry-loop placeholder.

The note should be stable and parseable by operators:

```text
context pressure OK: 42/8000 units; memory=2 skill_blocks=1 projection=persisted through=17 replay_events=4
```

**Step 6: Run app memory tests**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/memory_context.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/memory_context_smoke.rs
git commit -m "feat: emit m3 prompt context pressure trace"
```

## Task 3: Persist Compression Metadata In SQLite Projection Store

**Files:**

- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/context_projection_store.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs`

**Step 1: Write failing SQLite projection metadata test**

Add or extend `sqlite_context_projection_smoke.rs`:

```rust
#[tokio::test]
async fn sqlite_context_projection_roundtrips_compression_metadata() -> Result<()> {
    let store = connect_temp_store("m3-context-projection").await?;
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();

    let stored = store
        .upsert_latest_session_projection(SessionContextProjectionRecord::new_for_compression(
            session_id.clone(),
            "bootstrap-workspace".to_owned(),
            2,
            9,
            6,
            "threshold_exceeded".to_owned(),
            "COMPRESSED CONTEXT".to_owned(),
            now,
        ))
        .await?;
    let loaded = store
        .get_latest_session_projection(&session_id)
        .await?
        .expect("projection");

    assert_eq!(loaded.source_first_sequence_no, stored.source_first_sequence_no);
    assert_eq!(loaded.source_last_sequence_no, stored.source_last_sequence_no);
    assert_eq!(loaded.source_event_count, stored.source_event_count);
    assert_eq!(loaded.compression_reason, "threshold_exceeded");
}
```

**Step 2: Run adapter test to verify failure**

Run:

```bash
cargo test -p zen-agent-adapters sqlite_context_projection_roundtrips_compression_metadata -q
```

Expected: FAIL because schema and row mapping do not contain metadata columns.

**Step 3: Extend SQLite schema**

In `crates/zen-agent-adapters/src/sqlite/schema.rs`, extend `session_context_projections` with:

```sql
source_first_sequence_no INTEGER NOT NULL DEFAULT 1,
source_last_sequence_no INTEGER NOT NULL DEFAULT 1,
source_event_count INTEGER NOT NULL DEFAULT 1,
compression_reason TEXT NOT NULL DEFAULT 'legacy_projection'
```

Use existing schema initialization style. If the schema is migrated with `CREATE TABLE IF NOT EXISTS`, also add idempotent `ALTER TABLE ... ADD COLUMN` guards following the repository pattern.

**Step 4: Update store insert/upsert/select mapping**

In `context_projection_store.rs`, bind and select the four new columns. Convert `source_event_count` safely between SQLite integer and `usize`.

**Step 5: Run adapter tests**

Run:

```bash
cargo test -p zen-agent-adapters sqlite_context_projection_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/context_projection_store.rs crates/zen-agent-adapters/tests/sqlite_context_projection_smoke.rs
git commit -m "feat: persist m3 compression projection metadata"
```

## Task 4: Harden Compression And Recovery Rebuild Semantics

**Files:**

- Modify: `crates/zen-agent-app/src/context_recovery.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Test: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`

**Step 1: Write failing recovery explanation test**

Add to `compression_recovery_smoke.rs`:

```rust
#[tokio::test]
async fn resumed_prompt_explains_recovery_inputs_after_projection_reuse() -> Result<()> {
    let db_url = temp_sqlite_database_url("m3-recovery-explanation");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    service
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "focus".to_owned(),
            "M3 recovery hardening is active.".to_owned(),
        )
        .await?;
    for turn in 0..6 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    drop(service);

    let reopened =
        zen_agent_app::build_projection_read_test_service_with_database_url(&db_url).await?;
    reopened.resume_session(started.session_id.clone()).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id, "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("RECOVERY INPUTS"));
    assert!(captured[0].content.contains("projection=persisted"));
    assert!(captured[0].content.contains("memory_blocks=1"));
    assert!(captured[0].content.contains("replay_events="));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke resumed_prompt_explains_recovery_inputs_after_projection_reuse -- --exact
```

Expected: FAIL because the system prompt currently includes compressed context but no explicit recovery explanation.

**Step 3: Add recovery metadata to `SessionPromptContext`**

In `context_recovery.rs`, extend `SessionPromptContext`:

```rust
pub projection_source: String, // "none" | "rebuilt" | "persisted"
pub source_first_sequence_no: Option<i64>,
pub source_last_sequence_no: Option<i64>,
pub source_event_count: usize,
pub compression_reason: Option<String>,
```

Populate these fields both when using a persisted projection and when rebuilding from events.

**Step 4: Store rebuilt projection with metadata**

When `compress_transcript_for_context(...)` returns a compressed block, persist via `SessionContextProjectionRecord::new_for_compression(...)` using:

- `source_first_sequence_no`: first compressed transcript item sequence.
- `source_last_sequence_no`: `decision.through_sequence_no`.
- `source_event_count`: number of compressed transcript items.
- `compression_reason`: `threshold_exceeded`.

**Step 5: Render recovery explanation into system prompt**

In `prompt_assembly.rs`, add a small recovery block after compressed context:

```text
RECOVERY INPUTS
- projection=persisted through=17 source_range=2..17 reason=threshold_exceeded
- memory_blocks=3
- skill_blocks=1
- replay_events=4
```

Keep this deterministic and concise. Do not include full raw events in the explanation.

**Step 6: Run compression recovery tests**

Run:

```bash
cargo test -p zen-agent-app --test compression_recovery_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/context_recovery.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs
git commit -m "feat: explain m3 recovery prompt inputs"
```

## Task 5: Degrade Memory Recall/Write Failures Without Failing Turns

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Write failing memory recall degradation test**

Add a test-only memory store wrapper in `crates/zen-agent-app/src/lib.rs` or a test module helper that delegates to SQLite but returns an error from `list_memories_for_context`.

Add to `memory_context_smoke.rs`:

```rust
#[tokio::test]
async fn memory_recall_failure_does_not_block_current_turn() -> Result<()> {
    let service = zen_agent_app::build_memory_recall_failing_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(started.session_id.clone(), "hello despite memory failure".to_owned())
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service.inspect_session(started.session_id, 0, 16).await?;
    assert!(diagnostics
        .runtime_events
        .iter()
        .any(|event| event.event_kind == "ContextSignalEmitted"
            && event.payload_json.contains("memory_recall=degraded")));
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke memory_recall_failure_does_not_block_current_turn -- --exact
```

Expected: FAIL because `list_memories_for_context` errors currently propagate and fail the prompt.

**Step 3: Catch memory recall errors in `submit_prompt_for_session`**

In `session_runtime.rs`, replace direct `?` on memory recall with degradation:

```rust
let (memories, memory_recall_state, memory_recall_error) =
    match self.memory_store.list_memories_for_context(...).await {
        Ok(memories) => (memories, "ok", None),
        Err(error) => (Vec::new(), "degraded", Some(error.to_string())),
    };
```

Include `memory_recall=degraded` and a short redacted error category in the context signal note. Do not leak secrets or full connection strings.

**Step 4: Write failing memory write degradation test**

Add to `diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn memory_write_failure_is_visible_in_diagnostics_without_blocking_turn() -> Result<()> {
    let service = zen_agent_app::build_memory_write_failing_test_service().await?;
    let started = service.start_session().await?;

    let submitted = service
        .submit_prompt(started.session_id.clone(), "remember this after final answer".to_owned())
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "COMPLETED");
    let diagnostics = service.inspect_session(started.session_id, 0, 20).await?;
    assert!(diagnostics.memory_write_state.as_deref() == Some("DEGRADED"));
}
```

If there is no automatic memory write path yet, implement this as an explicit helper path first: add a service method used only by tests or a prompt convention such as `memory:session <content>` that attempts a session memory write after turn completion. Keep it minimal; M3 is not a memory extraction project.

**Step 5: Implement minimal memory write state tracking**

Use runtime diagnostics/events rather than adding a new memory provider:

- Add a stable diagnostic field for latest memory write state.
- On memory write failure, keep task completed and record degraded state.
- Do not block assistant response.

**Step 6: Run focused app tests**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/memory_context_smoke.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: degrade m3 memory failures in runtime"
```

## Task 6: Add M3 Diagnostics Snapshot And gRPC Surface

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write failing app diagnostics test**

Extend `diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_reports_m3_context_memory_compression_recovery_state() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    service
        .remember_user_memory("preference".to_owned(), "Prefer explicit recovery notes.".to_owned())
        .await?;
    for turn in 0..6 {
        service.submit_prompt(started.session_id.clone(), format!("turn-{turn}")).await?;
    }

    let snapshot = service.inspect_session(started.session_id, 0, 32).await?;

    assert_eq!(snapshot.latest_context_pressure_state.as_deref(), Some("OK"));
    assert!(snapshot.latest_context_used_units.unwrap_or_default() > 0);
    assert_eq!(snapshot.memory_recall_state.as_deref(), Some("OK"));
    assert!(snapshot.memory_recall_count.unwrap_or_default() >= 1);
    assert_eq!(snapshot.recovery_projection_state.as_deref(), Some("REBUILT"));
    assert!(snapshot.latest_compression_summary.as_deref().unwrap_or("").contains("threshold_exceeded"));
}
```

**Step 2: Run app diagnostics test to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_reports_m3_context_memory_compression_recovery_state -- --exact
```

Expected: FAIL because `SessionDiagnosticsSnapshot` lacks M3 fields.

**Step 3: Extend app diagnostics snapshot**

Add fields to `SessionDiagnosticsSnapshot`:

```rust
pub latest_context_pressure_state: Option<String>,
pub latest_context_used_units: Option<u32>,
pub latest_context_max_units: Option<u32>,
pub memory_recall_state: Option<String>,
pub memory_recall_count: Option<u32>,
pub memory_write_state: Option<String>,
pub recovery_projection_state: Option<String>,
pub latest_compression_summary: Option<String>,
```

Populate these by parsing recent runtime events and latest projection. Prefer derived diagnostics from persisted runtime facts over in-memory state.

**Step 4: Write failing proto smoke test**

In `crates/zen-agent-proto/tests/proto_smoke.rs`, extend diagnostics contract test:

```rust
fn proto_exposes_m3_context_memory_recovery_diagnostics_contract() {
    let reply = GetSessionDiagnosticsReply {
        latest_context_pressure_state: "OK".to_owned(),
        latest_context_used_units: 42,
        latest_context_max_units: 8000,
        memory_recall_state: "OK".to_owned(),
        memory_recall_count: 2,
        memory_write_state: "OK".to_owned(),
        recovery_projection_state: "REBUILT".to_owned(),
        latest_compression_summary: "threshold_exceeded through=17".to_owned(),
        ..Default::default()
    };

    assert_eq!(reply.recovery_projection_state, "REBUILT");
}
```

**Step 5: Update proto and regenerate generated code**

In `control_plane.proto`, add fields to `GetSessionDiagnosticsReply`. Use high tag numbers after existing fields to avoid collisions.

Run the repository's existing build/test command that regenerates prost output. If generated code is committed in this repo, run the normal codegen path used by earlier proto changes.

**Step 6: Map app diagnostics to gRPC reply**

In `bins/zen-agent-service/src/grpc.rs`, map new app snapshot fields into `GetSessionDiagnosticsReply`.

**Step 7: Write failing gRPC smoke test**

In `bins/zen-agent-service/tests/grpc_smoke.rs`, add or extend diagnostics test to assert:

```rust
assert_eq!(reply.memory_recall_state, "OK");
assert!(!reply.latest_context_pressure_state.is_empty());
assert!(!reply.recovery_projection_state.is_empty());
```

**Step 8: Run diagnostics/proto/service tests**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto proto_smoke -q
cargo test -p zen-agent-service grpc_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose m3 recovery diagnostics"
```

## Task 7: Wire CLI/TUI Diagnostics Presentation Without New Runtime Ownership

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing CLI formatting test**

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add:

```rust
#[test]
fn cli_status_formats_m3_context_memory_recovery_diagnostics() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_context_pressure_state: Some("WARN".to_owned()),
        latest_context_used_units: Some(7200),
        latest_context_max_units: Some(8000),
        memory_recall_state: Some("OK".to_owned()),
        memory_recall_count: Some(3),
        memory_write_state: Some("DEGRADED".to_owned()),
        recovery_projection_state: Some("PERSISTED".to_owned()),
        latest_compression_summary: Some("threshold_exceeded through=17".to_owned()),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);

    assert!(rendered.contains("context: WARN 7200/8000"));
    assert!(rendered.contains("memory recall: OK 3"));
    assert!(rendered.contains("memory write: DEGRADED"));
    assert!(rendered.contains("recovery: PERSISTED"));
}
```

**Step 2: Run CLI test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke cli_status_formats_m3_context_memory_recovery_diagnostics -- --exact
```

Expected: FAIL because client snapshot/formatter lacks M3 fields.

**Step 3: Extend CLI diagnostics snapshot and formatter**

Map new proto fields in `bins/zen-agent-cli/src/client.rs` and render them in `bins/zen-agent-cli/src/lib.rs`. Keep output read-only; do not add SQLite or recovery commands.

**Step 4: Write failing TUI render test**

In `bins/zen-agent-tui/tests/tui_smoke.rs`, extend the chat/control surface render test:

```rust
state.latest_context_signal = Some("WARN 7200/8000".to_owned());
state.latest_memory_signal = Some("recall OK 3 | write DEGRADED".to_owned());
state.latest_recovery_signal = Some("PERSISTED threshold_exceeded through=17".to_owned());
let rendered = render_chat_workflow_snapshot_for_test(&snapshot, &state);
assert!(rendered.contains("memory"));
assert!(rendered.contains("recovery"));
```

**Step 5: Extend TUI client/state/rendering**

Add M3 diagnostic strings to the existing TUI chat state reducer. Keep it a projection of service diagnostics/events.

**Step 6: Run CLI/TUI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: render m3 diagnostics in thin clients"
```

## Task 8: M3 Acceptance Closure And Milestone Backlinks

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Modify: `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`
- Test: existing cargo tests listed below

**Step 1: Verify M3 acceptance commands**

Run:

```bash
cargo test -p zen-agent-domain memory_domain_smoke -q
cargo test -p zen-agent-app memory_context_smoke -q
cargo test -p zen-agent-app compression_recovery_smoke -q
cargo test -p zen-agent-app diagnostics_runtime_smoke -q
cargo test -p zen-agent-adapters sqlite_context_projection_smoke -q
```

Expected: PASS.

**Step 2: Run integration guard tests touched by gRPC/client surface**

Run:

```bash
cargo test -p zen-agent-proto proto_smoke -q
cargo test -p zen-agent-service grpc_smoke -q
cargo test -p zen-agent-cli cli_streaming_chat_smoke -q
cargo test -p zen-agent-tui tui_streaming_render_smoke -q
```

Expected: PASS.

**Step 3: Update milestone backlinks**

Ensure `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md` under `V0.3-M3` contains:

```markdown
**实施计划：**

- `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`
```

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md
git commit -m "docs: plan v0.3 m3 recovery hardening"
```

## Acceptance Criteria

- `ContextSignalEmitted` no longer uses placeholder `0/0` accounting for normal prompt turns.
- Prompt assembly can explain memory count, skill count, projection source, projection range, and replay event count.
- Compression projection metadata persists through SQLite reopen.
- Resume after reopen can rebuild prompts from persisted projection plus replay tail, memory, and skill context.
- Memory recall/write failure does not fail the current turn, but diagnostics expose degraded state.
- gRPC diagnostics expose latest context pressure, memory recall/write state, recovery projection state, and compression summary.
- CLI/TUI render M3 diagnostics as thin-client projections only.

## Full M3 Verification

Run:

```bash
cargo test -p zen-agent-domain memory_domain_smoke -q
cargo test -p zen-agent-app memory_context_smoke -q
cargo test -p zen-agent-app compression_recovery_smoke -q
cargo test -p zen-agent-app diagnostics_runtime_smoke -q
cargo test -p zen-agent-adapters sqlite_context_projection_smoke -q
cargo test -p zen-agent-proto proto_smoke -q
cargo test -p zen-agent-service grpc_smoke -q
cargo test -p zen-agent-cli cli_streaming_chat_smoke -q
cargo test -p zen-agent-tui tui_streaming_render_smoke -q
```

Plan complete and saved to `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`.
