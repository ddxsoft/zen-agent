use anyhow::Result;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex};
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, StartSessionRequest, SubmitPromptRequest,
};

#[tokio::test]
async fn service_defaults_to_stub_model_when_profile_uses_stub() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_config(zen_agent_service::config::ResolvedServiceConfig {
            feishu: None,
            auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
            mobile_http: None,
            local_workbench: None,
            web_retrieval: None,
            subagents: Default::default(),
            semantic_memory: Default::default(),
            history_evidence: Default::default(),
            knowledge_feedback: Default::default(),
            bind_address: "127.0.0.1:0".parse()?,
            database_url: temp_sqlite_database_url("stub-default"),
            profile_dir: std::env::temp_dir().join("zen-agent-openai-service-stub"),
            workspace_root: std::env::temp_dir().join("zen-agent-openai-service-stub-workspace"),
            sandbox: None,
            approval: None,
            scheduler: zen_agent_service::config::default_scheduler_config(),
            background_scheduler_enabled:
                zen_agent_service::config::default_background_scheduler_enabled(),
            background_scheduler_tick_interval_ms:
                zen_agent_service::config::default_background_scheduler_tick_interval_ms(),
            channel_delivery_ticker_enabled:
                zen_agent_service::config::default_channel_delivery_ticker_enabled(),
            channel_delivery_tick_interval_ms:
                zen_agent_service::config::default_channel_delivery_tick_interval_ms(),
            channel_delivery_tick_batch_limit:
                zen_agent_service::config::default_channel_delivery_tick_batch_limit(),
            channel_delivery_ticker_adapter_ids:
                zen_agent_service::config::default_channel_delivery_ticker_adapter_ids(),
            channel_delivery_worker_lease_enabled:
                zen_agent_service::config::default_channel_delivery_worker_lease_enabled(),
            channel_delivery_worker_lease_ttl_ms:
                zen_agent_service::config::default_channel_delivery_worker_lease_ttl_ms(),
            channel_delivery_worker_holder_id:
                zen_agent_service::config::default_channel_delivery_worker_holder_id(),
            channel_streaming: zen_agent_service::config::ResolvedChannelStreamingConfig {
                enabled: zen_agent_service::config::default_channel_streaming_enabled(),
                stream_update_interval_ms:
                    zen_agent_service::config::default_channel_stream_update_interval_ms(),
                stream_min_chars_delta:
                    zen_agent_service::config::default_channel_stream_min_chars_delta(),
                edit_failure_threshold:
                    zen_agent_service::config::default_channel_stream_edit_failure_threshold(),
            },
            memory_deposition_policy: Default::default(),
            max_model_tool_turns: zen_agent_service::config::default_max_model_tool_turns(),
            session_tool_budget: None,
            skill_discovery_tools_enabled: true,
            plan_mode_default: false,
            skill_daily_use_ui_enabled: false,
            skill_proposal_creation_enabled: true,
            session_skill_prompt_inheritance_enabled: true,
            session_skill_cleanup_enabled: true,
            session_skill_cleanup_interval_secs: 60,
            session_skill_proposal_retention_secs: 604_800,
            session_skill_cleanup_batch_limit: 100,
            llm_compaction_policy: Default::default(),
            llm_compaction_breaker_policy: Default::default(),
            calibration_rollout_policy: None,
            semantic_fold_runtime_config: Default::default(),
            chat_model: zen_agent_service::config::ResolvedChatModelConfig::stub_default(),
        })
        .await?;

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    assert_eq!(reply.assistant_text, "stub-echo: hello world");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn service_uses_openai_compatible_model_for_grpc_submit_prompt() -> Result<()> {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let provider = TestHttpServer::spawn(
        vec![HttpResponseSpec::json(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"real-echo: service hello"}}]}"#,
        )],
        captured.clone(),
    )
    .await?;
    let env_name = format!("ZEN_AGENT_TEST_API_KEY_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env_name, "service-test-key");

    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_config(zen_agent_service::config::ResolvedServiceConfig {
            feishu: None,
            auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
            mobile_http: None,
            local_workbench: None,
            web_retrieval: None,
            subagents: Default::default(),
            semantic_memory: Default::default(),
            history_evidence: Default::default(),
            knowledge_feedback: Default::default(),
            bind_address: "127.0.0.1:0".parse()?,
            database_url: temp_sqlite_database_url("openai-compatible"),
            profile_dir: std::env::temp_dir().join("zen-agent-openai-service-real"),
            workspace_root: std::env::temp_dir().join("zen-agent-openai-service-real-workspace"),
            sandbox: None,
            approval: None,
            scheduler: zen_agent_service::config::default_scheduler_config(),
            background_scheduler_enabled:
                zen_agent_service::config::default_background_scheduler_enabled(),
            background_scheduler_tick_interval_ms:
                zen_agent_service::config::default_background_scheduler_tick_interval_ms(),
            channel_delivery_ticker_enabled:
                zen_agent_service::config::default_channel_delivery_ticker_enabled(),
            channel_delivery_tick_interval_ms:
                zen_agent_service::config::default_channel_delivery_tick_interval_ms(),
            channel_delivery_tick_batch_limit:
                zen_agent_service::config::default_channel_delivery_tick_batch_limit(),
            channel_delivery_ticker_adapter_ids:
                zen_agent_service::config::default_channel_delivery_ticker_adapter_ids(),
            channel_delivery_worker_lease_enabled:
                zen_agent_service::config::default_channel_delivery_worker_lease_enabled(),
            channel_delivery_worker_lease_ttl_ms:
                zen_agent_service::config::default_channel_delivery_worker_lease_ttl_ms(),
            channel_delivery_worker_holder_id:
                zen_agent_service::config::default_channel_delivery_worker_holder_id(),
            channel_streaming: zen_agent_service::config::ResolvedChannelStreamingConfig {
                enabled: zen_agent_service::config::default_channel_streaming_enabled(),
                stream_update_interval_ms:
                    zen_agent_service::config::default_channel_stream_update_interval_ms(),
                stream_min_chars_delta:
                    zen_agent_service::config::default_channel_stream_min_chars_delta(),
                edit_failure_threshold:
                    zen_agent_service::config::default_channel_stream_edit_failure_threshold(),
            },
            memory_deposition_policy: Default::default(),
            max_model_tool_turns: zen_agent_service::config::default_max_model_tool_turns(),
            session_tool_budget: None,
            skill_discovery_tools_enabled: true,
            plan_mode_default: false,
            skill_daily_use_ui_enabled: false,
            skill_proposal_creation_enabled: true,
            session_skill_prompt_inheritance_enabled: true,
            session_skill_cleanup_enabled: true,
            session_skill_cleanup_interval_secs: 60,
            session_skill_proposal_retention_secs: 604_800,
            session_skill_cleanup_batch_limit: 100,
            llm_compaction_policy: Default::default(),
            llm_compaction_breaker_policy: Default::default(),
            calibration_rollout_policy: None,
            semantic_fold_runtime_config: Default::default(),
            chat_model: zen_agent_service::config::ResolvedChatModelConfig::openai_compatible(
                provider.base_url(),
                "gpt-4.1-mini".to_owned(),
                env_name.clone(),
                5,
                zen_agent_service::config::ResolvedProviderCapability {
                    streaming: false,
                    tool_calls: true,
                    max_context_units: Some(8_000),
                    unsupported_feature_reason: None,
                },
                vec![zen_agent_service::config::ResolvedModelEntry {
                    model: "gpt-4.1-mini".to_owned(),
                    display_name: "gpt-4.1-mini".to_owned(),
                    max_context_units: Some(8_000),
                    supports_tools: true,
                    supports_streaming: false,
                    timeout_secs: None,
                    stream_idle_timeout_secs: None,
                    tool_calls_state: "supported".to_owned(),
                    tool_calls_unsupported_reason: None,
                    streaming_state: "unsupported".to_owned(),
                    streaming_unsupported_reason: Some("provider_unsupported".to_owned()),
                }],
            ),
        })
        .await?;

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "service hello".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    assert_eq!(reply.assistant_text, "real-echo: service hello");
    let requests = captured.lock().await.clone();
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body)?;
    assert_eq!(body["model"], "gpt-4.1-mini");

    std::env::remove_var(&env_name);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn service_rejects_real_model_without_api_key_env_value() -> Result<()> {
    let env_name = format!(
        "ZEN_AGENT_TEST_MISSING_KEY_{}",
        uuid::Uuid::new_v4().simple()
    );
    std::env::remove_var(&env_name);

    let error = spawn_service_with_config(zen_agent_service::config::ResolvedServiceConfig {
        feishu: None,
        auth: Some(zen_agent_core::AuthProfileConfig::local_dev()),
        mobile_http: None,
        local_workbench: None,
        web_retrieval: None,
        subagents: Default::default(),
        semantic_memory: Default::default(),
        history_evidence: Default::default(),
        knowledge_feedback: Default::default(),
        bind_address: "127.0.0.1:0".parse()?,
        database_url: temp_sqlite_database_url("missing-key"),
        profile_dir: std::env::temp_dir().join("zen-agent-openai-service-missing-key"),
        workspace_root: std::env::temp_dir().join("zen-agent-openai-service-missing-key-workspace"),
        sandbox: None,
        approval: None,
        scheduler: zen_agent_service::config::default_scheduler_config(),
        background_scheduler_enabled:
            zen_agent_service::config::default_background_scheduler_enabled(),
        background_scheduler_tick_interval_ms:
            zen_agent_service::config::default_background_scheduler_tick_interval_ms(),
        channel_delivery_ticker_enabled:
            zen_agent_service::config::default_channel_delivery_ticker_enabled(),
        channel_delivery_tick_interval_ms:
            zen_agent_service::config::default_channel_delivery_tick_interval_ms(),
        channel_delivery_tick_batch_limit:
            zen_agent_service::config::default_channel_delivery_tick_batch_limit(),
        channel_delivery_ticker_adapter_ids:
            zen_agent_service::config::default_channel_delivery_ticker_adapter_ids(),
        channel_delivery_worker_lease_enabled:
            zen_agent_service::config::default_channel_delivery_worker_lease_enabled(),
        channel_delivery_worker_lease_ttl_ms:
            zen_agent_service::config::default_channel_delivery_worker_lease_ttl_ms(),
        channel_delivery_worker_holder_id:
            zen_agent_service::config::default_channel_delivery_worker_holder_id(),
        channel_streaming: zen_agent_service::config::ResolvedChannelStreamingConfig {
            enabled: zen_agent_service::config::default_channel_streaming_enabled(),
            stream_update_interval_ms:
                zen_agent_service::config::default_channel_stream_update_interval_ms(),
            stream_min_chars_delta:
                zen_agent_service::config::default_channel_stream_min_chars_delta(),
            edit_failure_threshold:
                zen_agent_service::config::default_channel_stream_edit_failure_threshold(),
        },
        memory_deposition_policy: Default::default(),
        max_model_tool_turns: zen_agent_service::config::default_max_model_tool_turns(),
        session_tool_budget: None,
        skill_discovery_tools_enabled: true,
        plan_mode_default: false,
        skill_daily_use_ui_enabled: false,
        skill_proposal_creation_enabled: true,
        session_skill_prompt_inheritance_enabled: true,
        session_skill_cleanup_enabled: true,
        session_skill_cleanup_interval_secs: 60,
        session_skill_proposal_retention_secs: 604_800,
        session_skill_cleanup_batch_limit: 100,
        llm_compaction_policy: Default::default(),
        llm_compaction_breaker_policy: Default::default(),
        calibration_rollout_policy: None,
        semantic_fold_runtime_config: Default::default(),
        chat_model: zen_agent_service::config::ResolvedChatModelConfig::openai_compatible(
            "http://127.0.0.1:1/v1".to_owned(),
            "gpt-4.1-mini".to_owned(),
            env_name.clone(),
            5,
            zen_agent_service::config::ResolvedProviderCapability {
                streaming: false,
                tool_calls: true,
                max_context_units: Some(8_000),
                unsupported_feature_reason: None,
            },
            vec![zen_agent_service::config::ResolvedModelEntry {
                model: "gpt-4.1-mini".to_owned(),
                display_name: "gpt-4.1-mini".to_owned(),
                max_context_units: Some(8_000),
                supports_tools: true,
                supports_streaming: false,
                timeout_secs: None,
                stream_idle_timeout_secs: None,
                tool_calls_state: "supported".to_owned(),
                tool_calls_unsupported_reason: None,
                streaming_state: "unsupported".to_owned(),
                streaming_unsupported_reason: Some("provider_unsupported".to_owned()),
            }],
        ),
    })
    .await
    .expect_err("missing api key env should fail");

    assert!(error.to_string().contains(&env_name));
    assert!(error.to_string().contains("api key"));
    Ok(())
}

