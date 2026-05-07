# V0.3.2-M1 Capability Taxonomy Hardening Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Make provider and model capabilities use a stable taxonomy for streaming, tool calls, max context, and unsupported reasons while preserving the existing minimal provider/profile/model switching surface.

**Architecture:** Keep provider truth service-owned and continue using the existing `GetProviderStatus` / `ListModels` / `SwitchModel` path. `zen-agent-core` owns profile schema and compatibility with current `.zen-agent/service.json`; `zen-agent-service` resolves inherited provider/model capability state; `zen-agent-ports` exposes runtime capability metadata to app code; `zen-agent-proto` carries the normalized taxonomy without introducing a provider router.

**Tech Stack:** Rust workspace, `serde`, `tonic`/`prost`, existing `ChatModelProfileConfig`, `ResolvedProviderStatus`, `ChatModelPort`, and provider control smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md`

## Current Code Baseline

- `crates/zen-agent-core/src/local_profile.rs` currently stores provider capabilities as `streaming: bool`, `tool_calls: bool`, `max_context_units: Option<u32>`, and one `unsupported_feature_reason`.
- `ModelProfileEntry` currently stores `supports_tools`, `supports_streaming`, and optional `max_context_units`, but does not carry per-capability unsupported reasons.
- `bins/zen-agent-service/src/config.rs` already resolves provider status and appends synthesized active model entries.
- `crates/zen-agent-ports/src/chat_model.rs` already exposes `supports_tools()` and `max_context_units()`, but not streaming support or normalized capability snapshots.
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` already exposes `ProviderStatusSnapshot` and `ModelDescriptor`, but only with booleans and one provider-level unsupported reason.

## M1 Scope

In scope:

- Stable capability names: `streaming`, `tool_calls`, `max_context`.
- Stable support states: `supported`, `unsupported`, `unknown`.
- Stable unsupported reason categories: `provider_unsupported`, `model_unsupported`, `not_configured`, `unknown`.
- Provider-level defaults with model-level overrides.
- Backward compatibility with existing boolean profile fields.
- Provider status and model list proto fields that can carry the normalized taxonomy.

Out of scope:

- No full provider router, fallback matrix, setup wizard, OAuth, or centralized credential flow.
- No CLI/TUI provider state cache.
- No provider error normalization beyond unsupported capability vocabulary; M3 owns runtime error normalization.
- No config rejection hardening beyond basic taxonomy shape; M4 owns deeper validation.

## Task 1: Add Core Capability Taxonomy And Backward-Compatible Profile Shape

**Files:**

- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/src/lib.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Test: `crates/zen-agent-core/tests/local_profile_smoke.rs`

**Step 1: Write failing taxonomy vocabulary test**

Add to `crates/zen-agent-core/tests/local_profile_smoke.rs`:

```rust
#[test]
fn capability_taxonomy_exposes_stable_operator_names() {
    assert_eq!(zen_agent_core::CapabilityName::Streaming.as_str(), "streaming");
    assert_eq!(zen_agent_core::CapabilityName::ToolCalls.as_str(), "tool_calls");
    assert_eq!(zen_agent_core::CapabilityName::MaxContext.as_str(), "max_context");
    assert_eq!(zen_agent_core::CapabilitySupportState::Supported.as_str(), "supported");
    assert_eq!(zen_agent_core::CapabilitySupportState::Unsupported.as_str(), "unsupported");
    assert_eq!(zen_agent_core::CapabilitySupportState::Unknown.as_str(), "unknown");
    assert_eq!(
        zen_agent_core::UnsupportedCapabilityReason::ProviderUnsupported.as_str(),
        "provider_unsupported"
    );
    assert_eq!(
        zen_agent_core::UnsupportedCapabilityReason::ModelUnsupported.as_str(),
        "model_unsupported"
    );
    assert_eq!(
        zen_agent_core::UnsupportedCapabilityReason::NotConfigured.as_str(),
        "not_configured"
    );
    assert_eq!(
        zen_agent_core::UnsupportedCapabilityReason::Unknown.as_str(),
        "unknown"
    );
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-core capability_taxonomy_exposes_stable_operator_names -q
```

