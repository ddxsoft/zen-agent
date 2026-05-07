# V0.3.2-M2 Provider Model Metadata Consistency Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make provider/model labels, capability state, unsupported reasons, and max context metadata consistent across runtime events, diagnostics, provider control RPCs, CLI output, and TUI rendering.

**Architecture:** Keep provider truth service-owned through the existing `GetProviderStatus` / `ListModels` / `SwitchModel` path. The service-owned `SwitchableChatModel` exposes one `ChatModelCapabilityMetadata` snapshot to app runtime; app diagnostics project that snapshot from persisted runtime events; CLI/TUI clients render the normalized fields received from gRPC without keeping local provider state.

**Tech Stack:** Rust workspace, `serde`, `tonic`/`prost`, existing `ChatModelPort::capability_metadata`, `ModelCallStartedPayload`, `ProviderStatusSnapshot`, `ModelDescriptor`, CLI/TUI thin clients, and provider/diagnostics smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- `docs/plans/v0.3/2026-05-07-v0-3-2-m1-capability-taxonomy-hardening-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`

## Current Code Baseline

- M1 has already added normalized capability taxonomy in `crates/zen-agent-core/src/local_profile.rs`, `bins/zen-agent-service/src/config.rs`, `crates/zen-agent-ports/src/chat_model.rs`, and `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`.
- `SwitchableChatModel` in `bins/zen-agent-service/src/grpc.rs` already returns `ChatModelCapabilityMetadata` from service-owned provider status and updates it on `SwitchModel`.
- `ModelCallStartedPayload` in `crates/zen-agent-domain/src/runtime_event.rs` still carries only `task_id`, `provider`, and `model`.
- `SessionDiagnosticsSnapshot` in `crates/zen-agent-app/src/session_runtime.rs` still exposes only `active_provider` and `active_model`, so diagnostics cannot prove that runtime metadata matches provider status.
- CLI/TUI client snapshots currently drop `streaming_state`, `tool_calls_state`, unsupported reasons, and normalized model descriptor fields even though proto carries them.

## M2 Scope

In scope:

- Persist normalized capability metadata in `ModelCallStarted` runtime events.
- Project latest provider/model capability metadata into app diagnostics and gRPC diagnostics.
- Keep `ModelCallStarted`, `GetProviderStatus`, `ListModels`, `SwitchModel`, CLI output, and TUI output aligned after model switching.
- Preserve legacy booleans for compatibility, but prefer normalized state/reason fields in operator-facing output.
- Lock synthesized model entries versus explicit profile entries with consistency tests.

Out of scope:

- No full provider router, fallback matrix, multi-provider orchestration, setup wizard, OAuth, or centralized credential flow.
- No CLI/TUI provider cache or local provider truth.
- No provider error normalization beyond surfacing existing unsupported-capability metadata; M3 owns error category/message hardening.
- No stricter config rejection for invalid model sets; M4 owns validation hardening.

## Task 1: Persist Capability Metadata In ModelCallStarted

**Files:**

- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Write the failing domain payload compatibility test**

Add to `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`:

```rust
#[test]
fn model_call_started_payload_carries_provider_metadata_snapshot() -> anyhow::Result<()> {
    let payload = zen_agent_domain::ModelCallStartedPayload {
        task_id: "task-1".to_owned(),
        provider: "stub".to_owned(),
        model: "stub-alt".to_owned(),
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        max_context_units: Some(4_000),
    };

    let encoded = serde_json::to_string(&payload)?;
    assert!(encoded.contains("\"tool_calls_state\":\"unsupported\""));
    assert!(encoded.contains("\"max_context_units\":4000"));

    let decoded: zen_agent_domain::ModelCallStartedPayload = serde_json::from_str(&encoded)?;
    assert_eq!(decoded.model, "stub-alt");
    assert_eq!(decoded.tool_calls_unsupported_reason.as_deref(), Some("model_unsupported"));
    Ok(())
}
```

**Step 2: Run the focused domain test and verify it fails**

Run:

```bash
cargo test -p zen-agent-domain model_call_started_payload_carries_provider_metadata_snapshot -q
```

Expected: FAIL because `ModelCallStartedPayload` does not expose normalized metadata fields yet.

