use anyhow::Result;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    provider_control_client::ProviderControlClient, session_control_client::SessionControlClient,
    CheckProviderProfileRequest, CreateProviderProfileRequest, GetProviderStatusRequest,
    GetReadinessRequest, GetSessionDiagnosticsRequest, ListExternalSourceTrustPoliciesRequest,
    ListModelsRequest, ListProviderProfilesRequest, StartSessionRequest, SubmitPromptRequest,
    SwitchModelRequest, SwitchProviderProfileRequest,
};

static ENV_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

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

    let switched = client
        .switch_model(SwitchModelRequest {
            model: "stub-alt".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(switched.previous_model, "stub");
    let status = switched.status.expect("status");
    assert_eq!(status.active_model, "stub-alt");
    assert_eq!(status.tool_calls_state, "unsupported");
    assert_eq!(status.streaming_state, "supported");
    assert_eq!(status.max_context_units, Some(4_000));
    assert_eq!(
        status.tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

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
    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let _ = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let inspected = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();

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
            && event
                .payload_json
                .contains("\"tool_calls_state\":\"unsupported\"")
            && event
                .payload_json
                .contains("\"tool_calls_unsupported_reason\":\"model_unsupported\"")
            && event.payload_json.contains("\"max_context_units\":4000")
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn unsupported_capability_is_classified_in_diagnostics() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;
    provider
        .switch_model(SwitchModelRequest {
            model: "stub-alt".to_owned(),
        })
        .await?;

    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let error = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello unsupported".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await
        .expect_err("stub-alt should reject tool capability path");
    assert_eq!(error.code(), tonic::Code::FailedPrecondition);
    assert!(error
        .message()
        .contains("tool calls unsupported for active model"));

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let inspected = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();

    assert_eq!(
        inspected.latest_provider_error_category,
        "unsupported_capability"
    );
    assert_eq!(inspected.latest_provider_error_provider, "stub");
    assert_eq!(inspected.latest_provider_error_model, "stub-alt");
    assert!(inspected
        .latest_provider_error_note
        .contains("requested capability"));
    assert_eq!(inspected.active_model, "stub-alt");
    assert!(inspected.runtime_events.iter().any(|event| {
        event.event_type == "ProviderErrorClassified"
            && event
                .payload_json
                .contains("\"category\":\"unsupported_capability\"")
            && event.payload_json.contains("\"operator_note\"")
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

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
    assert!(error
        .message()
        .contains("requested model is not configured"));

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

#[tokio::test]
async fn default_provider_profile_reconciles_service_json_chat_model_on_restart() -> Result<()> {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("ZEN_AGENT_TEST_RECONCILE_KEY", "sk-reconcile-test");
    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-provider-profile-reconcile-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;

    write_openai_compatible_service_config(
        &layout.service_config_path,
        "model-old",
        &[
            ("model-old", "Model Old", 8_000, true),
            ("model-old-alt", "Model Old Alt", 4_000, false),
        ],
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_service_from_layout(&layout).await?;
    let mut client = ProviderControlClient::connect(endpoint).await?;
    let status = client
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status");
    assert_eq!(status.active_model, "model-old");
    let _ = shutdown_tx.send(());
    server_task.await??;

    write_openai_compatible_service_config(
        &layout.service_config_path,
        "model-new",
        &[
            ("model-new", "Model New", 8_000, true),
            ("model-new-alt", "Model New Alt", 4_000, false),
        ],
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_service_from_layout(&layout).await?;
    let mut client = ProviderControlClient::connect(endpoint).await?;
    let status = client
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status after restart");
    assert_eq!(
        status.active_model, "model-new",
        "active provider profile must reconcile to service.json chat_model after restart"
    );

    let list = client.list_models(ListModelsRequest {}).await?.into_inner();
    assert_eq!(list.active_model, "model-new");
    assert!(list.models.iter().any(|model| model.model == "model-new"));
    assert!(list
        .models
        .iter()
        .any(|model| model.model == "model-new-alt"));
    assert!(
        !list.models.iter().any(|model| model.model == "model-old"),
        "stale models from pre-reconcile profile must not remain"
    );

    let profiles = client
        .list_provider_profiles(ListProviderProfilesRequest {})
        .await?
        .into_inner();
    assert_eq!(profiles.active_profile_name, "default");
    let default = profiles
        .profiles
        .iter()
        .find(|profile| profile.profile_name == "default")
        .expect("default profile");
    assert_eq!(default.active_model, "model-new");

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_RECONCILE_KEY");
    Ok(())
}

#[tokio::test]
async fn provider_control_lists_creates_and_switches_named_profiles() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    let list = provider
        .list_provider_profiles(ListProviderProfilesRequest {})
        .await?
        .into_inner();
    assert_eq!(list.active_profile_name, "default");
    assert!(list
        .profiles
        .iter()
        .any(|profile| profile.profile_name == "default"));

    let created = provider
        .create_provider_profile(CreateProviderProfileRequest {
            profile_json: serde_json::json!({
                "profile_name": "backup-stub",
                "provider": "stub",
                "api_format": "stub",
                "auth_source": "none",
                "default_model": "stub",
                "active_model": "stub-alt",
                "allowed_models": [
                    {"model":"stub","display_name":"Stub","max_context_units":8000,"supports_tools":true,"supports_streaming":true},
                    {"model":"stub-alt","display_name":"Stub Alt","max_context_units":4000,"supports_tools":false,"supports_streaming":true}
                ],
                "max_context_units": 4000,
                "auto_compact_threshold": 3000
            })
            .to_string(),
        })
        .await?
        .into_inner()
        .profile
        .expect("created profile");
    assert_eq!(created.profile_name, "backup-stub");
    assert_eq!(created.active_model, "stub-alt");

    let switched = provider
        .switch_provider_profile(SwitchProviderProfileRequest {
            profile_name: "backup-stub".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(switched.previous_profile_name, "default");
    assert_eq!(
        switched.profile.expect("profile").profile_name,
        "backup-stub"
    );

    let status = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("status");
    assert_eq!(status.active_model, "stub-alt");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn anthropic_provider_profile_switch_builds_runtime_model() -> Result<()> {
    let _env_guard = ENV_LOCK.lock().await;
    std::env::set_var("ZEN_AGENT_TEST_ANTHROPIC_API_KEY", "sk-ant-service-secret");

    let captured = Arc::new(Mutex::new(Vec::new()));
    let anthropic = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{
              "id":"msg_service",
              "type":"message",
              "role":"assistant",
              "content":[{"type":"text","text":"anthropic-runtime-ok"}],
              "stop_reason":"end_turn"
            }"#,
        )],
        captured.clone(),
    )
    .await?;
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    provider
        .create_provider_profile(CreateProviderProfileRequest {
            profile_json: serde_json::json!({
                "profile_name": "anthropic-runtime",
                "provider": "anthropic",
                "api_format": "anthropic_compatible",
                "auth_source": "credential_ref",
                "credential_ref": "ZEN_AGENT_TEST_ANTHROPIC_API_KEY",
                "base_url": anthropic.base_url(),
                "api_version": "2023-06-01",
                "default_model": "claude-sonnet-4-5",
                "active_model": "claude-sonnet-4-5",
                "allowed_models": [
                    {
                        "model": "claude-sonnet-4-5",
                        "display_name": "Claude Sonnet 4.5",
                        "max_context_units": 200000,
                        "supports_tools": true,
                        "supports_streaming": false,
                        "streaming_unsupported_reason": "provider_runtime.streaming_not_enabled"
                    }
                ],
                "tool_calls_state": "supported",
                "streaming_state": "unsupported",
                "streaming_unsupported_reason": "provider_runtime.streaming_not_enabled",
                "max_context_units": 200000,
                "auto_compact_threshold": 150000
            })
            .to_string(),
        })
        .await?;
    provider
        .switch_provider_profile(SwitchProviderProfileRequest {
            profile_name: "anthropic-runtime".to_owned(),
        })
        .await?;

    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let reply = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "service hello".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    assert_eq!(reply.assistant_text, "anthropic-runtime-ok");
    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/messages");
    assert_eq!(requests[0].header("anthropic-version"), Some("2023-06-01"));
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["model"], "claude-sonnet-4-5");

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let inspected = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();
    assert!(!format!("{inspected:?}").contains("sk-ant-service-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_ANTHROPIC_API_KEY");
    Ok(())
}

#[tokio::test]
async fn anthropic_provider_check_records_latest_redacted_evidence() -> Result<()> {
    let _env_guard = ENV_LOCK.lock().await;
    std::env::set_var("ZEN_AGENT_TEST_ANTHROPIC_API_KEY", "sk-ant-service-secret");

    let captured = Arc::new(Mutex::new(Vec::new()));
    let anthropic = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{
              "id":"msg_check",
              "type":"message",
              "role":"assistant",
              "content":[{"type":"text","text":"provider-check-ok"}],
              "stop_reason":"end_turn"
            }"#,
        )],
        captured.clone(),
    )
    .await?;
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    provider
        .create_provider_profile(CreateProviderProfileRequest {
            profile_json: serde_json::json!({
                "profile_name": "anthropic-runtime",
                "provider": "anthropic",
                "api_format": "anthropic_compatible",
                "auth_source": "credential_ref",
                "credential_ref": "ZEN_AGENT_TEST_ANTHROPIC_API_KEY",
                "base_url": anthropic.base_url(),
                "api_version": "2023-06-01",
                "default_model": "claude-sonnet-4-5",
                "active_model": "claude-sonnet-4-5",
                "allowed_models": [
                    {
                        "model": "claude-sonnet-4-5",
                        "display_name": "Claude Sonnet 4.5",
                        "max_context_units": 200000,
                        "supports_tools": true,
                        "supports_streaming": false,
                        "streaming_unsupported_reason": "provider_runtime.streaming_not_enabled"
                    }
                ],
                "tool_calls_state": "supported",
                "streaming_state": "unsupported",
                "streaming_unsupported_reason": "provider_runtime.streaming_not_enabled",
                "max_context_units": 200000,
                "auto_compact_threshold": 150000
            })
            .to_string(),
        })
        .await?;
    provider
        .switch_provider_profile(SwitchProviderProfileRequest {
            profile_name: "anthropic-runtime".to_owned(),
        })
        .await?;

    let evidence = provider
        .check_provider_profile(CheckProviderProfileRequest {
            profile_name: Some("anthropic-runtime".to_owned()),
        })
        .await?
        .into_inner()
        .evidence
        .expect("provider check evidence");

    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/messages");
    assert_eq!(requests[0].header("anthropic-version"), Some("2023-06-01"));

    assert_eq!(evidence.provider, "anthropic");
    assert_eq!(evidence.provider_family, "anthropic");
    assert_eq!(evidence.api_format, "anthropic_compatible");
    assert_eq!(evidence.api_version.as_deref(), Some("2023-06-01"));
    assert_eq!(evidence.status, "ready");
    assert_eq!(evidence.reason_code, "provider.anthropic.check.ready");
    assert_eq!(evidence.redaction_marker, "secret_redacted");
    assert!(!format!("{evidence:?}").contains("sk-ant-service-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_ANTHROPIC_API_KEY");
    Ok(())
}

#[tokio::test]
async fn openai_compatible_provider_check_uses_its_own_format_and_reason_codes() -> Result<()> {
    let _env_guard = ENV_LOCK.lock().await;
    std::env::set_var("ZEN_AGENT_TEST_RECONCILE_KEY", "sk-openai-service-secret");

    let captured = Arc::new(Mutex::new(Vec::new()));
    let openai = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"provider-check-ok"}}]}"#,
        )],
        captured.clone(),
    )
    .await?;

    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-provider-check-openai-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    write_service_config(
        &layout.service_config_path,
        "openai-compatible",
        Some(&format!("{}/v1", openai.base_url())),
        "gpt-check",
        "ZEN_AGENT_TEST_RECONCILE_KEY",
        &[("gpt-check", "GPT Check", 8_000, true)],
    )?;
    let (endpoint, shutdown_tx, server_task) = spawn_service_from_layout(&layout).await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    let evidence = provider
        .check_provider_profile(CheckProviderProfileRequest { profile_name: None })
        .await?
        .into_inner()
        .evidence
        .expect("provider check evidence");

    assert_eq!(evidence.api_format, "openai_compatible");
    assert_eq!(
        evidence.status, "ready",
        "openai_compatible is a supported format; got {evidence:?}"
    );
    assert_eq!(
        evidence.reason_code, "provider.openai_compatible.check.ready",
        "check must report its own family, not provider.anthropic.*"
    );
    assert!(
        !evidence.message.contains("unsupported provider api_format"),
        "openai_compatible must never be reported as unsupported, got: {}",
        evidence.message
    );

    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1, "check must actually reach the provider");
    assert_eq!(requests[0].path, "/v1/chat/completions");
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer sk-openai-service-secret")
    );
    assert!(!format!("{evidence:?}").contains("sk-openai-service-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_RECONCILE_KEY");
    Ok(())
}

