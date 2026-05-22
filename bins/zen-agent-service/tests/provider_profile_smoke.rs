use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;
use zen_agent_proto::control::{
    CreateProviderProfileRequest, GetProviderStatusRequest, GetReadinessRequest,
    GetSessionDiagnosticsRequest, ListExternalSourceTrustPoliciesRequest, ListModelsRequest,
    ListProviderProfilesRequest, StartSessionRequest, SubmitPromptRequest, SwitchModelRequest,
    SwitchProviderProfileRequest,
    diagnostics_control_client::DiagnosticsControlClient,
    provider_control_client::ProviderControlClient, session_control_client::SessionControlClient,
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
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let _ = session
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello".to_owned(),
            skill_names: vec![],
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
        .start_session(StartSessionRequest {})
        .await?
        .into_inner();
    let error = session
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: "hello unsupported".to_owned(),
            skill_names: vec![],
        })
        .await
        .expect_err("stub-alt should reject tool capability path");
    assert_eq!(error.code(), tonic::Code::FailedPrecondition);
    assert!(
        error
            .message()
            .contains("tool calls unsupported for active model")
    );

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
    assert!(
        inspected
            .latest_provider_error_note
            .contains("requested capability")
    );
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
    assert!(
        error
            .message()
            .contains("requested model is not configured")
    );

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
async fn provider_control_lists_creates_and_switches_named_profiles() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_provider_profile_service().await?;
    let mut provider = ProviderControlClient::connect(endpoint.clone()).await?;

    let list = provider
        .list_provider_profiles(ListProviderProfilesRequest {})
        .await?
        .into_inner();
    assert_eq!(list.active_profile_name, "default");
    assert!(
        list.profiles
            .iter()
            .any(|profile| profile.profile_name == "default")
    );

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
    assert!(
        profile
            .evidence_json
            .contains("\"active_profile_name\":\"default\"")
    );
    assert!(profile.evidence_json.contains("\"auto_compact_threshold\""));
    assert!(profile.evidence_json.contains("\"side_effects\":\"none\""));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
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
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50051",
  "database_url":null,
  "workspace_root":null,
  "background_scheduler":null,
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
      "unsupported_feature_reason":null
    },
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
        "model":"stub-alt",
        "display_name":"Stub Alt",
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

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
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