Expected: FAIL because the taxonomy types do not exist.

**Step 3: Add taxonomy enums and profile capability support struct**

In `crates/zen-agent-core/src/local_profile.rs`, add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityName {
    Streaming,
    ToolCalls,
    MaxContext,
}

impl CapabilityName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::ToolCalls => "tool_calls",
            Self::MaxContext => "max_context",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySupportState {
    Supported,
    Unsupported,
    Unknown,
}

impl CapabilitySupportState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsupportedCapabilityReason {
    ProviderUnsupported,
    ModelUnsupported,
    NotConfigured,
    Unknown,
}

impl UnsupportedCapabilityReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderUnsupported => "provider_unsupported",
            Self::ModelUnsupported => "model_unsupported",
            Self::NotConfigured => "not_configured",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySupportProfileConfig {
    pub supported: Option<bool>,
    pub unsupported_reason: Option<String>,
}
```

Keep the existing `ProviderCapabilityProfileConfig.streaming: bool`, `tool_calls: bool`, and `unsupported_feature_reason` fields for M1 compatibility. Do not break existing service profiles.

**Step 4: Add model-level optional unsupported reasons**

Extend `ModelProfileEntry` with backward-compatible defaults:

```rust
#[serde(default)]
pub tool_calls_unsupported_reason: Option<String>,
#[serde(default)]
pub streaming_unsupported_reason: Option<String>,
```

Rule: existing `supports_tools` / `supports_streaming` remain the compatibility booleans; the new reason fields explain unsupported states when those booleans are false.

**Step 5: Update default profile bootstrap**

Keep the existing default stub booleans. Add the new model reason fields as `None` in the default `ModelProfileEntry`.

**Step 6: Re-export new core types**

In `crates/zen-agent-core/src/lib.rs`, re-export:

```rust
CapabilityName, CapabilitySupportProfileConfig, CapabilitySupportState,
UnsupportedCapabilityReason,
```

**Step 7: Add round-trip test for model unsupported reasons**

Add:

```rust
#[test]
fn service_profile_round_trips_model_level_capability_reasons() -> anyhow::Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        bind_address: "127.0.0.1:50051".to_owned(),
        database_url: None,
        workspace_root: None,
        background_scheduler: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "openai-compatible".to_owned(),
            base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
            model: Some("small-model".to_owned()),
            api_key_env: Some("OPENAI_API_KEY".to_owned()),
            timeout_secs: Some(30),
            capabilities: Some(zen_agent_core::ProviderCapabilityProfileConfig {
                streaming: true,
                tool_calls: true,
                max_context_units: Some(32_000),
                unsupported_feature_reason: None,
            }),
            models: vec![zen_agent_core::ModelProfileEntry {
                model: "small-model".to_owned(),
                display_name: "Small Model".to_owned(),
                max_context_units: Some(4_000),
                supports_tools: false,
                supports_streaming: true,
                tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
                streaming_unsupported_reason: None,
            }],
        },
    };

    let encoded = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&encoded)?;

    assert_eq!(
        decoded.chat_model.models[0].tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
    Ok(())
}
```

**Step 8: Run local profile tests**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/src/lib.rs crates/zen-agent-core/tests/local_profile_smoke.rs
git commit -m "feat: define provider capability taxonomy"
```

## Task 2: Resolve Provider And Model Capability Inheritance In Service Config

**Files:**

- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: Write failing inheritance test**

Add to `bins/zen-agent-service/tests/service_config_smoke.rs`:

```rust
#[test]
fn model_capabilities_override_provider_defaults_with_stable_reasons() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "workspace_root":null,
  "background_scheduler":null,
  "chat_model":{
    "provider":"openai-compatible",
    "base_url":"http://127.0.0.1:11434/v1",
    "model":"small-model",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities":{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":32000,
      "unsupported_feature_reason":null
    },
    "models":[
      {
        "model":"small-model",
        "display_name":"Small Model",
        "max_context_units":4000,
        "supports_tools":false,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":"model_unsupported",
        "streaming_unsupported_reason":null
      }
    ]
  }
}"#,
    )?;

    let config = zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let status = config.chat_model.provider_status();

    assert_eq!(status.active_model, "small-model");
    assert_eq!(status.max_context_units, Some(4_000));
    assert!(!status.tool_calls);
    assert_eq!(status.tool_calls_state, "unsupported");
    assert_eq!(status.tool_calls_unsupported_reason.as_deref(), Some("model_unsupported"));
    assert_eq!(status.streaming_state, "supported");
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-service model_capabilities_override_provider_defaults_with_stable_reasons -q
```

Expected: FAIL because `ResolvedProviderStatus` lacks normalized state/reason fields.

**Step 3: Extend resolved structs**

In `bins/zen-agent-service/src/config.rs`, add:

```rust
pub struct ResolvedCapabilitySupport {
    pub name: String,
    pub state: String,
    pub unsupported_reason: Option<String>,
}
```

Extend `ResolvedModelEntry`:

```rust
pub tool_calls_state: String,
pub tool_calls_unsupported_reason: Option<String>,
pub streaming_state: String,
pub streaming_unsupported_reason: Option<String>,
```

Extend `ResolvedProviderStatus`:

```rust
pub streaming_state: String,
pub streaming_unsupported_reason: Option<String>,
pub tool_calls_state: String,
pub tool_calls_unsupported_reason: Option<String>,
```

Keep existing `streaming`, `tool_calls`, and `unsupported_feature_reason` fields for compatibility with current callers and proto mapping.

**Step 4: Add service-local capability helpers**

Implement helpers in `config.rs`:

```rust
fn support_state(supported: bool) -> String {
    if supported {
        zen_agent_core::CapabilitySupportState::Supported.as_str().to_owned()
    } else {
        zen_agent_core::CapabilitySupportState::Unsupported.as_str().to_owned()
    }
}

fn default_unsupported_reason(reason: Option<String>, fallback: zen_agent_core::UnsupportedCapabilityReason) -> Option<String> {
    reason.or_else(|| Some(fallback.as_str().to_owned()))
}
```

For provider-level unsupported booleans, use `provider_unsupported` when no reason exists. For model-level unsupported booleans, use `model_unsupported` when no reason exists.

**Step 5: Apply inheritance rules**

Rules:

- Provider capabilities are defaults.
- Active model overrides provider `streaming`, `tool_calls`, and `max_context_units` when an active model entry exists.
- `ResolvedProviderStatus.streaming_state` and `tool_calls_state` must describe the active model path, not only the provider default.
- Synthesized active model entries inherit the provider defaults and use provider-level unsupported reasons.
- Explicit model entries can override unsupported reasons with `streaming_unsupported_reason` and `tool_calls_unsupported_reason`.
- The legacy `unsupported_feature_reason` remains a provider-level compatibility field and must not overwrite model-specific reasons.

**Step 6: Run service config tests**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-service/src/config.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: resolve provider model capability inheritance"
```

## Task 3: Expose Normalized Capabilities Through ChatModelPort

**Files:**

- Modify: `crates/zen-agent-ports/src/chat_model.rs`
- Modify: `crates/zen-agent-ports/tests/chat_model_port_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Test: `crates/zen-agent-ports/tests/chat_model_port_smoke.rs`

**Step 1: Write failing port metadata test**

Add to `crates/zen-agent-ports/tests/chat_model_port_smoke.rs`:

```rust
#[tokio::test]
async fn chat_model_port_exposes_normalized_capability_metadata() -> Result<()> {
    let model = NoopChatModel;
    let capabilities = model.capability_metadata();

    assert_eq!(capabilities.provider, "configured");
    assert_eq!(capabilities.model, "configured");
    assert_eq!(capabilities.streaming_state, "unknown");
    assert_eq!(capabilities.tool_calls_state, "supported");
    assert!(capabilities.max_context_units.is_none());
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-ports chat_model_port_exposes_normalized_capability_metadata -q
```