#[tokio::test]
async fn provider_status_surfaces_the_latest_check_of_the_active_profile() -> Result<()> {
    let _env_guard = ENV_LOCK.lock().await;
    std::env::set_var(
        "ZEN_AGENT_TEST_STATUS_SURFACE_KEY",
        "sk-status-surface-secret",
    );

    let captured = Arc::new(Mutex::new(Vec::new()));
    let openai = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"provider-check-ok"}}]}"#,
        )],
        captured.clone(),
    )
    .await?;

    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-provider-status-surface-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    write_service_config(
        &layout.service_config_path,
        "openai-compatible",
        Some(&format!("{}/v1", openai.base_url())),
        "gpt-check",
        "ZEN_AGENT_TEST_STATUS_SURFACE_KEY",
        &[("gpt-check", "GPT Check", 8_000, true)],
    )?;
    let (endpoint, shutdown_tx, server_task) = spawn_service_from_layout(&layout).await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    let before = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("provider status");
    assert_eq!(
        before.latest_provider_check_status, "",
        "no check has been recorded yet"
    );

    let evidence = provider
        .check_provider_profile(CheckProviderProfileRequest {
            profile_name: Some("default".to_owned()),
        })
        .await?
        .into_inner()
        .evidence
        .expect("provider check evidence");
    assert_eq!(evidence.status, "ready");

    let after = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("provider status");
    assert_eq!(
        after.latest_provider_check_status, "ready",
        "provider status must surface the latest check recorded for the active profile"
    );
    assert_eq!(
        after.latest_provider_check_reason, "provider.openai_compatible.check.ready",
        "the surfaced reason code must be the recorded one"
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_STATUS_SURFACE_KEY");
    Ok(())
}

