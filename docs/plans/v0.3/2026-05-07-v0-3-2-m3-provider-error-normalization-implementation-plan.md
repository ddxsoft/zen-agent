# V0.3.2-M3 Provider Error Normalization Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Normalize provider runtime failures into one structured contract that stays consistent across adapters, runtime events, session diagnostics, gRPC status mapping, CLI output, and TUI rendering.

**Architecture:** Keep provider execution service-owned through the existing `SubmitPrompt` / `GetSessionDiagnostics` / `GetProviderStatus` path. Introduce one shared `NormalizedProviderError` contract in the domain layer, let adapters return it through `anyhow`, let app runtime persist it in `ProviderErrorClassified` events, and let the service project the same provider/model/category/message/operator-note tuple through diagnostics and operator-facing clients. Preserve a deterministic fallback for legacy or unknown provider failures so non-normalized errors do not disappear.

**Tech Stack:** Rust workspace, `anyhow`, `serde`, `tonic`, `reqwest`, runtime event payloads, `SessionRuntimeAppService`, service gRPC mappings, CLI/TUI thin clients, and existing provider smoke tests.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- `docs/plans/v0.3/2026-05-07-v0-3-2-m2-provider-model-metadata-consistency-implementation-plan.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`

## Current Code Baseline

- `V0.3.2-M2` is already in place: provider/model metadata now flows through runtime events, diagnostics, gRPC, CLI, and TUI, and the current `zen-agent-adapters`, `zen-agent-app`, `zen-agent-service`, `zen-agent-proto`, `zen-agent-cli`, and `zen-agent-tui` smoke tests all pass.
- `crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs` still returns plain `anyhow!` strings such as `provider auth: ...`, `provider timeout: ...`, `provider http: ...`, and `provider schema mismatch: ...`.
- `crates/zen-agent-app/src/session_runtime.rs` still classifies provider failures with `message.contains(...)` and only persists `category` plus `message` in `ProviderErrorClassifiedPayload`.
- `GetSessionDiagnosticsReply`, CLI diagnostics formatting, and TUI diagnostics panels only expose `latest_provider_error_category` and `latest_provider_error_message`; provider/model ownership and operator remediation note are not first-class.
- `bins/zen-agent-service/src/grpc.rs` still maps provider runtime failures to generic `tonic::Status::internal(...)`, so direct prompt callers do not receive stable auth/timeout/http/unsupported semantics from gRPC itself.

## M3 Scope

In scope:

- Add one shared normalized provider error contract for auth, timeout, HTTP, schema mismatch, unsupported capability, and unknown fallback.
- Replace string-prefix guessing with typed/downcast-based provider error projection where the code already controls the provider path.
- Extend `ProviderErrorClassified` runtime events and session diagnostics with operator-facing remediation note and explicit provider/model ownership.
- Map normalized provider runtime failures to stable gRPC status codes for direct control-plane callers.
- Render the normalized provider error contract in CLI/TUI diagnostics without introducing local provider truth.

Out of scope:

- No provider router, fallback matrix, multi-provider orchestration, setup wizard, OAuth, or centralized credential flow.
- No profile/config/model validation hardening; `V0.3.2-M4` owns invalid config and invalid model-set rejection.
- No new provider implementations or provider-specific policy engine.
- No CLI/TUI local error cache or offline replay state.

## Task 1: Introduce A Shared Normalized Provider Error Contract

**Files:**

- Create: `crates/zen-agent-domain/src/provider_error.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`
- Test: `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`

**Step 1: Write the failing domain contract test**

Add to `crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs`:

```rust
use zen_agent_domain::NormalizedProviderError;

#[test]
fn normalized_provider_error_roundtrips_with_operator_note() -> anyhow::Result<()> {
    let error = NormalizedProviderError::timeout("provider request timed out");
    assert_eq!(error.category, "timeout");
    assert_eq!(error.message, "provider request timed out");
    assert!(error.operator_note.contains("timeout_secs"));

    let payload = ProviderErrorClassifiedPayload {
        task_id: "task-1".to_owned(),
        provider: "openai-compatible".to_owned(),
        model: "qwen2.5-coder".to_owned(),
        category: error.category.clone(),
        message: error.message.clone(),
        operator_note: error.operator_note.clone(),
    };
    let encoded = serde_json::to_string(&payload)?;
    assert!(encoded.contains("\"operator_note\""));
    let decoded: ProviderErrorClassifiedPayload = serde_json::from_str(&encoded)?;
    assert!(decoded.operator_note.contains("timeout_secs"));
    Ok(())
}
```