**Step 3: Extend `ModelCallStartedPayload` with backward-compatible defaults**

In `crates/zen-agent-domain/src/runtime_event.rs`, change `ModelCallStartedPayload` to:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCallStartedPayload {
    pub task_id: String,
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub streaming_state: String,
    #[serde(default)]
    pub streaming_unsupported_reason: Option<String>,
    #[serde(default)]
    pub tool_calls_state: String,
    #[serde(default)]
    pub tool_calls_unsupported_reason: Option<String>,
    #[serde(default)]
    pub max_context_units: Option<u32>,
}
```

Rule: keep `provider` and `model` unchanged so older persisted events still deserialize. Empty `streaming_state` / `tool_calls_state` means "legacy event without M2 metadata".

**Step 4: Write the failing app runtime metadata test**

In `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`, extend `MetadataTestModel`:

```rust
use zen_agent_ports::ChatModelCapabilityMetadata;

#[derive(Debug, Clone)]
struct MetadataTestModel {
    provider: String,
    model: String,
    supports_tools: bool,
    streaming_state: String,
    tool_calls_state: String,
    tool_calls_unsupported_reason: Option<String>,
    max_context_units: Option<u32>,
    calls: Arc<AtomicUsize>,
}
```

Add this override:

```rust
fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
    ChatModelCapabilityMetadata {
        provider: self.provider.clone(),
        model: self.model.clone(),
        streaming_state: self.streaming_state.clone(),
        streaming_unsupported_reason: None,
        tool_calls_state: self.tool_calls_state.clone(),
        tool_calls_unsupported_reason: self.tool_calls_unsupported_reason.clone(),
        max_context_units: self.max_context_units,
    }
}
```

Update existing `MetadataTestModel` struct literals. For the supports-tools test model use:

```rust
streaming_state: "supported".to_owned(),
tool_calls_state: "supported".to_owned(),
tool_calls_unsupported_reason: None,
max_context_units: Some(4096),
```

For the unsupported-tools test model use:

```rust
streaming_state: "supported".to_owned(),
tool_calls_state: "unsupported".to_owned(),
tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
max_context_units: Some(4096),
```

Then strengthen `diagnostics_surface_active_provider_and_model_from_chat_model_metadata` runtime event assertions:

```rust
assert_eq!(snapshot.active_provider.as_deref(), Some("test-provider"));
assert_eq!(snapshot.active_model.as_deref(), Some("test-model"));
assert!(snapshot.runtime_events.iter().any(|event| {
    event.event_kind == "ModelCallStarted"
        && event.payload_json.contains("\"provider\":\"test-provider\"")
        && event.payload_json.contains("\"model\":\"test-model\"")
        && event.payload_json.contains("\"tool_calls_state\":\"supported\"")
        && event.payload_json.contains("\"max_context_units\":4096")
}));
```

**Step 5: Run the focused app test and verify it fails**

Run:

```bash
cargo test -p zen-agent-app diagnostics_surface_active_provider_and_model_from_chat_model_metadata -q
```

Expected: FAIL because `ModelCallStarted` is not using `capability_metadata()`.

**Step 6: Emit runtime events from `ChatModelCapabilityMetadata`**

In `crates/zen-agent-app/src/session_runtime.rs`, in `execute_model_turn_loop`, replace separate `provider_label()` / `model_label()` reads with one snapshot:

```rust
let metadata = self.chat_model.capability_metadata();
let provider = metadata.provider.clone();
let model = metadata.model.clone();
```

When appending `RuntimeEventKind::ModelCallStarted`, serialize:

```rust
ModelCallStartedPayload {
    task_id: task_id.0.to_string(),
    provider: provider.clone(),
    model: model.clone(),
    streaming_state: metadata.streaming_state.clone(),
    streaming_unsupported_reason: metadata.streaming_unsupported_reason.clone(),
    tool_calls_state: metadata.tool_calls_state.clone(),
    tool_calls_unsupported_reason: metadata.tool_calls_unsupported_reason.clone(),
    max_context_units: metadata.max_context_units,
}
```

Rule: for unsupported tool capability checks, continue to use `self.chat_model.supports_tools()` for behavior in M2. Do not introduce new rejection semantics here.

**Step 7: Run focused tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: persist provider metadata on model call events"
```