async fn spawn_service_with_config(
    config: zen_agent_service::config::ResolvedServiceConfig,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    std::fs::create_dir_all(&config.profile_dir)?;
    std::fs::create_dir_all(&config.workspace_root)?;
    let _ = zen_agent_service::grpc::ControlPlaneGrpc::new(&config).await?;
    let listener = TcpListener::bind(config.bind_address).await?;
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

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-openai-compatible-service-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[derive(Debug, Clone)]
struct CapturedRequest {
    body: Vec<u8>,
}

#[derive(Debug, Clone)]
struct HttpResponseSpec {
    status_code: u16,
    body: String,
}

impl HttpResponseSpec {
    fn json(status_code: u16, body: &str) -> Self {
        Self {
            status_code,
            body: body.to_owned(),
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
        let responses = Arc::new(Mutex::new(responses));

        tokio::spawn(async move {
            loop {
                let (socket, _) = match listener.accept().await {
                    Ok(value) => value,
                    Err(_) => break,
                };
                if handle_connection(socket, responses.clone(), captured.clone())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });

        Ok(Self {
            base_url: format!("http://{addr}/v1"),
        })
    }

    fn base_url(&self) -> String {
        self.base_url.clone()
    }
}

async fn handle_connection(
    mut socket: TcpStream,
    responses: Arc<Mutex<Vec<HttpResponseSpec>>>,
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
) -> Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let read = socket.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
    }

    let headers = String::from_utf8_lossy(&buffer[..header_end]);
    let content_length = headers
        .lines()
        .find_map(|line| {
            let lower = line.to_ascii_lowercase();
            lower
                .strip_prefix("content-length:")
                .and_then(|value| value.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    while buffer.len() < header_end + content_length {
        let read = socket.read(&mut chunk).await?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }

    captured.lock().await.push(CapturedRequest {
        body: buffer[header_end..header_end + content_length].to_vec(),
    });

    let spec = {
        let mut guard = responses.lock().await;
        if guard.is_empty() {
            return Ok(());
        }
        guard.remove(0)
    };
    let status_text = match spec.status_code {
        200 => "OK",
        401 => "Unauthorized",
        403 => "Forbidden",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {} {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        spec.status_code,
        status_text,
        spec.body.len(),
        spec.body
    );
    socket.write_all(response.as_bytes()).await?;
    Ok(())
}
