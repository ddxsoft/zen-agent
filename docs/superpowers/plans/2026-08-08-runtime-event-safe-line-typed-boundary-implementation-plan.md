# Runtime Event Safe-Line Typed Boundary Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move AssistantDelta raw JSON parsing into `zen-agent-client`, restore the presentation dependency boundary, and resume the v0.18.1 E0 gate.

**Architecture:** `RuntimeEventSnapshot` exposes a typed `parse_assistant_delta` method and a closed error enum. `zen-agent-presentation` converts only that typed result into `ChatEventPayload`; CLI and TUI keep consuming the same shared classifier.

**Tech Stack:** Rust 2021, serde_json, Cargo workspace tests.

## Global Constraints

- Raw runtime-event payload parsing remains owned by `zen-agent-client`.
- `zen-agent-presentation` must not name or read `payload_json`.
- The presentation dependency-boundary test remains unchanged.
- Missing `stream_id` defaults to `turn-default`.
- Invalid JSON maps to `Malformed`; missing or non-string `delta_text` maps to `MissingField`.
- No Diagnostics behavior, protocol schema, or Legacy operator summary changes.
- Use `E:\taiyi-soft\zen-agent\target` as `CARGO_TARGET_DIR` for every Cargo command.
- Preserve all unrelated working-tree changes and stage only paths listed by this plan.

---

## File Structure

- Modify `crates/zen-agent-client/src/snapshots.rs`: typed AssistantDelta value, parse error, and parser method.
- Create `crates/zen-agent-client/tests/runtime_event_typed_payload_smoke.rs`: parser contract tests.
- Modify `crates/zen-agent-presentation/src/chat.rs`: map the typed client result without raw JSON access.

### Task 1: Typed AssistantDelta Client Contract

**Files:**

- Create: `crates/zen-agent-client/tests/runtime_event_typed_payload_smoke.rs`
- Modify: `crates/zen-agent-client/src/snapshots.rs`

**Interfaces:**

- Consumes: existing `RuntimeEventSnapshot` and client `serde_json` dependency.
- Produces: `AssistantDeltaSnapshot`, `RuntimeEventPayloadError`, and `RuntimeEventSnapshot::parse_assistant_delta(&self)`.

- [ ] **Step 1: Write the failing typed-payload tests**

Create `crates/zen-agent-client/tests/runtime_event_typed_payload_smoke.rs`:

```rust
use zen_agent_client::{
    AssistantDeltaSnapshot, RuntimeEventPayloadError, RuntimeEventSnapshot,
};

fn event(payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no: 7,
        event_type: "AssistantDelta".to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: "now".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

#[test]
fn parses_typed_assistant_delta() {
    assert_eq!(
        event(r#"{"stream_id":"turn-7","delta_text":"hello"}"#)
            .parse_assistant_delta(),
        Ok(AssistantDeltaSnapshot {
            stream_id: "turn-7".to_owned(),
            accumulated_text: "hello".to_owned(),
        })
    );
}

#[test]
fn defaults_missing_stream_id() {
    assert_eq!(
        event(r#"{"delta_text":"hello"}"#).parse_assistant_delta(),
        Ok(AssistantDeltaSnapshot {
            stream_id: "turn-default".to_owned(),
            accumulated_text: "hello".to_owned(),
        })
    );
}

#[test]
fn rejects_malformed_payload_without_exposing_content() {
    assert_eq!(
        event("not-json-secret").parse_assistant_delta(),
        Err(RuntimeEventPayloadError::Malformed)
    );
}

#[test]
fn rejects_missing_delta_text() {
    assert_eq!(
        event(r#"{"stream_id":"turn-7"}"#).parse_assistant_delta(),
        Err(RuntimeEventPayloadError::MissingField("delta_text"))
    );
}
```

- [ ] **Step 2: Run the test and verify RED**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-client --test runtime_event_typed_payload_smoke -q
```

Expected: compilation fails with unresolved imports/method because the typed interface does not exist; failure must not be a Cargo discovery or disk-space error.

- [ ] **Step 3: Implement the minimal typed parser**

In `crates/zen-agent-client/src/snapshots.rs`, immediately after `RuntimeEventSnapshot`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantDeltaSnapshot {
    pub stream_id: String,
    pub accumulated_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeEventPayloadError {
    Malformed,
    MissingField(&'static str),
}

impl RuntimeEventSnapshot {
    pub fn parse_assistant_delta(
        &self,
    ) -> Result<AssistantDeltaSnapshot, RuntimeEventPayloadError> {
        let value = serde_json::from_str::<serde_json::Value>(&self.payload_json)
            .map_err(|_| RuntimeEventPayloadError::Malformed)?;
        let accumulated_text = value
            .get("delta_text")
            .and_then(|text| text.as_str())
            .ok_or(RuntimeEventPayloadError::MissingField("delta_text"))?;
        let stream_id = value
            .get("stream_id")
            .and_then(|item| item.as_str())
            .unwrap_or("turn-default");
        Ok(AssistantDeltaSnapshot {
            stream_id: stream_id.to_owned(),
            accumulated_text: accumulated_text.to_owned(),
        })
    }
}
```

