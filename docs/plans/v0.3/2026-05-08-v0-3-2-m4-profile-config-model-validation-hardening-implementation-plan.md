# V0.3.2-M4 Profile Config Model Validation Hardening Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Reject invalid provider profile, configured model set, active model, and capability metadata inconsistencies early enough that operators see deterministic configuration errors instead of silent synthesized state.

**Architecture:** Keep provider truth service-owned in `ResolvedServiceConfig`, `ResolvedChatModelConfig`, `GetProviderStatus`, `ListModels`, and `SwitchModel`. Add a small validation layer inside service config resolution so startup rejects invalid profile/model metadata, while switch-time validation keeps using the existing service-owned configured model set. Preserve the existing default and no-explicit-model compatibility path, but stop silently synthesizing an active model when an explicit configured model list exists and does not contain it.

**Tech Stack:** Rust workspace, `anyhow`, serde-loaded local profile JSON, `zen-agent-core` local profile schema, service config resolution, tonic gRPC provider control, CLI thin client smoke tests, and existing provider/config smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- `docs/plans/v0.3/2026-05-07-v0-3-2-m3-provider-error-normalization-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`

## Current Code Baseline

- `V0.3.2-M3` is already implemented: normalized provider errors flow through adapter/runtime/gRPC/CLI/TUI, and direct unsupported capability failures map to `FailedPrecondition`.
- `bins/zen-agent-service/src/config.rs` currently resolves `stub` and `openai-compatible` provider state, including provider-level capability metadata and model-level overrides.
- `resolve_models_from_profile` currently auto-synthesizes the active model when explicit `models` exist but do not contain `chat_model.model`; M4 should reject that as invalid profile configuration.
- `resolve_model_entry_from_profile` currently accepts contradictory entries such as `supports_tools: true` plus `tool_calls_unsupported_reason: "model_unsupported"` or `supports_streaming: false` plus no reason because defaulting hides the broken profile.
- `SwitchModel` already rejects unconfigured requested models through `tonic::Status::invalid_argument("requested model is not configured")`; M4 should lock this through CLI/service evidence and keep the client thin.

## M4 Scope

In scope:

- Reject an explicit configured model list when it does not contain the active model.
- Reject duplicate model ids inside one configured model set.
- Reject model capability contradictions, including supported capabilities with unsupported reasons and unsupported capabilities without deterministic unsupported reasons.
- Reject invalid provider-level capability metadata, including supported provider capabilities with `unsupported_feature_reason`.
- Keep no-explicit-model fallback behavior for default stub and env-only/openai-compatible profiles so existing quickstart and env workflows continue to work.
- Add CLI smoke coverage that operator-facing errors stay categorized as provider/profile without adding local provider state.
- Add the roadmap backlink for the M4 implementation plan.

Out of scope:

- No provider router, fallback matrix, multi-provider orchestration, setup wizard, OAuth, or centralized credential flow.
- No new profile schema fields unless a test proves an existing field cannot express the validation contract.
- No CLI/TUI provider cache or local model set truth.
- No release closure documentation; `V0.3.2-M5` owns release evidence and residual limitations.

## Task 1: Add Focused Config Validation Tests For Active Model And Duplicate Models

**Files:**

- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: Write the failing active-model validation test**

Add to `bins/zen-agent-service/tests/service_config_smoke.rs`:

```rust
#[test]
fn explicit_model_set_rejects_missing_active_model() -> anyhow::Result<()> {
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
    "model":"missing-active-model",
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
        "model":"configured-model",
        "display_name":"Configured Model",
        "max_context_units":32000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }
    ]
  }
}"#,
    )?;

    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("missing active model should fail");

    assert!(error.to_string().contains("active model `missing-active-model`"));
    assert!(error.to_string().contains("configured models"));
    Ok(())
}
```

**Step 2: Write the failing duplicate-model validation test**

Add:

```rust
#[test]
fn explicit_model_set_rejects_duplicate_model_ids() -> anyhow::Result<()> {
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
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "models":[
      {
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      },
      {
        "model":"stub",
        "display_name":"Stub Duplicate",
        "max_context_units":4000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }
    ]
  }
}"#,
    )?;

    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("duplicate model ids should fail");

    assert!(error.to_string().contains("duplicate configured model `stub`"));
    Ok(())
}
```

**Step 3: Run the focused tests and verify they fail**

Run:

```bash
cargo test -p zen-agent-service explicit_model_set_rejects_missing_active_model -q
cargo test -p zen-agent-service explicit_model_set_rejects_duplicate_model_ids -q
```

Expected: FAIL because config resolution still synthesizes missing active models and does not reject duplicate entries.

**Step 4: Commit only the failing tests**

```bash
git add bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "test: cover invalid configured model sets"
```

## Task 2: Implement Configured Model Set Validation

**Files:**

- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: Add a small validation helper**

In `bins/zen-agent-service/src/config.rs`, add `HashSet` import:

```rust
use std::collections::HashSet;
```

Add helper near `resolve_models_from_profile`:

```rust
fn validate_configured_model_set(
    provider: &str,
    active_model: &str,
    models: &[ResolvedModelEntry],
    explicit_models_configured: bool,
) -> Result<()> {
    let mut seen = HashSet::new();
    for entry in models {
        if entry.model.trim().is_empty() {
            return Err(anyhow!("{provider} configured model id must be non-empty"));
        }
        if !seen.insert(entry.model.as_str()) {
            return Err(anyhow!("duplicate configured model `{}`", entry.model));
        }
    }

    if explicit_models_configured && !models.iter().any(|entry| entry.model == active_model) {
        return Err(anyhow!(
            "{provider} active model `{active_model}` must be present in configured models"
        ));
    }

    Ok(())
}
```

**Step 2: Make `resolve_models_from_profile` report whether models were explicit**

Change the signature:

```rust
fn resolve_models_from_profile(
    profile: Option<&ChatModelProfileConfig>,
    active_model: &str,
    capabilities: &ResolvedProviderCapability,
    default_display_name: &str,
) -> Result<Vec<ResolvedModelEntry>>
```

Inside it, compute:

```rust
let explicit_models_configured = profile
    .map(|config| !config.models.is_empty())
    .unwrap_or(false);
```

Keep default synthesis only when `models.is_empty()`. Remove the existing `else if !models.iter().any(...) { models.push(...) }` branch so explicit non-empty model sets cannot silently synthesize a missing active model.

At the end call:

```rust
validate_configured_model_set(
    profile
        .map(|config| config.provider.as_str())
        .unwrap_or("stub"),
    active_model,
    &models,
    explicit_models_configured,
)?;
Ok(models)
```

**Step 3: Propagate `Result` through provider resolution**

Change:

```rust
fn resolve_stub_chat_model_config(profile: Option<&ChatModelProfileConfig>) -> Result<ResolvedChatModelConfig>
```

Return:

```rust
Ok(ResolvedChatModelConfig::Stub {
    capabilities,
    models,
})
```

Change:

```rust
fn resolve_openai_compatible_provider_state(
    profile: Option<&ChatModelProfileConfig>,
    active_model: &str,
) -> Result<(ResolvedProviderCapability, Vec<ResolvedModelEntry>)>
```

and use `?` at both call sites in `resolve_chat_model_config`.

**Step 4: Update the old synthesized-active-model smoke**

Replace `synthesized_active_model_inherits_provider_capability_taxonomy` with a no-explicit-model fallback smoke:

```rust
#[test]
fn synthesized_active_model_is_allowed_only_without_explicit_models() -> anyhow::Result<()> {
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
    "model":"env-style-active-model",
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

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let status = config.chat_model.provider_status();

    assert_eq!(status.models.len(), 1);
    assert_eq!(status.models[0].model, "env-style-active-model");
    assert_eq!(status.models[0].tool_calls_state, "unsupported");
    assert_eq!(
        status.models[0].tool_calls_unsupported_reason.as_deref(),
        Some("provider_unsupported")
    );
    Ok(())
}
```