**Step 2: Run the focused domain test and verify it fails**

Run:

```bash
cargo test -p zen-agent-domain normalized_provider_error_roundtrips_with_operator_note -q
```

Expected: FAIL because `NormalizedProviderError` and `ProviderErrorClassifiedPayload.operator_note` do not exist yet.

**Step 3: Add the normalized provider error type**

Create `crates/zen-agent-domain/src/provider_error.rs`:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedProviderError {
    pub category: String,
    pub message: String,
    pub operator_note: String,
}

impl NormalizedProviderError {
    pub fn auth_missing(api_key_env: &str) -> Self {
        Self {
            category: "auth_missing".to_owned(),
            message: format!("missing api key env value for {api_key_env}"),
            operator_note: "Set the configured api_key_env before starting the service."
                .to_owned(),
        }
    }

    pub fn auth_rejected(status: u16) -> Self {
        Self {
            category: "auth_rejected".to_owned(),
            message: format!("provider rejected credentials with http status {status}"),
            operator_note: "Check the API key/token and provider account permissions."
                .to_owned(),
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            category: "timeout".to_owned(),
            message: message.into(),
            operator_note: "Retry or increase timeout_secs if the provider is healthy."
                .to_owned(),
        }
    }

    pub fn http_error(message: impl Into<String>) -> Self {
        Self {
            category: "http_error".to_owned(),
            message: message.into(),
            operator_note: "Check provider reachability, base_url, and upstream health."
                .to_owned(),
        }
    }

    pub fn schema_mismatch(message: impl Into<String>) -> Self {
        Self {
            category: "schema_mismatch".to_owned(),
            message: message.into(),
            operator_note: "Check provider compatibility or adapter response decoding."
                .to_owned(),
        }
    }

    pub fn unsupported_capability(message: impl Into<String>) -> Self {
        Self {
            category: "unsupported_capability".to_owned(),
            message: message.into(),
            operator_note:
                "Switch to a model/profile that supports the requested capability.".to_owned(),
        }
    }

    pub fn unknown(message: impl Into<String>) -> Self {
        Self {
            category: "unknown_provider_error".to_owned(),
            message: message.into(),
            operator_note:
                "Inspect provider logs and runtime event payload_json for the original error."
                    .to_owned(),
        }
    }
}

impl std::fmt::Display for NormalizedProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NormalizedProviderError {}
```

Rule: keep categories as the existing operator-visible strings so M2 diagnostics and future M4 validation code do not need a migration.

**Step 4: Export the new contract and extend runtime event payload**

In `crates/zen-agent-domain/src/lib.rs`, add:

```rust
mod provider_error;
pub use provider_error::NormalizedProviderError;
```

In `crates/zen-agent-domain/src/runtime_event.rs`, extend `ProviderErrorClassifiedPayload`:

```rust
#[serde(default)]
pub operator_note: String,
```

Use `#[serde(default)]` so older persisted payloads still deserialize.

**Step 5: Run focused domain tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/provider_error.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/tests/runtime_event_domain_smoke.rs
git commit -m "feat: add normalized provider error contract"
```

## Task 2: Return Normalized Provider Errors From The OpenAI-Compatible Adapter

**Files:**

- Modify: `crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs`
- Modify: `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`

**Step 1: Write the failing adapter normalization tests**

Add to `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`:

```rust
use zen_agent_domain::NormalizedProviderError;

