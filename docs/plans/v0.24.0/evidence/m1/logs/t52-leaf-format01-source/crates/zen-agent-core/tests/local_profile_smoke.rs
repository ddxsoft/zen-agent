use anyhow::Result;
use std::path::PathBuf;

#[test]
fn capability_taxonomy_exposes_stable_operator_names() {
    assert_eq!(
        zen_agent_core::CapabilityName::Streaming.as_str(),
        "streaming"
    );
    assert_eq!(
        zen_agent_core::CapabilityName::ToolCalls.as_str(),
        "tool_calls"
    );
    assert_eq!(
        zen_agent_core::CapabilityName::MaxContext.as_str(),
        "max_context"
    );
    assert_eq!(
        zen_agent_core::CapabilitySupportState::Supported.as_str(),
        "supported"
    );
    assert_eq!(
        zen_agent_core::CapabilitySupportState::Unsupported.as_str(),
        "unsupported"
    );
    assert_eq!(
        zen_agent_core::CapabilitySupportState::Unknown.as_str(),
        "unknown"
    );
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

#[test]
fn workspace_local_profile_freezes_expected_layout_contract() {
    let root = PathBuf::from("workspace-root");
    let layout = zen_agent_core::LocalProfileLayout::workspace_local(&root);

    assert_eq!(layout.profile_dir, root.join(".zen-agent"));
    assert_eq!(
        layout.state_db_path,
        root.join(".zen-agent").join("state.sqlite3")
    );
    assert_eq!(
        layout.service_config_path,
        root.join(".zen-agent").join("service.json")
    );
    assert_eq!(
        layout.client_config_path,
        root.join(".zen-agent").join("client.json")
    );
}

#[test]
fn initialize_profile_materializes_directories_and_default_config_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let service_config = zen_agent_core::load_service_profile_config(&layout.service_config_path)?
        .expect("service config");

    assert!(layout.profile_dir.exists());
    assert!(layout.service_config_path.exists());
    assert!(layout.client_config_path.exists());
    assert!(layout.state_db_path.parent().expect("state dir").exists());
    assert_eq!(service_config.bind_address, "127.0.0.1:50051");
    assert_eq!(service_config.database_url, None);
    assert_eq!(service_config.workspace_root, None);
    assert!(service_config.sandbox.is_none());
    assert!(service_config.approval.is_none());
    assert!(service_config.background_scheduler.is_none());
    let scheduler = service_config.scheduler.as_ref().expect("scheduler config");
    assert_eq!(scheduler.enabled, Some(true));
    assert_eq!(scheduler.background_jobs.enabled, Some(true));
    assert_eq!(scheduler.background_jobs.interval_ms, Some(100));
    assert_eq!(scheduler.stewardship.enabled, Some(false));
    assert_eq!(service_config.chat_model.provider, "stub");
    assert_eq!(service_config.chat_model.base_url, None);
    assert_eq!(service_config.chat_model.model, None);
    assert_eq!(
        service_config.chat_model.api_key_env.as_deref(),
        Some("OPENAI_API_KEY")
    );
    assert_eq!(service_config.chat_model.timeout_secs, Some(30));
    assert_eq!(
        service_config.chat_model.capabilities,
        Some(zen_agent_core::ProviderCapabilityProfileConfig {
            streaming: true,
            tool_calls: true,
            max_context_units: Some(zen_agent_core::DEFAULT_PROFILE_MAX_CONTEXT_UNITS),
            unsupported_feature_reason: None,
        })
    );
    assert_eq!(service_config.chat_model.models.len(), 1);
    assert_eq!(service_config.chat_model.models[0].model, "stub");
    Ok(())
}

#[test]
fn workspace_local_profile_bootstrap_creates_skills_dir() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    assert!(layout.profile_dir.join("skills").exists());
    Ok(())
}