## Task 2: Project Provider Metadata Into App And gRPC Diagnostics

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`

**Step 1: Write the failing proto diagnostics test**

Add to `crates/zen-agent-proto/tests/proto_smoke.rs`:

```rust
#[test]
fn diagnostics_reply_carries_active_provider_metadata() {
    let reply = GetSessionDiagnosticsReply {
        active_provider: "stub".to_owned(),
        active_model: "stub-alt".to_owned(),
        active_streaming_state: "supported".to_owned(),
        active_tool_calls_state: "unsupported".to_owned(),
        active_tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        active_max_context_units: Some(4_000),
        ..Default::default()
    };

    assert_eq!(reply.active_tool_calls_state, "unsupported");
    assert_eq!(
        reply.active_tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
}
```

**Step 2: Run the proto test and verify it fails**

Run:

```bash
cargo test -p zen-agent-proto diagnostics_reply_carries_active_provider_metadata -q
```

Expected: FAIL because diagnostics proto fields do not exist.

**Step 3: Extend app diagnostics snapshot**

In `crates/zen-agent-app/src/session_runtime.rs`, extend `SessionDiagnosticsSnapshot`:

```rust
pub active_streaming_state: Option<String>,
pub active_streaming_unsupported_reason: Option<String>,
pub active_tool_calls_state: Option<String>,
pub active_tool_calls_unsupported_reason: Option<String>,
pub active_max_context_units: Option<u32>,
```

Populate these in `inspect_session` from the latest `ModelCallStartedPayload`:

```rust
let latest_model_metadata = latest_model_call_started_payload(&all_runtime_events);
active_provider: latest_model_metadata.as_ref().map(|payload| payload.provider.clone()),
active_model: latest_model_metadata.as_ref().map(|payload| payload.model.clone()),
active_streaming_state: latest_model_metadata
    .as_ref()
    .and_then(|payload| non_empty_string(payload.streaming_state.clone())),
active_streaming_unsupported_reason: latest_model_metadata
    .as_ref()
    .and_then(|payload| payload.streaming_unsupported_reason.clone()),
active_tool_calls_state: latest_model_metadata
    .as_ref()
    .and_then(|payload| non_empty_string(payload.tool_calls_state.clone())),
active_tool_calls_unsupported_reason: latest_model_metadata
    .as_ref()
    .and_then(|payload| payload.tool_calls_unsupported_reason.clone()),
active_max_context_units: latest_model_metadata
    .as_ref()
    .and_then(|payload| payload.max_context_units),
```

Add helper near other projection helpers:

```rust
fn non_empty_string(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}
```

Avoid parsing the same latest event repeatedly; bind `latest_model_metadata` once before constructing `SessionDiagnosticsSnapshot`.

Then strengthen `diagnostics_surface_active_provider_and_model_from_chat_model_metadata`:

```rust
assert_eq!(snapshot.active_tool_calls_state.as_deref(), Some("supported"));
assert_eq!(snapshot.active_streaming_state.as_deref(), Some("supported"));
assert_eq!(snapshot.active_max_context_units, Some(4096));
```

Strengthen `diagnostics_classify_unsupported_provider_capability_before_model_call`:

```rust
assert_eq!(snapshot.active_model.as_deref(), Some("tool-less-model"));
assert_eq!(snapshot.active_tool_calls_state.as_deref(), Some("unsupported"));
assert_eq!(
    snapshot.active_tool_calls_unsupported_reason.as_deref(),
    Some("model_unsupported")
);
```

**Step 4: Extend diagnostics proto fields**

In `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`, append to `GetSessionDiagnosticsReply` without renumbering existing fields:

```proto
string active_streaming_state = 26;
optional string active_streaming_unsupported_reason = 27;
string active_tool_calls_state = 28;
optional string active_tool_calls_unsupported_reason = 29;
optional uint32 active_max_context_units = 30;
```

**Step 5: Map diagnostics fields in service gRPC**

In `bins/zen-agent-service/src/grpc.rs`, when building `GetSessionDiagnosticsReply`, add:

```rust
active_streaming_state: snapshot.active_streaming_state.unwrap_or_default(),
active_streaming_unsupported_reason: snapshot.active_streaming_unsupported_reason,
active_tool_calls_state: snapshot.active_tool_calls_state.unwrap_or_default(),
active_tool_calls_unsupported_reason: snapshot.active_tool_calls_unsupported_reason,
active_max_context_units: snapshot.active_max_context_units,
```

**Step 6: Run focused tests**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs
git commit -m "feat: project active provider metadata in diagnostics"
```

## Task 3: Lock SwitchModel Metadata Consistency Across Status, Models, Events, And Diagnostics

**Files:**

- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs` only if the test exposes a bug
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`

**Step 1: Strengthen provider profile switch test**

In `bins/zen-agent-service/tests/provider_profile_smoke.rs`, in `provider_control_reports_and_switches_service_owned_model`, after `let list = ...`, add:

```rust
let alt = list
    .models
    .iter()
    .find(|model| model.model == "stub-alt")
    .expect("stub-alt model");
assert_eq!(alt.max_context_units, Some(4_000));
assert!(!alt.supports_tools);
assert_eq!(alt.tool_calls_state, "unsupported");
assert_eq!(
    alt.tool_calls_unsupported_reason.as_deref(),
    Some("model_unsupported")
);
assert_eq!(alt.streaming_state, "supported");
```

Strengthen the switched status assertions:

```rust
assert_eq!(status.streaming_state, "supported");
assert_eq!(status.max_context_units, Some(4_000));
```

**Step 2: Strengthen switched runtime event test**

In `switched_model_is_reflected_in_model_call_started_event`, replace the current event assertion with:

```rust
assert_eq!(inspected.active_model, "stub-alt");
assert_eq!(inspected.active_tool_calls_state, "unsupported");
assert_eq!(
    inspected.active_tool_calls_unsupported_reason.as_deref(),
    Some("model_unsupported")
);
assert_eq!(inspected.active_max_context_units, Some(4_000));
assert!(inspected.runtime_events.iter().any(|event| {
    event.event_type == "ModelCallStarted"
        && event.payload_json.contains("\"model\":\"stub-alt\"")
        && event.payload_json.contains("\"tool_calls_state\":\"unsupported\"")
        && event.payload_json.contains("\"tool_calls_unsupported_reason\":\"model_unsupported\"")
        && event.payload_json.contains("\"max_context_units\":4000")
}));
```

**Step 3: Run the focused provider test and verify failure if mappings are incomplete**

Run:

```bash
cargo test -p zen-agent-service --test provider_profile_smoke -q
```

Expected: PASS after Tasks 1-2. If it fails, fix only the service-owned status, model descriptor, or diagnostics mapping that is inconsistent.

**Step 4: Commit**

```bash
git add bins/zen-agent-service/tests/provider_profile_smoke.rs bins/zen-agent-service/src/grpc.rs
git commit -m "test: lock switched provider metadata consistency"
```

## Task 4: Preserve Normalized Provider Metadata In CLI Client And Output

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI formatter tests**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[test]
fn cli_formats_provider_status_with_normalized_capability_metadata() {
    let rendered = zen_agent_cli::format_provider_status(&zen_agent_cli::client::ProviderStatusSnapshot {
        provider: "stub".to_owned(),
        active_model: "stub-alt".to_owned(),
        base_url: None,
        api_key_env: None,
        timeout_secs: 30,
        streaming: true,
        tool_calls: false,
        max_context_units: Some(4_000),
        unsupported_feature_reason: None,
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
    });

    assert!(rendered.contains("streaming_state: supported"));
    assert!(rendered.contains("tool_calls_state: unsupported"));
    assert!(rendered.contains("tool_calls_unsupported_reason: model_unsupported"));
}

#[test]
fn cli_formats_models_with_normalized_capability_metadata() {
    let rendered = zen_agent_cli::format_models(&[zen_agent_cli::client::ModelDescriptorSnapshot {
        model: "stub-alt".to_owned(),
        display_name: "Stub Alt".to_owned(),
        max_context_units: Some(4_000),
        supports_tools: false,
        supports_streaming: true,
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
    }]);

    assert!(rendered.contains("tool_calls_state: unsupported"));
    assert!(rendered.contains("tool_calls_unsupported_reason: model_unsupported"));
}
```

**Step 2: Run the CLI formatter tests and verify they fail**

Run:

```bash
cargo test -p zen-agent-cli cli_formats_provider_status_with_normalized_capability_metadata -q
cargo test -p zen-agent-cli cli_formats_models_with_normalized_capability_metadata -q
```

Expected: FAIL because CLI snapshots and formatters do not expose M1 normalized fields.

**Step 3: Extend CLI client snapshots and mappings**

In `bins/zen-agent-cli/src/client.rs`, extend `ProviderStatusSnapshot`:

```rust
pub streaming_state: String,
pub streaming_unsupported_reason: Option<String>,
pub tool_calls_state: String,
pub tool_calls_unsupported_reason: Option<String>,
```

Extend `ModelDescriptorSnapshot` similarly:

```rust
pub streaming_state: String,
pub streaming_unsupported_reason: Option<String>,
pub tool_calls_state: String,
pub tool_calls_unsupported_reason: Option<String>,
```

Map these from proto in `map_provider_status_snapshot` and `map_model_descriptor_snapshot`.

**Step 4: Extend CLI diagnostics snapshot**

In `bins/zen-agent-cli/src/client.rs`, extend `SessionDiagnosticsSnapshot` and `empty_for_test()`:

```rust
pub active_streaming_state: Option<String>,
pub active_streaming_unsupported_reason: Option<String>,
pub active_tool_calls_state: Option<String>,
pub active_tool_calls_unsupported_reason: Option<String>,
pub active_max_context_units: Option<u32>,
```

Map from gRPC in `get_session_diagnostics`:

```rust
active_streaming_state: non_empty(reply.active_streaming_state),
active_streaming_unsupported_reason: reply.active_streaming_unsupported_reason,
active_tool_calls_state: non_empty(reply.active_tool_calls_state),
active_tool_calls_unsupported_reason: reply.active_tool_calls_unsupported_reason,
active_max_context_units: reply.active_max_context_units,
```

**Step 5: Render normalized fields**

In `bins/zen-agent-cli/src/lib.rs`, add to `format_provider_status`:

```rust
"streaming_state: {streaming_state}\n",
"streaming_unsupported_reason: {streaming_unsupported_reason}\n",
"tool_calls_state: {tool_calls_state}\n",
"tool_calls_unsupported_reason: {tool_calls_unsupported_reason}\n",
```

Add to `format_models`:

```rust
"streaming_state: {streaming_state}\n",
"streaming_unsupported_reason: {streaming_unsupported_reason}\n",
"tool_calls_state: {tool_calls_state}\n",
"tool_calls_unsupported_reason: {tool_calls_unsupported_reason}\n",
```

Add to `format_diagnostics` one compact line:

```rust
let active_capabilities = match (
    snapshot.active_streaming_state.as_deref(),
    snapshot.active_tool_calls_state.as_deref(),
    snapshot.active_max_context_units,
) {
    (Some(streaming), Some(tools), Some(max)) => format!("streaming={streaming} tool_calls={tools} max_context={max}"),
    (Some(streaming), Some(tools), None) => format!("streaming={streaming} tool_calls={tools}"),
    _ => String::new(),
};
lines.push(format!("active_capabilities: {active_capabilities}"));
```

**Step 6: Strengthen CLI integration test**

In `cli_model_switch_smoke`, after switch/status assertions, add:

```rust
assert!(switched.contains("tool_calls_state: unsupported"));
assert!(switched.contains("tool_calls_unsupported_reason: model_unsupported"));
assert!(status.contains("tool_calls_state: unsupported"));
```

In `write_provider_switch_profile`, ensure the `stub-alt` JSON entry contains:

```json
"tool_calls_unsupported_reason":"model_unsupported",
"streaming_unsupported_reason":null
```

**Step 7: Run CLI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: render provider metadata in cli"
```

## Task 5: Preserve Normalized Provider Metadata In TUI Client And Rendering

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI provider status rendering test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_renders_provider_status_with_normalized_capability_metadata() {
    let rendered = zen_agent_tui::ui::render_provider_status_for_test(
        &zen_agent_tui::client::ProviderStatusSnapshot {
            provider: "stub".to_owned(),
            active_model: "stub-alt".to_owned(),
            base_url: None,
            api_key_env: None,
            timeout_secs: 30,
            streaming: true,
            tool_calls: false,
            max_context_units: Some(4_000),
            unsupported_feature_reason: None,
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "unsupported".to_owned(),
            tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        },
    );

    assert!(rendered.contains("tool_calls_state"));
    assert!(rendered.contains("unsupported"));
    assert!(rendered.contains("model_unsupported"));
}
```

**Step 2: Run the TUI formatter test and verify it fails**

Run:

```bash
cargo test -p zen-agent-tui tui_renders_provider_status_with_normalized_capability_metadata -q
```

Expected: FAIL because TUI client/rendering drops normalized provider metadata.

**Step 3: Extend TUI provider status snapshot and mapping**

In `bins/zen-agent-tui/src/client.rs`, extend `ProviderStatusSnapshot`:

```rust
pub streaming_state: String,
pub streaming_unsupported_reason: Option<String>,
pub tool_calls_state: String,
pub tool_calls_unsupported_reason: Option<String>,
```

Map these in `map_provider_status_snapshot`.

**Step 4: Extend TUI diagnostics snapshot and chat workflow**

In `bins/zen-agent-tui/src/client.rs`, extend both `SessionDiagnosticsSnapshot` and `ChatWorkflowSnapshot`:

```rust
pub active_streaming_state: Option<String>,
pub active_streaming_unsupported_reason: Option<String>,
pub active_tool_calls_state: Option<String>,
pub active_tool_calls_unsupported_reason: Option<String>,
pub active_max_context_units: Option<u32>,
```

Update `empty_for_test()`, `fetch_session_diagnostics`, and `fetch_chat_workflow_snapshot` to preserve these fields from gRPC and diagnostics.

**Step 5: Render normalized fields**

In `bins/zen-agent-tui/src/ui.rs`, update `render_provider_status_for_test` body to include:

```rust
"streaming_state: {}\ntool_calls_state: {}\ntool_calls_unsupported_reason: {}"
```

Update `draw_chat_workflow` diagnostics panel `provider/model` line to include a compact capability summary:

```rust
"provider/model: {}/{} | streaming={} | tool_calls={} | max_context={}"
```

Use `snapshot.active_streaming_state.as_deref().unwrap_or("")`, `snapshot.active_tool_calls_state.as_deref().unwrap_or("")`, and `snapshot.active_max_context_units.map(|v| v.to_string()).unwrap_or_default()`.

**Step 6: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: render provider metadata in tui"
```

## Task 6: Final M2 Verification And Roadmap Backlink

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- Test: commands below

**Step 1: Run required M2 acceptance evidence**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 2: Run M1 regression evidence**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-ports --test chat_model_port_smoke -q
```

Expected: PASS.

**Step 3: Update milestone implementation-plan backlink**

Under `V0.3.2-M2` in `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`, add:

```markdown
**实施计划：**

- [2026-05-07-v0-3-2-m2-provider-model-metadata-consistency-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-07-v0-3-2-m2-provider-model-metadata-consistency-implementation-plan.md)
```

Do not mark M2 complete until the acceptance commands have passed during implementation.

**Step 4: Optional provider-adjacent smoke**

Run if time allows:

```bash
cargo test -p zen-agent-service --test openai_compatible_service_smoke -q
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
```

Expected: PASS. If unrelated failures appear, record the exact failing test and do not broaden M2 scope.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
git commit -m "docs: link v0.3.2 m2 metadata consistency plan"
```

## Acceptance Criteria

- `ModelCallStarted` runtime events carry provider, active model, streaming state/reason, tool call state/reason, and max context from one `ChatModelCapabilityMetadata` snapshot.
- App diagnostics expose the latest active provider/model capability metadata from persisted runtime events.
- gRPC diagnostics preserve the same normalized metadata without requiring CLI/TUI to query or cache provider state separately.
- `GetProviderStatus`, `ListModels`, `SwitchModel`, `ModelCallStarted`, diagnostics, CLI formatting, and TUI rendering agree after switching from an explicit profile entry to another explicit profile entry.
- Synthesized model entries remain inherited provider defaults; explicit model entries keep their explicit model-level override semantics.
- Required M2 evidence passes:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```