Expected: FAIL because `capability_metadata()` does not exist.

**Step 3: Add port capability snapshot**

In `crates/zen-agent-ports/src/chat_model.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatModelCapabilityMetadata {
    pub provider: String,
    pub model: String,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub max_context_units: Option<u32>,
}
```

Add a default trait method:

```rust
fn supports_streaming(&self) -> bool {
    false
}

fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
    ChatModelCapabilityMetadata {
        provider: self.provider_label(),
        model: self.model_label(),
        streaming_state: "unknown".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: if self.supports_tools() { "supported" } else { "unsupported" }.to_owned(),
        tool_calls_unsupported_reason: None,
        max_context_units: self.max_context_units(),
    }
}
```

**Step 4: Override metadata in `SwitchableChatModel`**

In `bins/zen-agent-service/src/grpc.rs`, implement:

```rust
fn supports_streaming(&self) -> bool { ... }
fn capability_metadata(&self) -> ChatModelCapabilityMetadata { ... }
```

Read from shared `ResolvedProviderStatus` so runtime metadata follows `SwitchModel`.

**Step 5: Run focused tests**

Run:

```bash
cargo test -p zen-agent-ports --test chat_model_port_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-ports/src/chat_model.rs crates/zen-agent-ports/tests/chat_model_port_smoke.rs bins/zen-agent-service/src/grpc.rs
git commit -m "feat: expose normalized chat model capabilities"
```