#[test]
fn service_profile_config_round_trips_llm_compaction_block() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        feishu: None,
        auth: None,
        mobile_http: None,
        web_retrieval: None,
        bind_address: "127.0.0.1:50051".to_owned(),
        database_url: None,
        workspace_root: None,
        background_scheduler: None,
        scheduler: None,
        channel_delivery_ticker: None,
        channel_streaming: None,
        memory_deposition: None,
        semantic_memory: None,
        history_evidence: None,
        knowledge_feedback: None,
        max_model_tool_turns: None,
        session_tool_budget: None,
        llm_compaction: Some(zen_agent_core::LlmCompactionProfileConfig {
            enabled: true,
            mode: Some("llm_assisted".to_owned()),
            max_input_units: Some(4096),
            max_output_units: Some(1024),
            timeout_ms: Some(3_000),
            min_pressure_state: Some("WARN".to_owned()),
            fallback: Some("deterministic".to_owned()),
        }),
        llm_compaction_breaker: Some(zen_agent_core::LlmCompactionBreakerProfileConfig {
            failure_threshold: Some(3),
            open_cooldown_seconds: Some(60),
            max_attempt_cost_micros: None,
        }),
        semantic_fold: None,
        calibration_rollout: None,
        sandbox: None,
        approval: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "stub".to_owned(),
            base_url: None,
            model: None,
            api_key_env: None,
            timeout_secs: None,
            stream_idle_timeout_secs: None,
            reliability: None,
            tool_name_policy: None,
            capabilities: None,
            models: Vec::new(),
        },
    };

    let payload = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&payload)?;
    assert_eq!(decoded, config);

    let from_json: zen_agent_core::ServiceProfileConfig = serde_json::from_str(
        r#"{
  "bind_address":"127.0.0.1:50051",
  "chat_model":{"provider":"stub"},
  "llm_compaction":{
    "enabled":true,
    "mode":"llm_assisted",
    "max_input_units":4096,
    "max_output_units":1024,
    "timeout_ms":3000,
    "min_pressure_state":"WARN",
    "fallback":"deterministic"
  }
}"#,
    )?;
    assert!(from_json.llm_compaction.as_ref().is_some_and(|p| p.enabled));
    assert_eq!(
        from_json
            .llm_compaction
            .as_ref()
            .and_then(|p| p.mode.as_deref()),
        Some("llm_assisted")
    );
    Ok(())
}

#[test]
fn service_profile_config_round_trips_chat_model_block() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        feishu: None,
        auth: None,
        mobile_http: None,
        web_retrieval: None,
        bind_address: "127.0.0.1:50061".to_owned(),
        database_url: Some("sqlite:///tmp/zen-agent.sqlite3".to_owned()),
        workspace_root: Some("/tmp/zen-agent-workspace".to_owned()),
        background_scheduler: Some(zen_agent_core::BackgroundSchedulerProfileConfig {
            enabled: Some(true),
            tick_interval_ms: Some(250),
        }),
        scheduler: None,
        channel_delivery_ticker: None,
        channel_streaming: None,
        memory_deposition: None,
        semantic_memory: None,
        history_evidence: None,
        knowledge_feedback: None,
        max_model_tool_turns: None,
        session_tool_budget: None,
        llm_compaction: None,
        llm_compaction_breaker: None,
        semantic_fold: None,
        calibration_rollout: None,
        sandbox: None,
        approval: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "openai-compatible".to_owned(),
            base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
            model: Some("gpt-4.1-mini".to_owned()),
            api_key_env: Some("ZEN_AGENT_REAL_API_KEY".to_owned()),
            timeout_secs: Some(45),
            stream_idle_timeout_secs: None,
            reliability: None,
            tool_name_policy: None,
            capabilities: None,
            models: Vec::new(),
        },
    };

    let payload = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&payload)?;

    assert_eq!(decoded, config);
    Ok(())
}