#[tokio::test]
async fn openai_compatible_chat_model_returns_normalized_auth_error() -> Result<()> {
    let server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(401, r#"{"error":"bad auth"}"#)],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;

    let err = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("401 should fail");

    let normalized = err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized provider error");
    assert_eq!(normalized.category, "auth_rejected");
    assert!(normalized.message.contains("401"));
    assert!(normalized.operator_note.contains("API key"));
    Ok(())
}

#[tokio::test]
async fn openai_compatible_chat_model_returns_normalized_timeout_and_schema_errors() -> Result<()> {
    let timeout_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::delayed_json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"late"}}]}"#,
            std::time::Duration::from_millis(150),
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let timeout_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        timeout_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_millis(25),
    )?;
    let timeout_err = timeout_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("timeout should fail");
    let timeout = timeout_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized timeout");
    assert_eq!(timeout.category, "timeout");
    assert!(timeout.operator_note.contains("timeout_secs"));

    let schema_server = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant"}}]}"#,
        )],
        Arc::new(Mutex::new(Vec::new())),
    )
    .await?;
    let schema_model = zen_agent_adapters::OpenAiCompatibleChatModel::new(
        schema_server.base_url(),
        "gpt-4.1-mini".to_owned(),
        "test-key".to_owned(),
        std::time::Duration::from_secs(5),
    )?;
    let schema_err = schema_model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
            tools: vec![],
        })
        .await
        .expect_err("schema mismatch should fail");
    let schema = schema_err
        .downcast_ref::<NormalizedProviderError>()
        .expect("normalized schema mismatch");
    assert_eq!(schema.category, "schema_mismatch");
    assert!(schema.operator_note.contains("adapter response decoding"));
    Ok(())
}
```

For the second test, assert:

- delayed reply => category `timeout`, operator note mentions `timeout_secs`
- missing content/tool_calls => category `schema_mismatch`, operator note mentions adapter response decoding

**Step 2: Run the focused adapter tests and verify they fail**

Run:

```bash
cargo test -p zen-agent-adapters openai_compatible_chat_model_returns_normalized_auth_error -q
cargo test -p zen-agent-adapters openai_compatible_chat_model_returns_normalized_timeout_and_schema_errors -q
```

Expected: FAIL because adapter errors are still plain strings.

**Step 3: Return typed provider errors from adapter paths**

In `crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs`, import the new domain contract:

```rust
use zen_agent_domain::NormalizedProviderError;
```

Replace plain string errors with typed errors:

```rust
if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
    return Err(NormalizedProviderError::auth_rejected(status.as_u16()).into());
}
if !status.is_success() {
    return Err(
        NormalizedProviderError::http_error(format!(
            "provider returned http status {} body {}",
            status.as_u16(),
            response_text
        ))
        .into(),
    );
}

let decoded: OpenAiCompatibleResponse = serde_json::from_str(&response_text)
    .map_err(|error| NormalizedProviderError::schema_mismatch(error.to_string()))?;
let message = decoded
    .choices
    .into_iter()
    .next()
    .ok_or_else(|| {
        NormalizedProviderError::schema_mismatch("provider response missing first choice")
    })?
    .message;
```

Update the final fallback:

```rust
Err(NormalizedProviderError::schema_mismatch(
    "provider response missing assistant content and tool_calls",
).into())
```

Update transport classification:

```rust
fn classify_transport_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        NormalizedProviderError::timeout("provider request timed out").into()
    } else {
        NormalizedProviderError::http_error(format!("provider transport failure: {error}")).into()
    }
}
```

Rule: do not re-add `provider auth:` or `provider timeout:` prefixes after this step. The typed contract replaces prefix parsing on controlled adapter paths.

**Step 4: Extend the existing smoke assertions**

In `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`, keep the existing string assertions only as compatibility smoke:

```rust
assert!(auth_err.to_string().contains("http status 401"));
```

But add `downcast_ref::<NormalizedProviderError>()` assertions first. This locks both operator-visible text and the typed category/note.

**Step 5: Run focused adapter tests**

Run:

```bash
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs
git commit -m "feat: normalize provider errors in openai-compatible adapter"
```

## Task 3: Persist And Project The Full Provider Error Contract In App Runtime

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Write the failing diagnostics projection tests**

In `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`, add a failing model double:

```rust
#[derive(Debug, Clone)]
enum FailureMode {
    NormalizedTimeout,
    Unknown,
}

#[derive(Debug, Clone)]
struct FailingMetadataTestModel {
    provider: String,
    model: String,
    failure_mode: FailureMode,
}

