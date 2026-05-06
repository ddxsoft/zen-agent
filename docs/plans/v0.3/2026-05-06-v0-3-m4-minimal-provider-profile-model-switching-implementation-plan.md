# V0.3-M4 Minimal Provider Profile Model Switching Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Establish the minimal provider/profile/model switching contract so operators can inspect the active model path, switch configured models through the service, and diagnose provider capabilities/errors without introducing a full provider router.

**Architecture:** Keep `zen-agent-service` as the only owner of provider runtime configuration. CLI/TUI call gRPC control-plane methods and render service-owned provider status; they must not read or mutate `.zen-agent/service.json` directly for switching. Because `SessionRuntimeAppService` owns its `chat_model` by value, model switching must be wired through a shared `SwitchableChatModel` wrapper that is constructed once and then reused by both gRPC control-plane handlers and subsequent runtime calls. The implementation extends the existing stub/openai-compatible path with capability metadata, a service-owned mutable provider state, and diagnostics/event classification.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `prost`, `clap`, `ratatui`, `reqwest`, existing `ResolvedChatModelConfig`, existing `OpenAiCompatibleChatModel`, existing service gRPC server.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m1-streaming-runtime-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m2-interactive-tui-cli-local-console-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`

## Current Code Baseline

M4 starts from this actual code state:

- `crates/zen-agent-core/src/local_profile.rs` has `ChatModelProfileConfig { provider, base_url, model, api_key_env, timeout_secs }`.
- `bins/zen-agent-service/src/config.rs` resolves `stub` and `openai-compatible` through env/profile into `ResolvedChatModelConfig`.
- `bins/zen-agent-service/src/grpc.rs` wraps `StubChatModel` and `OpenAiCompatibleChatModel` in `ConfiguredChatModel`.
- `OpenAiCompatibleChatModel` already classifies provider errors as `provider auth`, `provider http`, `provider schema mismatch`, and `provider timeout`.
- M3 diagnostics already expose context/memory/recovery fields on `GetSessionDiagnosticsReply`.
- There is no provider capability type, no provider gRPC service, no `ListModels`, no `SwitchModel`, and `ModelCallStarted` still emits provider/model as `"configured"` inside `SessionRuntimeAppService`.

## M4 Scope

In scope:

- Extend local profile schema with explicit provider capability metadata.
- Define minimal provider capability contract: streaming, tool calls, max context units, unsupported feature reason.
- Add service-owned provider status and model list snapshots.
- Add gRPC `ProviderControl` with `GetProviderStatus`, `ListModels`, and `SwitchModel`.
- Switch only among configured local profile model entries; do not create a multi-provider router.
- Make app/runtime model calls use service-owned provider metadata for `ModelCallStarted`.
- Add classified provider error diagnostics/events for auth, timeout, HTTP, schema mismatch, and unsupported capability.
- Add CLI/TUI display and CLI switching commands as thin clients.

Out of scope:

- No OAuth.
- No provider setup wizard.
- No Vercel AI Gateway.
- No native Anthropic credential discovery.
- No fallback provider matrix.
- No remote provider registry.
- No client-side provider cache that can diverge from service state.

## Task 1: Extend Local Profile Provider Capability Schema

**Files:**

- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/src/lib.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Test: `crates/zen-agent-core/tests/local_profile_smoke.rs`

**Step 1: Write failing profile capability round-trip test**

Add to `crates/zen-agent-core/tests/local_profile_smoke.rs`:

```rust
#[test]
fn service_profile_round_trips_chat_model_capabilities_and_model_entries() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        bind_address: "127.0.0.1:50051".to_owned(),
        database_url: None,
        workspace_root: None,
        background_scheduler: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "openai-compatible".to_owned(),
            base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
            model: Some("qwen2.5-coder".to_owned()),
            api_key_env: Some("OPENAI_API_KEY".to_owned()),
            timeout_secs: Some(30),
            capabilities: Some(zen_agent_core::ProviderCapabilityProfileConfig {
                streaming: true,
                tool_calls: true,
                max_context_units: Some(32_000),
                unsupported_feature_reason: None,
            }),
            models: vec![
                zen_agent_core::ModelProfileEntry {
                    model: "qwen2.5-coder".to_owned(),
                    display_name: "Qwen Coder".to_owned(),
                    max_context_units: Some(32_000),
                    supports_tools: true,
                    supports_streaming: true,
                },
                zen_agent_core::ModelProfileEntry {
                    model: "llama3.2".to_owned(),
                    display_name: "Llama 3.2".to_owned(),
                    max_context_units: Some(8_000),
                    supports_tools: false,
                    supports_streaming: false,
                },
            ],
        },
    };

    let encoded = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&encoded)?;

    assert_eq!(
        decoded.chat_model.capabilities.as_ref().unwrap().max_context_units,
        Some(32_000)
    );
    assert_eq!(decoded.chat_model.models.len(), 2);
    assert_eq!(decoded.chat_model.models[1].model, "llama3.2");
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-core service_profile_round_trips_chat_model_capabilities_and_model_entries -q
```

Expected: FAIL because `ChatModelProfileConfig` lacks `capabilities` and `models`.

**Step 3: Add profile structs**

In `crates/zen-agent-core/src/local_profile.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilityProfileConfig {
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProfileEntry {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
}
```

Extend `ChatModelProfileConfig`:

```rust
#[serde(default)]
pub capabilities: Option<ProviderCapabilityProfileConfig>,
#[serde(default)]
pub models: Vec<ModelProfileEntry>,
```

**Step 4: Update default profile bootstrap**

When writing default `service.json`, set stub capability metadata and a single stub model entry:

```rust
capabilities: Some(ProviderCapabilityProfileConfig {
    streaming: true,
    tool_calls: true,
    max_context_units: Some(8_000),
    unsupported_feature_reason: None,
}),
models: vec![ModelProfileEntry {
    model: "stub".to_owned(),
    display_name: "Stub".to_owned(),
    max_context_units: Some(8_000),
    supports_tools: true,
    supports_streaming: true,
}],
```

**Step 5: Re-export new types**

In `crates/zen-agent-core/src/lib.rs`, re-export `ProviderCapabilityProfileConfig` and `ModelProfileEntry`.

**Step 6: Run local profile tests**

Run:

```bash
cargo test -p zen-agent-core local_profile_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/src/lib.rs crates/zen-agent-core/tests/local_profile_smoke.rs
git commit -m "feat: add provider capability profile schema"
```

## Task 2: Define Provider Runtime Contract In Service Config

**Files:**

- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: Write failing resolved capability test**

Add to `bins/zen-agent-service/tests/service_config_smoke.rs`:

```rust
#[test]
fn resolved_service_config_carries_provider_capabilities_and_model_entries() -> anyhow::Result<()> {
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
    "model":"qwen2.5-coder",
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
        "model":"qwen2.5-coder",
        "display_name":"Qwen Coder",
        "max_context_units":32000,
        "supports_tools":true,
        "supports_streaming":true
      }
    ]
  }
}"#,
    )?;

    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir),
    )?;

    let status = config.chat_model.provider_status();
    assert_eq!(status.provider, "openai-compatible");
    assert_eq!(status.active_model, "qwen2.5-coder");
    assert_eq!(status.max_context_units, Some(32_000));
    assert_eq!(status.models.len(), 1);
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-service resolved_service_config_carries_provider_capabilities_and_model_entries -q
```

Expected: FAIL because `ResolvedChatModelConfig` has no capability/model status projection.

**Step 3: Add resolved provider structs**

In `bins/zen-agent-service/src/config.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProviderCapability {
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModelEntry {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProviderStatus {
    pub provider: String,
    pub active_model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout_secs: u64,
    pub streaming: bool,
    pub tool_calls: bool,
    pub max_context_units: Option<u32>,
    pub unsupported_feature_reason: Option<String>,
    pub models: Vec<ResolvedModelEntry>,
}
```

Add `provider_status(&self) -> ResolvedProviderStatus` on `ResolvedChatModelConfig`.

**Step 4: Extend `ResolvedChatModelConfig` variants**

Update variants to carry capability/model metadata:

```rust
Stub {
    capabilities: ResolvedProviderCapability,
    models: Vec<ResolvedModelEntry>,
},
OpenAiCompatible {
    base_url: String,
    model: String,
    api_key_env: String,
    timeout_secs: u64,
    capabilities: ResolvedProviderCapability,
    models: Vec<ResolvedModelEntry>,
},
```

If this is too invasive for all call sites, add helper constructors:

```rust
ResolvedChatModelConfig::stub_default()
ResolvedChatModelConfig::openai_compatible(...)
```

Use the helper constructors in tests and service code.

**Step 5: Resolve defaults consistently**

Rules:

- Stub defaults: streaming `true`, tool calls `true`, max context `8000`.
- OpenAI-compatible defaults: streaming `false` for M4 unless profile opts in, tool calls `true`, max context from active model entry or capability or `8000`.
- If `models` is empty, synthesize one entry from active model.
- If active model is not in `models`, append a synthesized active model entry.

**Step 6: Run service config tests**

Run:

```bash
cargo test -p zen-agent-service service_config_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-service/src/config.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: resolve provider capability status"
```

## Task 3: Add Provider Control Proto And Service-Owned Runtime State

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`

**Step 1: Write failing proto smoke test**

Add to `crates/zen-agent-proto/tests/proto_smoke.rs`:

```rust
#[test]
fn proto_exposes_m4_provider_control_contract() {
    let status = ProviderStatusSnapshot {
        provider: "openai-compatible".to_owned(),
        active_model: "qwen2.5-coder".to_owned(),
        base_url: "http://127.0.0.1:11434/v1".to_owned(),
        api_key_env: "OPENAI_API_KEY".to_owned(),
        timeout_secs: 30,
        streaming: true,
        tool_calls: true,
        max_context_units: 32000,
        unsupported_feature_reason: String::new(),
    };
    let list = ListModelsReply {
        active_model: status.active_model.clone(),
        models: vec![ModelDescriptor {
            model: "qwen2.5-coder".to_owned(),
            display_name: "Qwen Coder".to_owned(),
            max_context_units: 32000,
            supports_tools: true,
            supports_streaming: true,
        }],
    };
    let switched = SwitchModelReply {
        status: Some(status),
        previous_model: "llama3.2".to_owned(),
    };

    assert_eq!(list.models[0].model, "qwen2.5-coder");
    assert_eq!(switched.previous_model, "llama3.2");
}
```

**Step 2: Run proto test to verify failure**

Run:

```bash
cargo test -p zen-agent-proto proto_exposes_m4_provider_control_contract -q
```

Expected: FAIL because provider messages and service do not exist.

**Step 3: Add proto messages and service**

In `control_plane.proto`, add:

```proto
message ProviderStatusSnapshot {
  string provider = 1;
  string active_model = 2;
  optional string base_url = 3;
  optional string api_key_env = 4;
  uint64 timeout_secs = 5;
  bool streaming = 6;
  bool tool_calls = 7;
  optional uint32 max_context_units = 8;
  optional string unsupported_feature_reason = 9;
}

message ModelDescriptor {
  string model = 1;
  string display_name = 2;
  optional uint32 max_context_units = 3;
  bool supports_tools = 4;
  bool supports_streaming = 5;
}

message GetProviderStatusRequest {}
message GetProviderStatusReply {
  ProviderStatusSnapshot status = 1;
}

message ListModelsRequest {}
message ListModelsReply {
  string active_model = 1;
  repeated ModelDescriptor models = 2;
}

message SwitchModelRequest {
  string model = 1;
}

message SwitchModelReply {
  ProviderStatusSnapshot status = 1;
  string previous_model = 2;
}

service ProviderControl {
  rpc GetProviderStatus(GetProviderStatusRequest) returns (GetProviderStatusReply);
  rpc ListModels(ListModelsRequest) returns (ListModelsReply);
  rpc SwitchModel(SwitchModelRequest) returns (SwitchModelReply);
}
```

Regenerate protobuf code using the repo's normal build/test path.

Proto rule for M4: preserve `Option` semantics across the service boundary. Do not flatten `None` into empty string or `0` for provider/model capability fields, because CLI/TUI must be able to distinguish "not configured/unknown" from an actual value.

**Step 4: Write failing provider service smoke test**

Create `bins/zen-agent-service/tests/provider_profile_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_proto::control::{
    provider_control_client::ProviderControlClient, GetProviderStatusRequest, ListModelsRequest,
    SwitchModelRequest,
};

#[tokio::test]
async fn provider_control_reports_and_switches_service_owned_model() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut client = ProviderControlClient::connect(endpoint).await?;

    let status = client
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status");
    assert_eq!(status.provider, "stub");
    assert_eq!(status.active_model, "stub");

    let list = client.list_models(ListModelsRequest {}).await?.into_inner();
    assert!(list.models.iter().any(|model| model.model == "stub-alt"));

    let switched = client
        .switch_model(SwitchModelRequest {
            model: "stub-alt".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(switched.previous_model, "stub");
    assert_eq!(switched.status.expect("status").active_model, "stub-alt");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Use the existing `grpc_smoke.rs` helper style to spawn a service with a profile containing two stub model entries.

**Step 5: Add shared switchable runtime model state**

In `bins/zen-agent-service/src/grpc.rs`, add a `SwitchableChatModel` stored inside `ControlPlaneGrpc` and passed into `SessionRuntimeAppService` during construction:

```rust
#[derive(Debug, Clone)]
pub struct SwitchableChatModel {
    inner: Arc<RwLock<ConfiguredChatModel>>,
    status: Arc<RwLock<ResolvedProviderStatus>>,
}
```

`ChatModelPort::complete` must read `inner` at call time. `provider_label()`, `model_label()`, `supports_tools()`, and `max_context_units()` must read `status` at call time. `ControlPlaneGrpc::new(...)` must build this wrapper once and inject the same wrapper into the app service so later `SwitchModel` calls affect subsequent `submit_prompt` executions. Do not keep a second independent provider state inside CLI/TUI or inside a separate gRPC-only struct.

**Step 6: Implement `ProviderControl`**

Implement:

- `get_provider_status`: return current status.
- `list_models`: return current status models.
- `switch_model`: validate requested model exists, build the new `ConfiguredChatModel` for that model entry, update `status.active_model` plus any model-derived capability fields, then atomically swap `inner`.

This wrapper path is required for M4. Do not try to rebuild `SessionRuntimeAppService` after startup; the app service already owns the chat model by value, so rebuilding only gRPC-local state would leave `submit_prompt` on the old model.

**Step 7: Add provider RPCs to service shell**

In `crates/zen-agent-app/src/service_shell.rs`, include:

- `GetProviderStatus`
- `ListModels`
- `SwitchModel`

Keep phase naming consistent with current repository convention unless the project has a v0.3 marker policy.

**Step 8: Run tests**

Run:

```bash
cargo test -p zen-agent-proto proto_smoke -q
cargo test -p zen-agent-app service_shell_smoke -q
cargo test -p zen-agent-service provider_profile_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/provider_profile_smoke.rs crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs
git commit -m "feat: add provider control plane"
```

## Task 4: Use Provider Metadata In Runtime Events And Diagnostics

**Files:**

- Modify: `crates/zen-agent-ports/src/chat_model.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`

**Step 1: Write failing runtime event test**

Add a service-level test to `provider_profile_smoke.rs`:

```rust
#[tokio::test]
async fn switched_model_is_reflected_in_model_call_started_event() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;
    provider
        .switch_model(SwitchModelRequest {
            model: "stub-alt".to_owned(),
        })
        .await?;

    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session.start_session(StartSessionRequest {}).await?.into_inner();
    session
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello".to_owned(),
            skill_names: vec![],
        })
        .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let inspected = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();

    assert!(inspected.runtime_events.iter().any(|event| {
        event.event_type == "ModelCallStarted" && event.payload_json.contains("\"model\":\"stub-alt\"")
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-service switched_model_is_reflected_in_model_call_started_event -q
```

Expected: FAIL because app runtime emits provider/model as `"configured"`.

**Step 3: Add provider metadata method to `ChatModelPort`**

In `crates/zen-agent-ports/src/chat_model.rs`, add a default method:

```rust
fn provider_label(&self) -> String {
    "configured".to_owned()
}

fn model_label(&self) -> String {
    "configured".to_owned()
}

fn supports_tools(&self) -> bool {
    true
}

fn max_context_units(&self) -> Option<u32> {
    None
}
```

Default methods avoid breaking all test model implementations.

**Step 4: Implement metadata on the shared switchable model seam**

In `bins/zen-agent-service/src/grpc.rs`, implement metadata on `SwitchableChatModel` using the shared service-owned provider status. `ConfiguredChatModel` can keep provider-specific completion logic, but `SessionRuntimeAppService` must read labels/capabilities from the switchable wrapper so event metadata stays aligned with the model actually selected by the last `SwitchModel` call.

**Step 5: Use metadata in app runtime**

In `crates/zen-agent-app/src/session_runtime.rs`, change `ModelCallStartedPayload`:

```rust
provider: self.chat_model.provider_label(),
model: self.chat_model.model_label(),
```

Also use `max_context_units()` when assembling prompt context if M3 currently uses a hardcoded default. If not feasible in this task, record it as app-level follow-up in the plan execution notes and keep M4 focused on event metadata.

**Step 6: Run focused tests**

Run:

```bash
cargo test -p zen-agent-service provider_profile_smoke -q
cargo test -p zen-agent-app diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-ports/src/chat_model.rs bins/zen-agent-service/src/grpc.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs bins/zen-agent-service/tests/provider_profile_smoke.rs
git commit -m "feat: emit active provider model metadata"
```

## Task 5: Classify Provider Capability And Runtime Errors

**Files:**

- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`

**Step 1: Write failing domain event test**

In `runtime_event_domain_smoke.rs`, add:

```rust
#[test]
fn provider_error_event_payload_classifies_operator_visible_error() {
    let payload = ProviderErrorClassifiedPayload {
        task_id: "task-1".to_owned(),
        provider: "openai-compatible".to_owned(),
        model: "qwen2.5-coder".to_owned(),
        category: "auth_missing".to_owned(),
        message: "missing api key env value for OPENAI_API_KEY".to_owned(),
    };

    assert_eq!(payload.category, "auth_missing");
    assert!(payload.message.contains("OPENAI_API_KEY"));
}
```

**Step 2: Run test to verify failure**

Run:

```bash
cargo test -p zen-agent-domain provider_error_event_payload_classifies_operator_visible_error -q
```

Expected: FAIL because payload/event variant does not exist.

**Step 3: Add provider error event contract**

In `crates/zen-agent-domain/src/runtime_event.rs`:

- Add `RuntimeEventKind::ProviderErrorClassified`.
- Add `ProviderErrorClassifiedPayload`.
- Export it from `crates/zen-agent-domain/src/lib.rs`.

Categories for M4:

- `auth_missing`
- `auth_rejected`
- `timeout`
- `http_error`
- `schema_mismatch`
- `unsupported_capability`
- `unknown_provider_error`

**Step 4: Write failing unsupported capability test with a deterministic tool seam**

Do not rely on prompt wording to "hopefully" trigger tools. Use an explicit test seam that guarantees `ChatCompletionRequest.tools` is non-empty.

Add one of these bounded seams, and pick the least invasive one already aligned with current tests:

- preferred: a service smoke helper that submits a prompt through the existing tool-capable runtime path already used by `grpc_smoke.rs`, with a stub model entry where `supports_tools=false`
- fallback: a tiny test-only `ChatModelPort` recorder in `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs` that asserts the runtime would have sent non-empty `request.tools`

Then add the failing assertion in `provider_profile_smoke.rs`:

```rust
assert!(error.to_string().contains("unsupported provider capability"));
```

Then inspect diagnostics and assert:

- a `ProviderErrorClassified` event with `unsupported_capability`
- the event payload contains the active provider/model
- the underlying model adapter was not called after the unsupported-capability guard fired

**Step 5: Classify model completion errors in app runtime**

In `SessionRuntimeAppService::execute_model_turn_loop`, when `chat_model.complete(...)` returns an error:

- Transition task to `FAILED`.
- Append `ProviderErrorClassified` before returning.
- Map error strings from `OpenAiCompatibleChatModel` to the categories above.
- Keep original error text concise and operator-visible.

**Step 6: Classify unsupported capability before provider call**

Before sending tools to a model that does not support tools:

- If `request.tools` is non-empty and `!self.chat_model.supports_tools()`, fail the task with `unsupported provider capability`.
- Append `ProviderErrorClassified`.
- Return before invoking `chat_model.complete(...)`.

**Step 7: Expose latest provider error in diagnostics**

Extend app diagnostics and `GetSessionDiagnosticsReply` if needed:

```proto
string latest_provider_error_category = 17;
string latest_provider_error_message = 18;
string active_provider = 19;
string active_model = 20;
```

Use the existing diagnostics mapping style from M3 for transport, but preserve `Option` semantics in app/client snapshots so provider error/category/model fields do not degrade into ambiguous empty-string defaults in CLI/TUI.

**Step 8: Run tests**

Run:

```bash
cargo test -p zen-agent-domain runtime_event_domain_smoke -q
cargo test -p zen-agent-app diagnostics_runtime_smoke -q
cargo test -p zen-agent-service provider_profile_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/provider_profile_smoke.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto
git commit -m "feat: classify provider capability errors"
```

## Task 6: Add CLI Model Status And Switch Commands

**Files:**

- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI parser test**

In `bins/zen-agent-cli/src/main.rs` tests, add:

```rust
let cli = Cli::parse_from(["zen-agent-cli", "models"]);
assert!(matches!(cli.command, Command::Models));

let cli = Cli::parse_from(["zen-agent-cli", "switch-model", "stub-alt"]);
match cli.command {
    Command::SwitchModel { model } => assert_eq!(model, "stub-alt"),
    other => panic!("unexpected command: {other:?}"),
}
```

**Step 2: Run parser test to verify failure**

Run:

```bash
cargo test -p zen-agent-cli cli_parser_accepts_chat_workflow_commands -q
```

Expected: FAIL because commands do not exist.

**Step 3: Add CLI client provider calls**

In `bins/zen-agent-cli/src/client.rs`, add snapshots:

```rust
pub struct ProviderStatusSnapshot { ... }
pub struct ModelDescriptorSnapshot { ... }
```

Add functions:

- `get_provider_status(endpoint: String) -> Result<ProviderStatusSnapshot>`
- `list_models(endpoint: String) -> Result<Vec<ModelDescriptorSnapshot>>`
- `switch_model(endpoint: String, model: String) -> Result<ProviderStatusSnapshot>`

**Step 4: Add formatters**

In `bins/zen-agent-cli/src/lib.rs`, add:

- `format_provider_status(...)`
- `format_models(...)`

Output should include provider, active model, base_url, capabilities, max context, and unsupported reason.

**Step 5: Wire commands**

In `run_cli`, add:

- `models`
- `provider-status`
- `switch-model <model>`

Keep existing `status` command unchanged unless adding a short provider line is low risk.

**Step 6: Write CLI smoke test**

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add `cli_model_switch_smoke` using a spawned provider profile service:

```rust
#[tokio::test]
async fn cli_model_switch_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;

    let models = zen_agent_cli::run_models_command(endpoint.clone()).await?;
    assert!(models.contains("stub"));
    assert!(models.contains("stub-alt"));

    let switched = zen_agent_cli::run_switch_model_command(endpoint.clone(), "stub-alt".to_owned()).await?;
    assert!(switched.contains("active_model: stub-alt"));

    let status = zen_agent_cli::run_provider_status_command(endpoint).await?;
    assert!(status.contains("provider: stub"));
    assert!(status.contains("active_model: stub-alt"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 7: Run CLI tests**

Run:

```bash
cargo test -p zen-agent-cli cli_model_switch_smoke -q
cargo test -p zen-agent-cli cli_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli provider model switching"
```

## Task 7: Add TUI Provider Status Projection

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI render test**

In `bins/zen-agent-tui/tests/tui_smoke.rs`, add:

```rust
#[test]
fn tui_provider_status_smoke() {
    let snapshot = zen_agent_tui::client::ProviderStatusSnapshot {
        provider: "openai-compatible".to_owned(),
        active_model: "qwen2.5-coder".to_owned(),
        base_url: "http://127.0.0.1:11434/v1".to_owned(),
        api_key_env: "OPENAI_API_KEY".to_owned(),
        timeout_secs: 30,
        streaming: true,
        tool_calls: true,
        max_context_units: 32_000,
        unsupported_feature_reason: String::new(),
    };

    let rendered = zen_agent_tui::ui::render_provider_status_for_test(&snapshot);

    assert!(rendered.contains("openai-compatible"));
    assert!(rendered.contains("qwen2.5-coder"));
    assert!(rendered.contains("streaming: true"));
    assert!(rendered.contains("tool_calls: true"));
}
```

**Step 2: Run TUI test to verify failure**

Run:

```bash
cargo test -p zen-agent-tui tui_provider_status_smoke -q
```

Expected: FAIL because TUI provider status snapshot/rendering does not exist.

**Step 3: Add TUI provider client call**

In `bins/zen-agent-tui/src/client.rs`, map `GetProviderStatus` into a `ProviderStatusSnapshot`.

**Step 4: Render provider status in dashboard/chat diagnostics**

In `bins/zen-agent-tui/src/ui.rs`, add provider/model/capability text to the existing status or diagnostics panel. Keep it presentation-only.

**Step 5: Add one-shot test helper**

In `bins/zen-agent-tui/src/lib.rs`, add a test helper similar to existing `run_dashboard_once_with_profile_for_test` that fetches provider status and renders it, or integrate provider status into the existing dashboard once helper.

**Step 6: Run TUI tests**

Run:

```bash
cargo test -p zen-agent-tui tui_provider_status_smoke -q
cargo test -p zen-agent-tui tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: render tui provider status"
```

## Task 8: M4 Acceptance Closure And Milestone Backlinks

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Modify: `docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md`
- Test: existing cargo tests listed below

**Step 1: Verify M4 acceptance commands**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_model_switch_smoke -q
cargo test -p zen-agent-tui --test tui_smoke tui_provider_status_smoke -q
```

Expected: PASS.

**Step 2: Run integration guard tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_streaming_chat_smoke -q
cargo test -p zen-agent-tui --test tui_smoke tui_streaming_render_smoke -q
```

Expected: PASS.

**Step 3: Update milestone backlinks**

Ensure `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md` under `V0.3-M4` contains:

```markdown
**实施计划：**

- `docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md`
```

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md
git commit -m "docs: plan v0.3 m4 provider switching"
```

## Acceptance Criteria

- Local profile schema can express provider capabilities and configured model entries.
- Service resolves provider capability/model status from profile/env with stable defaults.
- `GetProviderStatus`, `ListModels`, and `SwitchModel` exist as service-owned gRPC control-plane methods.
- Model switching updates the service-owned runtime model used by subsequent prompts.
- `ModelCallStarted` includes active provider/model instead of placeholder `"configured"`.
- Unsupported capability and provider runtime failures are classified in events/diagnostics.
- CLI can list models, show provider status, and switch models.
- TUI can render provider/model/capability status.
- Default stub and OpenAI-compatible paths do not regress.

## Full M4 Verification

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke -q
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_model_switch_smoke -q
cargo test -p zen-agent-tui --test tui_smoke tui_provider_status_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Plan complete and saved to `docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md`.