**Step 5: Run focused service config tests**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/src/config.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: validate configured provider model sets"
```

## Task 3: Validate Capability Metadata Contradictions

**Files:**

- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: Write failing provider-level contradiction test**

Add:

```rust
#[test]
fn provider_capability_rejects_supported_state_with_unsupported_reason() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "chat_model":{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities":{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":"provider_unsupported"
    },
    "models":[]
  }
}"#,
    )?;

    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("supported provider capabilities should not carry unsupported reason");

    assert!(error.to_string().contains("unsupported_feature_reason"));
    assert!(error.to_string().contains("supported provider capabilities"));
    Ok(())
}
```

**Step 2: Write failing model-level contradiction tests**

Add:

```rust
#[test]
fn model_capability_rejects_supported_state_with_unsupported_reason() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "chat_model":{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "models":[
      {
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":"model_unsupported",
        "streaming_unsupported_reason":null
      }
    ]
  }
}"#,
    )?;

    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("supported model capability should not carry unsupported reason");

    assert!(error.to_string().contains("tool_calls_unsupported_reason"));
    assert!(error.to_string().contains("supported capability"));
    Ok(())
}

#[test]
fn model_capability_rejects_non_positive_max_context() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "chat_model":{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "models":[
      {
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":0,
        "supports_tools":true,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }
    ]
  }
}"#,
    )?;

    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("zero max context should fail");

    assert!(error.to_string().contains("max_context_units must be greater than 0"));
    Ok(())
}
```

**Step 3: Run focused tests and verify they fail**

Run:

```bash
cargo test -p zen-agent-service provider_capability_rejects_supported_state_with_unsupported_reason -q
cargo test -p zen-agent-service model_capability_rejects_supported_state_with_unsupported_reason -q
cargo test -p zen-agent-service model_capability_rejects_non_positive_max_context -q
```

Expected: FAIL because contradictions are not validated yet.

**Step 4: Add provider capability validation**

In `resolve_provider_capability_from_profile`, change the signature:

```rust
fn resolve_provider_capability_from_profile(
    profile: &ProviderCapabilityProfileConfig,
) -> Result<ResolvedProviderCapability>
```

Add validation before returning:

```rust
if profile.streaming && profile.tool_calls && profile.unsupported_feature_reason.is_some() {
    return Err(anyhow!(
        "unsupported_feature_reason cannot be set when all provider capabilities are supported"
    ));
}
if matches!(profile.max_context_units, Some(0)) {
    return Err(anyhow!("provider max_context_units must be greater than 0"));
}
```

Update callers to use `.transpose()?`:

```rust
let capabilities = profile
    .and_then(|config| config.capabilities.as_ref())
    .map(resolve_provider_capability_from_profile)
    .transpose()?
    .unwrap_or(...);
```

**Step 5: Add model capability validation**

Change:

```rust
fn resolve_model_entry_from_profile(entry: &ModelProfileEntry) -> Result<ResolvedModelEntry>
```

Add:

```rust
validate_model_capability_reason(
    entry.model.as_str(),
    "tool_calls",
    entry.supports_tools,
    entry.tool_calls_unsupported_reason.as_deref(),
)?;
validate_model_capability_reason(
    entry.model.as_str(),
    "streaming",
    entry.supports_streaming,
    entry.streaming_unsupported_reason.as_deref(),
)?;
if matches!(entry.max_context_units, Some(0)) {
    return Err(anyhow!(
        "model `{}` max_context_units must be greater than 0",
        entry.model
    ));
}
```

Add helper:

```rust
fn validate_model_capability_reason(
    model: &str,
    capability: &str,
    supported: bool,
    unsupported_reason: Option<&str>,
) -> Result<()> {
    if supported && unsupported_reason.is_some() {
        return Err(anyhow!(
            "{capability}_unsupported_reason cannot be set for supported capability on model `{model}`"
        ));
    }
    if !supported && unsupported_reason.map(str::trim).unwrap_or("").is_empty() {
        return Err(anyhow!(
            "{capability}_unsupported_reason must be set for unsupported capability on model `{model}`"
        ));
    }
    Ok(())
}
```

Update collection:

```rust
config
    .models
    .iter()
    .map(resolve_model_entry_from_profile)
    .collect::<Result<Vec<_>>>()