#[async_trait]
impl ChatModelPort for FailingMetadataTestModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        match self.failure_mode {
            FailureMode::NormalizedTimeout => Err(
                zen_agent_domain::NormalizedProviderError::timeout(
                    "provider request timed out",
                )
                .into(),
            ),
            FailureMode::Unknown => Err(anyhow::anyhow!("socket exploded")),
        }
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider.clone(),
            model: self.model.clone(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(4096),
        }
    }
}
```

Add assertions:

```rust
#[tokio::test]
async fn diagnostics_project_normalized_provider_error_note_and_owner() -> Result<()> {
    let db_url = temp_db_url("normalized-provider-error");
    let service = zen_agent_app::build_sqlite_backed_app_service_with_database_url_and_chat_model(
        &db_url,
        FailingMetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            failure_mode: FailureMode::NormalizedTimeout,
        },
    )
    .await?;
    let started = service.start_session().await?;
    let error = service
        .submit_prompt(started.session_id.clone(), "hello error".to_owned())
        .await
        .expect_err("timeout model should fail");
    assert!(error.to_string().contains("provider request timed out"));

    let snapshot = service.inspect_session(started.session_id, 0, 16).await?;
    assert_eq!(snapshot.latest_provider_error_category.as_deref(), Some("timeout"));
    assert_eq!(
        snapshot.latest_provider_error_provider.as_deref(),
        Some("test-provider")
    );
    assert_eq!(snapshot.latest_provider_error_model.as_deref(), Some("test-model"));
    assert!(snapshot
        .latest_provider_error_note
        .as_deref()
        .unwrap_or("")
        .contains("timeout_secs"));
    assert!(snapshot.runtime_events.iter().any(|event| {
        event.event_kind == "ProviderErrorClassified"
            && event.payload_json.contains("\"operator_note\"")
    }));
    Ok(())
}

#[tokio::test]
async fn diagnostics_fallback_unknown_provider_error_is_still_operator_visible() -> Result<()> {
    let db_url = temp_db_url("unknown-provider-error");
    let service = zen_agent_app::build_sqlite_backed_app_service_with_database_url_and_chat_model(
        &db_url,
        FailingMetadataTestModel {
            provider: "test-provider".to_owned(),
            model: "test-model".to_owned(),
            failure_mode: FailureMode::Unknown,
        },
    )
    .await?;
    let started = service.start_session().await?;
    let error = service
        .submit_prompt(started.session_id.clone(), "hello unknown".to_owned())
        .await
        .expect_err("unknown provider error should fail");
    assert!(error.to_string().contains("socket exploded"));

    let snapshot = service.inspect_session(started.session_id, 0, 16).await?;
    assert_eq!(
        snapshot.latest_provider_error_category.as_deref(),
        Some("unknown_provider_error")
    );
    assert!(snapshot
        .latest_provider_error_message
        .as_deref()
        .unwrap_or("")
        .contains("socket exploded"));
    assert!(snapshot
        .latest_provider_error_note
        .as_deref()
        .unwrap_or("")
        .contains("Inspect provider logs"));
    Ok(())
}
```

**Step 2: Run the focused diagnostics tests and verify they fail**

Run:

```bash
cargo test -p zen-agent-app diagnostics_project_normalized_provider_error_note_and_owner -q
cargo test -p zen-agent-app diagnostics_fallback_unknown_provider_error_is_still_operator_visible -q
```

Expected: FAIL because diagnostics do not yet project provider/model/note fields.

**Step 3: Normalize provider errors once in app runtime**

In `crates/zen-agent-app/src/session_runtime.rs`, add to `SessionDiagnosticsSnapshot`:

```rust
pub latest_provider_error_provider: Option<String>,
pub latest_provider_error_model: Option<String>,
pub latest_provider_error_note: Option<String>,
```

Add one helper near other projection helpers:

```rust
fn normalize_provider_error(error: &anyhow::Error) -> zen_agent_domain::NormalizedProviderError {
    if let Some(normalized) = error.downcast_ref::<zen_agent_domain::NormalizedProviderError>() {
        return normalized.clone();
    }

    let message = error.to_string();
    if message.contains("missing api key env value") {
        zen_agent_domain::NormalizedProviderError::auth_missing(
            message.rsplit(' ').next().unwrap_or("OPENAI_API_KEY"),
        )
    } else if message.contains("provider auth:") {
        zen_agent_domain::NormalizedProviderError::auth_rejected(401)
    } else if message.contains("provider timeout:") {
        zen_agent_domain::NormalizedProviderError::timeout(message)
    } else if message.contains("provider http:") {
        zen_agent_domain::NormalizedProviderError::http_error(message)
    } else if message.contains("provider schema mismatch:") {
        zen_agent_domain::NormalizedProviderError::schema_mismatch(message)
    } else if message.contains("unsupported provider capability") {
        zen_agent_domain::NormalizedProviderError::unsupported_capability(message)
    } else {
        zen_agent_domain::NormalizedProviderError::unknown(message)
    }
}
```

Rule: keep the legacy-string fallback so older adapters or future custom models that still return plain `anyhow!` values do not lose operator-visible categories during migration.

**Step 4: Use the same contract for both preflight and post-call failures**

Replace the hardcoded unsupported-capability branch with:

```rust
let normalized = zen_agent_domain::NormalizedProviderError::unsupported_capability(
    format!("tool calls unsupported for active model {provider}/{model}"),
);
```

Persist:

```rust
ProviderErrorClassifiedPayload {
    task_id: executing_task.task_id.0.to_string(),
    provider: provider.clone(),
    model: model.clone(),
    category: normalized.category.clone(),
    message: normalized.message.clone(),
    operator_note: normalized.operator_note.clone(),
}
```

In the adapter-error branch, replace `classify_provider_error(&error.to_string())` with:

```rust
let normalized = normalize_provider_error(&error);
```

and persist the same structured payload.

**Step 5: Project latest provider error provider/model/note in diagnostics**

In `inspect_session`, bind once:

```rust
let latest_provider_error = latest_provider_error_payload(&all_runtime_events);
```

Then project:

```rust
latest_provider_error_category: latest_provider_error.as_ref().map(|payload| payload.category.clone()),
latest_provider_error_message: latest_provider_error.as_ref().map(|payload| payload.message.clone()),
latest_provider_error_provider: latest_provider_error.as_ref().map(|payload| payload.provider.clone()),
latest_provider_error_model: latest_provider_error.as_ref().map(|payload| payload.model.clone()),
latest_provider_error_note: latest_provider_error
    .as_ref()
    .and_then(|payload| non_empty_string(payload.operator_note.clone())),