#[test]
fn service_profile_round_trips_chat_model_capabilities_and_model_entries() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        feishu: None,
        auth: None,
        mobile_http: None,
        web_retrieval: None,
        bind_address: "127.0.0.1:50051".to_owned(),
        database_url: None,
        workspace_root: None,
        background_scheduler: None,
        scheduler: None,
        channel_delivery_ticker: None,
        channel_streaming: None,
        memory_deposition: None,
        semantic_memory: None,
        history_evidence: None,
        knowledge_feedback: None,
        max_model_tool_turns: None,
        session_tool_budget: None,
        llm_compaction: None,
        llm_compaction_breaker: None,
        semantic_fold: None,
        calibration_rollout: None,
        sandbox: None,
        approval: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "openai-compatible".to_owned(),
            base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
            model: Some("qwen2.5-coder".to_owned()),
            api_key_env: Some("OPENAI_API_KEY".to_owned()),
            timeout_secs: Some(30),
            stream_idle_timeout_secs: None,
            reliability: None,
            tool_name_policy: None,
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
                    timeout_secs: None,
                    stream_idle_timeout_secs: None,
                    tool_calls_unsupported_reason: None,
                    streaming_unsupported_reason: None,
                },
                zen_agent_core::ModelProfileEntry {
                    model: "llama3.2".to_owned(),
                    display_name: "Llama 3.2".to_owned(),
                    max_context_units: Some(8_000),
                    supports_tools: false,
                    supports_streaming: false,
                    timeout_secs: None,
                    stream_idle_timeout_secs: None,
                    tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
                    streaming_unsupported_reason: Some("model_unsupported".to_owned()),
                },
            ],
        },
    };

    let encoded = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&encoded)?;

    assert_eq!(
        decoded
            .chat_model
            .capabilities
            .as_ref()
            .unwrap()
            .max_context_units,
        Some(32_000)
    );
    assert_eq!(decoded.chat_model.models.len(), 2);
    assert_eq!(decoded.chat_model.models[1].model, "llama3.2");
    Ok(())
}

#[test]
fn service_profile_round_trips_model_level_capability_reasons() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        feishu: None,
        auth: None,
        mobile_http: None,
        web_retrieval: None,
        bind_address: "127.0.0.1:50051".to_owned(),
        database_url: None,
        workspace_root: None,
        background_scheduler: None,
        scheduler: None,
        channel_delivery_ticker: None,
        channel_streaming: None,
        memory_deposition: None,
        semantic_memory: None,
        history_evidence: None,
        knowledge_feedback: None,
        max_model_tool_turns: None,
        session_tool_budget: None,
        llm_compaction: None,
        llm_compaction_breaker: None,
        semantic_fold: None,
        calibration_rollout: None,
        sandbox: None,
        approval: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "openai-compatible".to_owned(),
            base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
            model: Some("small-model".to_owned()),
            api_key_env: Some("OPENAI_API_KEY".to_owned()),
            timeout_secs: Some(30),
            stream_idle_timeout_secs: None,
            reliability: None,
            tool_name_policy: None,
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
                timeout_secs: None,
                stream_idle_timeout_secs: None,
                tool_calls_unsupported_reason: Some("model_unsupported".to_owned()),
                streaming_unsupported_reason: None,
            }],
        },
    };

    let encoded = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&encoded)?;

    assert_eq!(
        decoded.chat_model.models[0]
            .tool_calls_unsupported_reason
            .as_deref(),
        Some("model_unsupported")
    );
    Ok(())
}