#[tokio::test]
async fn readiness_reports_active_provider_profile_and_context_threshold() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let readiness = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: None,
            prompt_text: String::new(),
            skill_names: vec![],
            shell_command: String::new(),
            path: String::new(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("readiness");

    let profile = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "provider_profile.active")
        .expect("profile readiness");
    assert_eq!(profile.category, "provider");
    assert!(profile
        .evidence_json
        .contains("\"active_profile_name\":\"default\""));
    assert!(profile.evidence_json.contains("\"auto_compact_threshold\""));
    assert!(profile.evidence_json.contains("\"side_effects\":\"none\""));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[derive(Debug, Clone)]
struct CapturedRequest {
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl CapturedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

#[derive(Debug, Clone)]
struct HttpResponseSpec {
    status_code: u16,
    body: String,
    delay: Duration,
}

impl HttpResponseSpec {
    fn json(status_code: u16, body: &str) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
            delay: Duration::from_millis(0),
        }
    }
}

struct TestHttpServer {
    base_url: String,
}

impl TestHttpServer {
    async fn spawn(
        responses: Vec<HttpResponseSpec>,
        captured: Arc<Mutex<Vec<CapturedRequest>>>,
    ) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let response_specs = Arc::new(Mutex::new(responses));

        tokio::spawn(async move {
            loop {
                let (mut socket, _) = match listener.accept().await {
                    Ok(value) => value,
                    Err(_) => break,
                };
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let header_end;
                loop {
                    let read = match socket.read(&mut chunk).await {
                        Ok(read) => read,
                        Err(_) => return,
                    };
                    if read == 0 {
                        return;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }

                let header_text = String::from_utf8_lossy(&buffer[..header_end]);
                let (path, headers, content_length) = parse_headers(&header_text);
                while buffer.len() < header_end + content_length {
                    let read = match socket.read(&mut chunk).await {
                        Ok(read) => read,
                        Err(_) => return,
                    };
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }

                captured.lock().await.push(CapturedRequest {
                    path,
                    headers,
                    body: buffer[header_end..header_end + content_length].to_vec(),
                });

                let spec = {
                    let mut guard = response_specs.lock().await;
                    if guard.is_empty() {
                        return;
                    }
                    guard.remove(0)
                };
                if !spec.delay.is_zero() {
                    tokio::time::sleep(spec.delay).await;
                }
                let status_text = match spec.status_code {
                    200 => "OK",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    403 => "Forbidden",
                    429 => "Too Many Requests",
                    502 => "Bad Gateway",
                    _ => "Error",
                };
                let response = format!(
                    "HTTP/1.1 {} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    spec.status_code,
                    status_text,
                    spec.body.len(),
                    spec.body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });

        Ok(Self {
            base_url: format!("http://{addr}"),
        })
    }

    fn base_url(&self) -> String {
        self.base_url.clone()
    }
}

fn parse_headers(header_text: &str) -> (String, HashMap<String, String>, usize) {
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or_default();
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    let mut headers = HashMap::new();
    let mut content_length = 0;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_owned();
        if name == "content-length" {
            content_length = value.parse::<usize>().unwrap_or(0);
        }
        headers.insert(name, value);
    }
    (path, headers, content_length)
}

#[tokio::test]
async fn readiness_reports_provider_profile_trust_policy_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let readiness = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: None,
            prompt_text: String::new(),
            skill_names: vec![],
            shell_command: String::new(),
            path: String::new(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("readiness");
    let provider_profile = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "provider_profile.active")
        .expect("provider profile readiness");
    let trust = readiness
        .checks
        .iter()
        .find(|check| check.check_id == "external_source_trust.policy")
        .expect("trust readiness");