```

**Step 6: Run focused app tests**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: project normalized provider errors in app diagnostics"
```

## Task 4: Map Normalized Provider Errors Through Proto, gRPC, CLI, And TUI

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write the failing proto and formatter tests**

In `crates/zen-agent-proto/tests/proto_smoke.rs`, extend the diagnostics reply smoke:

```rust
let reply = GetSessionDiagnosticsReply {
    latest_provider_error_category: "timeout".to_owned(),
    latest_provider_error_message: "provider request timed out".to_owned(),
    latest_provider_error_provider: "openai-compatible".to_owned(),
    latest_provider_error_model: "qwen2.5-coder".to_owned(),
    latest_provider_error_note:
        "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
    ..Default::default()
};
assert_eq!(reply.latest_provider_error_model, "qwen2.5-coder");
```

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add:

```rust
#[test]
fn cli_diagnostics_formats_normalized_provider_error_contract() {
    let snapshot = zen_agent_cli::client::SessionDiagnosticsSnapshot {
        latest_provider_error_category: Some("timeout".to_owned()),
        latest_provider_error_message: Some("provider request timed out".to_owned()),
        latest_provider_error_provider: Some("openai-compatible".to_owned()),
        latest_provider_error_model: Some("qwen2.5-coder".to_owned()),
        latest_provider_error_note: Some(
            "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
        ),
        ..zen_agent_cli::client::SessionDiagnosticsSnapshot::empty_for_test()
    };

    let rendered = zen_agent_cli::format_diagnostics(&snapshot);
    assert!(rendered.contains("provider_error: timeout"));
    assert!(rendered.contains("openai-compatible/qwen2.5-coder"));
    assert!(rendered.contains("timeout_secs"));
}
```

In `bins/zen-agent-tui/tests/tui_smoke.rs`, add:

```rust
#[test]
fn tui_chat_screen_renders_normalized_provider_error_contract() {
    let snapshot = zen_agent_tui::client::ChatWorkflowSnapshot {
        session: session_snapshot("session-1", "IDLE", "ProviderErrorClassified"),
        transcript: transcript_snapshot(
            "session-1",
            vec![("user", "hello"), ("assistant", "stub-error")],
        ),
        latest_task: Some(task_snapshot("task-1", "FAILED")),
        latest_approval: None,
        budget_usage: budget_snapshot("session-1"),
        runtime_events: vec![],
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        memory_write_state: None,
        recovery_projection_state: None,
        latest_compression_summary: None,
        latest_provider_error_category: Some("timeout".to_owned()),
        latest_provider_error_message: Some("provider request timed out".to_owned()),
        latest_provider_error_provider: Some("openai-compatible".to_owned()),
        latest_provider_error_model: Some("qwen2.5-coder".to_owned()),
        latest_provider_error_note: Some(
            "Retry or increase timeout_secs if the provider is healthy.".to_owned(),
        ),
        active_provider: Some("openai-compatible".to_owned()),
        active_model: Some("qwen2.5-coder".to_owned()),
        active_streaming_state: Some("supported".to_owned()),
        active_streaming_unsupported_reason: None,
        active_tool_calls_state: Some("supported".to_owned()),
        active_tool_calls_unsupported_reason: None,
        active_max_context_units: Some(32_000),
        latest_tool_name: String::new(),
        latest_tool_outcome: String::new(),
        latest_tool_contract_kind: String::new(),
        latest_tool_not_executed: false,
        latest_tool_message: String::new(),
    };

    let rendered = zen_agent_tui::ui::render_chat_workflow_to_string(&snapshot, 160, 30);
    assert!(rendered.contains("provider_error"));
    assert!(rendered.contains("qwen2.5-coder"));
    assert!(rendered.contains("timeout_secs"));
}
```

**Step 2: Run the focused tests and verify they fail**

Run:

```bash
cargo test -p zen-agent-proto diagnostics_reply_carries_active_provider_metadata -q
cargo test -p zen-agent-cli cli_diagnostics_formats_normalized_provider_error_contract -q
cargo test -p zen-agent-tui tui_chat_screen_renders_normalized_provider_error_contract -q
```

Expected: FAIL because provider/model/note fields do not exist in diagnostics snapshots yet.

**Step 3: Extend diagnostics proto without renumbering existing fields**

In `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`, append to `GetSessionDiagnosticsReply`:

```proto
string latest_provider_error_provider = 31;
string latest_provider_error_model = 32;
string latest_provider_error_note = 33;
```

Keep fields `17` and `18` (`latest_provider_error_category/message`) unchanged.

**Step 4: Map normalized provider errors in service gRPC**

In `bins/zen-agent-service/src/grpc.rs`, when building `GetSessionDiagnosticsReply`, add:

```rust
latest_provider_error_provider: snapshot
    .latest_provider_error_provider
    .unwrap_or_default(),
latest_provider_error_model: snapshot
    .latest_provider_error_model
    .unwrap_or_default(),
latest_provider_error_note: snapshot
    .latest_provider_error_note
    .unwrap_or_default(),
```

Then add one helper for direct prompt failures:

```rust
fn map_normalized_provider_status(
    error: &zen_agent_domain::NormalizedProviderError,
) -> tonic::Status {
    match error.category.as_str() {
        "auth_missing" | "auth_rejected" => tonic::Status::unauthenticated(error.message.clone()),
        "timeout" => tonic::Status::deadline_exceeded(error.message.clone()),
        "http_error" => tonic::Status::unavailable(error.message.clone()),
        "unsupported_capability" => tonic::Status::failed_precondition(error.message.clone()),
        "schema_mismatch" => tonic::Status::data_loss(error.message.clone()),
        _ => tonic::Status::internal(error.message.clone()),
    }
}
```

Update `map_submit_prompt_error`:

```rust
if let Some(normalized) = error.downcast_ref::<zen_agent_domain::NormalizedProviderError>() {
    return map_normalized_provider_status(normalized);
}
```

Rule: do not special-case provider categories by parsing `error.to_string()` inside gRPC after this step. The app/runtime should already be handing the typed contract back up the stack.

**Step 5: Extend CLI and TUI diagnostics snapshots**

In `bins/zen-agent-cli/src/client.rs` and `bins/zen-agent-tui/src/client.rs`, add:

```rust
pub latest_provider_error_provider: Option<String>,
pub latest_provider_error_model: Option<String>,
pub latest_provider_error_note: Option<String>,
```

Populate them from gRPC:

```rust
latest_provider_error_provider: non_empty(reply.latest_provider_error_provider),
latest_provider_error_model: non_empty(reply.latest_provider_error_model),
latest_provider_error_note: non_empty(reply.latest_provider_error_note),
```

Also update `empty_for_test()` and `ChatWorkflowSnapshot` in TUI so test fixtures remain compile-clean.

**Step 6: Render the normalized provider error contract**

In `bins/zen-agent-cli/src/lib.rs`, replace the current provider-error line with a structured summary:

```rust
let provider_error = match (
    snapshot.latest_provider_error_category.as_deref(),
    snapshot.latest_provider_error_provider.as_deref(),
    snapshot.latest_provider_error_model.as_deref(),
    snapshot.latest_provider_error_message.as_deref(),
    snapshot.latest_provider_error_note.as_deref(),
) {
    (Some(category), Some(provider), Some(model), Some(message), Some(note)) => {
        format!("{category} {provider}/{model} {message} | {note}")
    }
    (Some(category), _, _, Some(message), _) => format!("{category} {message}"),
    (Some(category), _, _, None, _) => category.to_owned(),
    _ => String::new(),
};
lines.push(format!("provider_error: {provider_error}"));
```

In `bins/zen-agent-tui/src/ui.rs`, update diagnostics and chat workflow rendering to include one dedicated line:

```rust
provider_error: {category} {provider}/{model} | {message} | {note}
```

Keep the existing active provider/model capability summary line; M3 augments error visibility, it does not replace M2 metadata rendering.

**Step 7: Strengthen service smoke for direct RPC status and diagnostics**

In `bins/zen-agent-service/tests/provider_profile_smoke.rs`, in `unsupported_capability_is_classified_in_diagnostics`, add:

```rust
assert_eq!(error.code(), tonic::Code::FailedPrecondition);
assert_eq!(inspected.latest_provider_error_provider, "stub");
assert_eq!(inspected.latest_provider_error_model, "stub-alt");
assert!(inspected
    .latest_provider_error_note
    .contains("supports the requested capability"));
```

This locks both the direct `SubmitPrompt` RPC code and the persisted diagnostics projection.

**Step 8: Run focused cross-layer tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/provider_profile_smoke.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: surface normalized provider errors across control plane"
```

## Task 5: Final M3 Verification And Roadmap Backlink

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- Optional Modify: `bins/zen-agent-service/tests/openai_compatible_service_smoke.rs`
- Test: commands below

**Step 1: Run the required M3 evidence**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 2: Run optional OpenAI-compatible service regression**

Run if time allows:

```bash
cargo test -p zen-agent-service --test openai_compatible_service_smoke -q
```

Expected: PASS. If it fails for unrelated startup/setup reasons, record the exact failing test and do not expand M3 scope beyond provider error normalization.

**Step 3: Add the roadmap backlink**

Under `V0.3.2-M3` in `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`, add:

```markdown
**实施计划：**

- [2026-05-07-v0-3-2-m3-provider-error-normalization-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-07-v0-3-2-m3-provider-error-normalization-implementation-plan.md)
```

Do not mark `M3` complete in the roadmap until the full test evidence above has passed during implementation.

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
git commit -m "docs: link v0.3.2 m3 provider error plan"
```

## Acceptance Criteria

- `OpenAiCompatibleChatModel` returns a shared normalized provider error contract for auth, timeout, HTTP, and schema mismatch failures instead of ad-hoc prefix-only strings.
- Unsupported capability preflight uses the same normalized provider error contract as adapter-driven failures.
- `ProviderErrorClassifiedPayload` persists `provider`, `model`, `category`, `message`, and `operator_note`, and older persisted payloads still deserialize.
- App diagnostics project the latest provider error provider/model/category/message/operator-note tuple from runtime events without re-parsing the same event multiple times.
- `SubmitPrompt` gRPC returns stable provider-related status codes (`Unauthenticated`, `DeadlineExceeded`, `Unavailable`, `FailedPrecondition`, `DataLoss`, or `Internal`) based on the normalized provider error contract.
- CLI and TUI diagnostics render the same normalized provider error contract without inventing local provider truth or reclassifying provider failures independently.
- Unknown provider failures remain visible under `unknown_provider_error` and preserve the original message plus a deterministic operator note.
- Required M3 evidence passes:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```