## Task 4: Extend Provider Control Proto With Capability Support Snapshots

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`

**Step 1: Write failing proto taxonomy test**

Add to `crates/zen-agent-proto/tests/proto_smoke.rs`:

```rust
#[test]
fn proto_exposes_v032_m1_capability_taxonomy_contract() {
    let status = ProviderStatusSnapshot {
        provider: "openai-compatible".to_owned(),
        active_model: "small-model".to_owned(),
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        max_context_units: Some(4_000),
        ..Default::default()
    };
    let model = ModelDescriptor {
        model: "small-model".to_owned(),
        display_name: "Small Model".to_owned(),
        supports_tools: false,
        supports_streaming: true,
        tool_calls_state: "unsupported".to_owned(),
        tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
        streaming_state: "supported".to_owned(),
        streaming_unsupported_reason: None,
        max_context_units: Some(4_000),
    };

    assert_eq!(status.tool_calls_state, "unsupported");
    assert_eq!(model.tool_calls_unsupported_reason.as_deref(), Some("model_unsupported"));
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-proto proto_exposes_v032_m1_capability_taxonomy_contract -q
```

Expected: FAIL because proto fields do not exist.

**Step 3: Add proto fields without removing old ones**

In `ProviderStatusSnapshot`, append fields:

```proto
string streaming_state = 10;
optional string streaming_unsupported_reason = 11;
string tool_calls_state = 12;
optional string tool_calls_unsupported_reason = 13;
```

In `ModelDescriptor`, append fields:

```proto
string streaming_state = 6;
optional string streaming_unsupported_reason = 7;
string tool_calls_state = 8;
optional string tool_calls_unsupported_reason = 9;
```

Do not renumber or remove existing fields.

**Step 4: Map service status and model descriptors**

Update `map_provider_status_snapshot` and `map_model_descriptor` in `bins/zen-agent-service/src/grpc.rs` to populate the new fields from `ResolvedProviderStatus` and `ResolvedModelEntry`.

**Step 5: Add service smoke assertion**

In `bins/zen-agent-service/tests/provider_profile_smoke.rs`, strengthen `provider_control_reports_and_switches_service_owned_model`:

```rust
let status = switched.status.expect("status");
assert_eq!(status.active_model, "stub-alt");
assert_eq!(status.tool_calls_state, "unsupported");
assert_eq!(
    status.tool_calls_unsupported_reason.as_deref(),
    Some("model_unsupported")
);
```

Update the test profile's `stub-alt` entry to include:

```json
"tool_calls_unsupported_reason":"model_unsupported",
"streaming_unsupported_reason":null
```

**Step 6: Run focused proto and service tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/provider_profile_smoke.rs
git commit -m "feat: expose provider capability taxonomy over grpc"
```

## Task 5: Lock Synthesized Model Entry Semantics For M1

**Files:**

- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Modify: `bins/zen-agent-service/src/config.rs` only if test exposes a bug
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: Write failing synthesized entry test**

Add:

```rust
#[test]
fn synthesized_active_model_inherits_provider_capability_taxonomy() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "workspace_root":null,
  "background_scheduler":null,
  "chat_model":{
    "provider":"openai-compatible",
    "base_url":"http://127.0.0.1:11434/v1",
    "model":"unlisted-active-model",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities":{
      "streaming":false,
      "tool_calls":false,
      "max_context_units":16000,
      "unsupported_feature_reason":"provider_unsupported"
    },
    "models":[]
  }
}"#,
    )?;

    let config = zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let status = config.chat_model.provider_status();

    assert_eq!(status.models.len(), 1);
    assert_eq!(status.models[0].model, "unlisted-active-model");
    assert_eq!(status.models[0].tool_calls_state, "unsupported");
    assert_eq!(
        status.models[0].tool_calls_unsupported_reason.as_deref(),
        Some("provider_unsupported")
    );
    assert_eq!(status.models[0].max_context_units, Some(16_000));
    Ok(())
}
```

**Step 2: Run test to verify failure or characterize current behavior**

Run:

```bash
cargo test -p zen-agent-service synthesized_active_model_inherits_provider_capability_taxonomy -q
```

Expected: FAIL until synthesized entries carry normalized state/reason fields.

**Step 3: Fix synthesized entry construction if needed**

Update `resolve_models_from_profile` so both empty-model and missing-active-model synthesized entries copy:

- provider `supports_tools` / `supports_streaming`
- provider-derived support states
- provider-derived unsupported reasons
- provider `max_context_units`

Do not reject missing active model in M1; M4 owns stricter validation.

**Step 4: Run service config smoke**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/src/config.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "test: lock synthesized model capability inheritance"
```

## Task 6: Final M1 Verification And Roadmap Backlink

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- Test: commands below

**Step 1: Run required M1 acceptance evidence**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: PASS.

**Step 2: Run supporting provider contract tests**

Run:

```bash
cargo test -p zen-agent-ports --test chat_model_port_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
```

Expected: PASS.

**Step 3: Update milestone implementation-plan backlink**

Under `V0.3.2-M1` in `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`, add:

```markdown
**实施计划：**

- [2026-05-07-v0-3-2-m1-capability-taxonomy-hardening-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-07-v0-3-2-m1-capability-taxonomy-hardening-implementation-plan.md)
```

Do not mark M1 complete until the acceptance commands have passed during implementation.

**Step 4: Optional full provider-adjacent smoke**

Run if time allows:

```bash
cargo test -p zen-agent-service --test openai_compatible_service_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS. If unrelated failures appear, record exact failing test and do not broaden M1 scope.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
git commit -m "docs: link v0.3.2 m1 capability taxonomy plan"
```

## Acceptance Criteria

- Core exposes stable capability taxonomy names and unsupported reason categories.
- Existing `.zen-agent/service.json` capability booleans remain readable.
- Model entries can express per-capability unsupported reasons.
- Service config resolves provider-level defaults and model-level overrides into normalized state/reason fields.
- Synthesized active model entries inherit provider capability state consistently.
- `ChatModelPort` exposes normalized capability metadata without breaking existing model implementations.
- Provider control proto carries normalized state/reason fields while preserving existing boolean fields.
- Required M1 evidence passes:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```