    assert!(provider_profile.evidence_json.contains("trust_policy_ref"));
    assert!(trust.evidence_json.contains("provider.default"));
    assert!(trust.evidence_json.contains("\"side_effects\":\"none\""));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn trust_policy_operator_surface_lists_service_owned_provider_policy() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let policies = diagnostics
        .list_external_source_trust_policies(ListExternalSourceTrustPoliciesRequest {})
        .await?
        .into_inner()
        .policies;
    let provider = policies
        .iter()
        .find(|policy| policy.source_id == "provider.default")
        .expect("provider trust policy");

    assert_eq!(provider.source_kind, "provider");
    assert_eq!(provider.readiness_state, "trusted");
    assert_eq!(provider.diagnostics_visibility, "redacted_summary");
    assert_eq!(provider.secret_injection_mode, "env_reference_only");
    assert!(!format!("{provider:?}").contains("sk-live-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn spawn_provider_profile_service() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-provider-profile-smoke-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    write_stub_service_config(
        &layout.service_config_path,
        "stub",
        &[
            ("stub", "Stub", 8_000, true),
            ("stub-alt", "Stub Alt", 4_000, false),
        ],
    )?;
    spawn_service_from_layout(&layout).await
}

fn write_stub_service_config(
    path: &std::path::Path,
    active_model: &str,
    models: &[(&str, &str, u32, bool)],
) -> Result<()> {
    write_service_config(path, "stub", None, active_model, "OPENAI_API_KEY", models)
}

fn write_openai_compatible_service_config(
    path: &std::path::Path,
    active_model: &str,
    models: &[(&str, &str, u32, bool)],
) -> Result<()> {
    write_service_config(
        path,
        "openai-compatible",
        Some("https://example.test/v1"),
        active_model,
        "ZEN_AGENT_TEST_RECONCILE_KEY",
        models,
    )
}

fn write_service_config(
    path: &std::path::Path,
    provider: &str,
    base_url: Option<&str>,
    active_model: &str,
    api_key_env: &str,
    models: &[(&str, &str, u32, bool)],
) -> Result<()> {
    let models_json = models
        .iter()
        .map(|(model, display_name, max_context_units, supports_tools)| {
            let tool_reason = if *supports_tools {
                "null".to_owned()
            } else {
                "\"model_unsupported\"".to_owned()
            };
            format!(
                r#"{{
        "model":"{model}",
        "display_name":"{display_name}",
        "max_context_units":{max_context_units},
        "supports_tools":{supports_tools},
        "supports_streaming":true,
        "tool_calls_unsupported_reason":{tool_reason},
        "streaming_unsupported_reason":null
      }}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let base_url_json = match base_url {
        Some(url) => format!(r#""{url}""#),
        None => "null".to_owned(),
    };
    std::fs::write(
        path,
        format!(
            r#"{{
  "bind_address":"127.0.0.1:50051",
  "database_url":null,
  "workspace_root":null,
  "auth":{{
    "mode":"local_dev_single_user"
  }},
  "background_scheduler":null,
  "chat_model":{{
    "provider":"{provider}",
    "base_url":{base_url_json},
    "model":"{active_model}",
    "api_key_env":"{api_key_env}",
    "timeout_secs":30,
    "capabilities":{{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":null
    }},
    "models":[
      {models_json}
    ]
  }}
}}"#
        ),
    )?;
    Ok(())
}

async fn spawn_service_from_layout(
    layout: &zen_agent_core::LocalProfileLayout,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}