#[test]
fn service_profile_round_trips_unified_scheduler_block() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        feishu: None,
        auth: None,
        mobile_http: None,
        web_retrieval: None,
        bind_address: "127.0.0.1:50051".to_owned(),
        database_url: None,
        workspace_root: None,
        background_scheduler: None,
        scheduler: Some(zen_agent_core::SchedulerProfileConfig {
            maintenance: zen_agent_core::SchedulerWorkerProfileConfig::default(),
            enabled: Some(true),
            holder_id: Some("service-a".to_owned()),
            shutdown_grace_ms: Some(2_500),
            background_jobs: zen_agent_core::SchedulerWorkerProfileConfig {
                enabled: Some(true),
                interval_ms: Some(50),
                batch_limit: Some(8),
                max_concurrency: Some(2),
                lease_ttl_ms: Some(30_000),
                execution_timeout_ms: Some(300_000),
            },
            stewardship: zen_agent_core::StewardshipSchedulerProfileConfig {
                enabled: Some(true),
                triggers: zen_agent_core::SchedulerWorkerProfileConfig {
                    enabled: Some(true),
                    interval_ms: Some(60),
                    batch_limit: Some(6),
                    max_concurrency: Some(1),
                    lease_ttl_ms: Some(30_000),
                    execution_timeout_ms: Some(300_000),
                },
                automations: zen_agent_core::SchedulerWorkerProfileConfig {
                    enabled: Some(true),
                    interval_ms: Some(70),
                    batch_limit: Some(4),
                    max_concurrency: Some(2),
                    lease_ttl_ms: Some(30_000),
                    execution_timeout_ms: Some(300_000),
                },
            },
            retry: zen_agent_core::SchedulerRetryProfileConfig {
                max_attempts: Some(3),
                base_delay_ms: Some(5_000),
                max_delay_ms: Some(300_000),
            },
        }),
        channel_delivery_ticker: None,
        channel_streaming: None,
        memory_deposition: None,
        semantic_memory: None,
        history_evidence: None,
        knowledge_feedback: None,
        max_model_tool_turns: None,
        session_tool_budget: None,
        llm_compaction: None,
        llm_compaction_breaker: None,
        semantic_fold: None,
        calibration_rollout: None,
        sandbox: None,
        approval: None,
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "stub".to_owned(),
            base_url: None,
            model: None,
            api_key_env: None,
            timeout_secs: None,
            stream_idle_timeout_secs: None,
            reliability: None,
            tool_name_policy: None,
            capabilities: None,
            models: Vec::new(),
        },
    };

    let encoded = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, config);
    assert_eq!(
        decoded
            .scheduler
            .unwrap()
            .stewardship
            .automations
            .batch_limit,
        Some(4)
    );
    Ok(())
}

#[test]
fn chat_model_reliability_profile_roundtrips_nullable_rebuild_and_route_timeouts() -> Result<()> {
    let profile: zen_agent_core::ChatModelProfileConfig = serde_json::from_str(
        r#"{
      "provider":"openai-compatible",
      "base_url":"https://primary.invalid/v1",
      "model":"primary-model",
      "api_key_env":"PRIMARY_API_KEY",
      "timeout_secs":30,
      "stream_idle_timeout_secs":11,
      "reliability": {
        "transient_recovery_enabled":true,
        "max_attempts_per_provider":3,
        "max_total_attempts":5,
        "base_delay_ms":500,
        "max_delay_ms":5000,
        "client_rebuild_after_failures":null,
        "fallback": {
          "enabled":true,
          "routes":[{
            "provider":"openai-compatible",
            "base_url":"https://fallback.invalid/v1",
            "model":"fallback-model",
            "api_key_env":"FALLBACK_API_KEY",
            "timeout_secs":13,
            "stream_idle_timeout_secs":7
          }]
        }
      },
      "models":[{
        "model":"primary-model",
        "display_name":"Primary",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true,
        "timeout_secs":17,
        "stream_idle_timeout_secs":5
      }]
    }"#,
    )?;

    let reliability = profile.reliability.as_ref().expect("reliability");
    assert_eq!(reliability.client_rebuild_after_failures, None);
    assert!(reliability.fallback.enabled);
    assert_eq!(reliability.fallback.routes.len(), 1);
    assert_eq!(
        reliability.fallback.routes[0].api_key_env,
        "FALLBACK_API_KEY"
    );
    assert_eq!(profile.stream_idle_timeout_secs, Some(11));
    assert_eq!(profile.models[0].timeout_secs, Some(17));
    assert_eq!(profile.models[0].stream_idle_timeout_secs, Some(5));
    Ok(())
}