No `lib.rs` edit is required because `snapshots::*` is already publicly re-exported.

- [ ] **Step 4: Run the typed-payload tests and verify GREEN**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-client --test runtime_event_typed_payload_smoke -q
```

Expected: 4 passed, 0 failed.

### Task 2: Presentation Typed Mapping And Boundary Repair

**Files:**

- Modify: `crates/zen-agent-presentation/src/chat.rs`

**Interfaces:**

- Consumes: `RuntimeEventSnapshot::parse_assistant_delta()` and `RuntimeEventPayloadError` from Task 1.
- Produces: unchanged `classify_runtime_event_for_safe_line(&RuntimeEventSnapshot) -> Option<ChatEventInput>` behavior without raw payload access.

- [ ] **Step 1: Re-run the existing boundary test and verify RED**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-presentation --test dependency_boundary_smoke -q
```

Expected: 1 passed, 1 failed with `forbidden import/API payload_json in presentation src`.

- [ ] **Step 2: Replace raw parsing with typed-result mapping**

Extend the client snapshot import in `crates/zen-agent-presentation/src/chat.rs`:

```rust
use zen_agent_client::snapshots::{
    ChatWorkflowSnapshot, RuntimeEventPayloadError, RuntimeEventSnapshot,
    SessionTranscriptSnapshot,
};
```

Replace `classify_assistant_delta_line` with:

```rust
fn classify_assistant_delta_line(event: &RuntimeEventSnapshot) -> ChatEventInput {
    let payload = match event.parse_assistant_delta() {
        Ok(delta) => ChatEventPayload::AssistantDelta {
            stream_id: delta.stream_id,
            accumulated_text: delta.accumulated_text,
        },
        Err(RuntimeEventPayloadError::Malformed) => ChatEventPayload::Malformed {
            event_type: event.event_type.clone(),
        },
        Err(RuntimeEventPayloadError::MissingField(field)) => ChatEventPayload::MissingField {
            event_type: event.event_type.clone(),
            field,
        },
    };
    chat_event_input_from_snapshot(event, payload)
}
```

- [ ] **Step 3: Run focused repair tests and verify GREEN**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-client --test runtime_event_typed_payload_smoke -q
cargo test -p zen-agent-presentation --test dependency_boundary_smoke -q
cargo test -p zen-agent-presentation --test chat_projection_smoke -q
cargo test -p zen-agent-cli --test cli_presentation_parity_smoke -q
cargo test -p zen-agent-tui --test tui_presentation_parity_smoke -q
```

Expected: 4 + 2 + 5 + 9 + 9 tests passed; all commands exit 0.

- [ ] **Step 4: Run formatting and diff checks**

```powershell
cargo fmt -p zen-agent-client -p zen-agent-presentation -- --check
git diff --check -- crates/zen-agent-client/src/snapshots.rs crates/zen-agent-client/tests/runtime_event_typed_payload_smoke.rs crates/zen-agent-presentation/src/chat.rs
```

Expected: both commands exit 0.

- [ ] **Step 5: Commit the repair paths only**

```powershell
git add crates/zen-agent-client/src/snapshots.rs crates/zen-agent-client/tests/runtime_event_typed_payload_smoke.rs crates/zen-agent-presentation/src/chat.rs
git commit -m "fix(v0.18.0): restore typed presentation event boundary"
```

Before commit, `git diff --cached --name-only` must list exactly those three paths.

### Task 3: Resume External Gate E0.2

**Files:** None.

**Interfaces:**

- Consumes: Task 2 boundary repair.
- Produces: fresh E0.2 evidence required before v0.18.1 M1 Task 1.

- [ ] **Step 1: Run all nine E0.2 gates in order**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'

cargo test -p zen-agent-presentation --test chat_projection_smoke -q
cargo test -p zen-agent-presentation --test operator_projection_smoke -q
cargo test -p zen-agent-cli --test cli_presentation_parity_smoke -q
cargo test -p zen-agent-tui --test tui_presentation_parity_smoke -q
cargo test -p zen-agent-cli --test cli_contract_baseline -q
cargo test -p zen-agent-tui --test tui_contract_baseline -q
cargo test -p zen-agent-presentation --test dependency_boundary_smoke -q
cargo test -p zen-agent-client --test turn_correlation_smoke -q
cargo test -p zen-agent-tui --test dashboard_status_tasks_smoke -q
```

Expected: all nine commands exit 0 with non-zero test discovery. If any command fails, stop and report the exact gate; do not start v0.18.1 M1.

- [ ] **Step 2: Verify repair scope and hand back to the M1 plan**

```powershell
rg -n "payload_json" crates/zen-agent-presentation/src
git status --short
```

Expected: first command has no matches and exits 1. The status may contain pre-existing user changes, but no uncommitted changes remain in the three repair paths. Resume `docs/plans/v0.18.1/2026-08-08-zen-agent-v0.18.1-m1-tui-app-crate-terminal-lifecycle-implementation-plan.md` at Task 1.