```

Rule: this makes explicit model entries stricter than synthesized defaults. Synthesized defaults can still use `default_unsupported_reason` because the service owns those fallback values.

**Step 6: Run focused service config tests**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-service/src/config.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: validate provider capability metadata"
```

## Task 4: Lock Switch-Time And CLI Operator-Facing Validation Evidence

**Files:**

- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Add switch-time service smoke for unconfigured model**

Add to `bins/zen-agent-service/tests/provider_profile_smoke.rs`:

```rust
#[tokio::test]
async fn switch_model_rejects_unconfigured_model_without_mutating_active_model() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    let error = provider
        .switch_model(SwitchModelRequest {
            model: "not-configured".to_owned(),
        })
        .await
        .expect_err("unconfigured model should fail");
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert!(error.message().contains("requested model is not configured"));

    let status = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status");
    assert_eq!(status.active_model, "stub");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Add CLI smoke for provider/profile error category**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[tokio::test]
async fn cli_switch_model_surfaces_unconfigured_model_as_provider_profile_error() -> Result<()> {
    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-cli-invalid-model-switch-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    let addr = reserve_local_addr().await?;
    write_provider_switch_profile(&layout, addr)?;
    let (shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let endpoint = profile_endpoint(&layout)?;

    let error = zen_agent_cli::run_switch_model_command(
        endpoint,
        "not-configured".to_owned(),
    )
    .await
    .expect_err("unconfigured model switch should fail");
    let rendered = zen_agent_cli::format_operator_error(&error.to_string());

    assert!(rendered.contains("category: provider/profile"));
    assert!(rendered.contains("requested model is not configured"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 3: Run focused tests**

Run:

```bash
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli cli_switch_model_surfaces_unconfigured_model_as_provider_profile_error -q
```

Expected: PASS. If the CLI error string wraps tonic metadata, keep the assertion focused on `requested model is not configured` and `category: provider/profile`.

**Step 4: Commit**

```bash
git add bins/zen-agent-service/tests/provider_profile_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "test: lock provider model validation diagnostics"
```

## Task 5: Final M4 Verification And Roadmap Backlink

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- Test: commands below

**Step 1: Run required M4 evidence**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 2: Run focused regression evidence from M3 boundary**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: PASS. These tests guard that M4 validation hardening did not regress normalized provider diagnostics or proto metadata added in M3.

**Step 3: Add the roadmap backlink**

Under `V0.3.2-M4` in `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`, add:

```markdown
**实施计划：**

- [2026-05-08-v0-3-2-m4-profile-config-model-validation-hardening-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-08-v0-3-2-m4-profile-config-model-validation-hardening-implementation-plan.md)
```

Do not mark `M4` complete in the roadmap until the required evidence above passes during implementation.

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
git commit -m "docs: link v0.3.2 m4 validation plan"
```

## Acceptance Criteria

- Explicit non-empty `chat_model.models` must contain `chat_model.model`; otherwise startup config resolution fails with an operator-facing active-model/configured-model message.
- Empty or omitted `chat_model.models` still synthesizes one active model entry for default/env-only workflows.
- Duplicate configured model ids are rejected during service config resolution.
- Provider-level capability metadata rejects supported capabilities paired with `unsupported_feature_reason`.
- Explicit model entries reject supported capabilities paired with unsupported reasons, unsupported capabilities without explicit reasons, and zero `max_context_units`.
- `SwitchModel` continues to reject unconfigured models with `InvalidArgument` and does not mutate the active model.
- CLI error formatting keeps invalid model/config failures under `provider/profile` without reading service config or caching provider/model truth.
- Required M4 evidence passes:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
```

