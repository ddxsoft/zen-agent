use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use zen_agent_domain::{
    LlmCompactionFallbackPolicy, LlmCompactionMode, MemoryArchivistMode, MemoryArchivistPreset,
};
use zen_agent_service::config::ResolvedChatModelConfig;

fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .expect("env lock")
}

#[test]
fn v0221_web_profile_is_validated_and_preserved_by_service_resolution() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let mut profile =
        zen_agent_core::load_service_profile_config(&layout.service_config_path)?.unwrap();
    assert!(zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone())
    )?
    .web_retrieval
    .is_none());
    profile.web_retrieval = Some(zen_agent_core::WebRetrievalProfileConfig {
        enabled: true,
        credential_ref: "tavily-main".into(),
        session_credit_limit: 4,
        ..Default::default()
    });
    std::fs::write(
        &layout.service_config_path,
        serde_json::to_string_pretty(&profile)?,
    )?;
    let resolved = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(resolved.web_retrieval, profile.web_retrieval);
    profile.web_retrieval.as_mut().unwrap().runtime_credit_limit = 201;
    std::fs::write(
        &layout.service_config_path,
        serde_json::to_string_pretty(&profile)?,
    )?;
    assert!(zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir)
    )
    .is_err());
    clear_service_env();
    Ok(())
}

fn clear_service_env() {
    for key in [
        "ZEN_AGENT_BIND_ADDRESS",
        "ZEN_AGENT_MODEL_PROVIDER",
        "ZEN_AGENT_MODEL_BASE_URL",
        "ZEN_AGENT_MODEL_NAME",
        "ZEN_AGENT_MODEL_API_KEY_ENV",
        "ZEN_AGENT_MODEL_TIMEOUT_SECS",
        "ZEN_AGENT_MODEL_SINGLE_REQUEST_MAX_OUTPUT_TOKENS",
        "ZEN_AGENT_WORKSPACE_ROOT",
        "ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED",
        "ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS",
        "ZEN_AGENT_SCHEDULER_ENABLED",
        "ZEN_AGENT_SCHEDULER_HOLDER_ID",
        "ZEN_AGENT_SCHEDULER_SHUTDOWN_GRACE_MS",
        "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_ENABLED",
        "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_INTERVAL_MS",
        "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_BATCH_LIMIT",
        "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_MAX_CONCURRENCY",
        "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_LEASE_TTL_MS",
        "ZEN_AGENT_SCHEDULER_BACKGROUND_JOBS_EXECUTION_TIMEOUT_MS",
        "ZEN_AGENT_SCHEDULER_STEWARDSHIP_ENABLED",
        "ZEN_AGENT_SCHEDULER_RETRY_MAX_ATTEMPTS",
        "ZEN_AGENT_SCHEDULER_RETRY_BASE_DELAY_MS",
        "ZEN_AGENT_SCHEDULER_RETRY_MAX_DELAY_MS",
        "ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_ENABLED",
        "ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_TTL_MS",
        "ZEN_AGENT_CHANNEL_DELIVERY_WORKER_HOLDER_ID",
        "ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED",
        "ZEN_AGENT_SKILL_PROPOSAL_CREATION_ENABLED",
        "ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED",
        "ZEN_AGENT_SESSION_SKILL_PROMPT_INHERITANCE_ENABLED",
        "ZEN_AGENT_SESSION_SKILL_CLEANUP_ENABLED",
        "ZEN_AGENT_SESSION_SKILL_CLEANUP_INTERVAL_SECS",
        "ZEN_AGENT_SESSION_SKILL_PROPOSAL_RETENTION_SECS",
        "ZEN_AGENT_SESSION_SKILL_CLEANUP_BATCH_LIMIT",
    ] {
        std::env::remove_var(key);
    }
}

#[test]
fn session_skill_cleanup_defaults_and_bounds_are_strict() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let defaults = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert!(defaults.session_skill_cleanup_enabled);
    assert_eq!(defaults.session_skill_cleanup_interval_secs, 60);
    assert_eq!(defaults.session_skill_proposal_retention_secs, 604_800);
    assert_eq!(defaults.session_skill_cleanup_batch_limit, 100);

    std::env::set_var("ZEN_AGENT_SESSION_SKILL_CLEANUP_ENABLED", "invalid");
    let disabled = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert!(!disabled.session_skill_cleanup_enabled);

    for (name, invalid) in [
        ("ZEN_AGENT_SESSION_SKILL_CLEANUP_INTERVAL_SECS", "0"),
        ("ZEN_AGENT_SESSION_SKILL_PROPOSAL_RETENTION_SECS", "2592001"),
        ("ZEN_AGENT_SESSION_SKILL_CLEANUP_BATCH_LIMIT", "101"),
    ] {
        clear_service_env();
        std::env::set_var(name, invalid);
        let error = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir.clone()),
        )
        .expect_err("out-of-range cleanup setting must fail");
        assert!(error.to_string().contains(name));
    }
    clear_service_env();
    Ok(())
}

#[test]
fn default_bind_address_uses_localhost_grpc_port() {
    assert_eq!(
        zen_agent_service::config::default_bind_address(),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051),
    );
}

#[test]
fn default_database_url_uses_workspace_state_file() {
    assert_eq!(
        zen_agent_service::config::default_database_url(),
        "sqlite://./.zen-agent/state.sqlite3".to_owned(),
    );
}

#[test]
fn default_profile_dir_uses_workspace_local_profile_path() {
    assert_eq!(
        zen_agent_service::config::default_profile_dir(),
        PathBuf::from(".zen-agent"),
    );
}

#[test]
fn skill_discovery_tools_default_on_and_accept_strict_operator_disable() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let default = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert!(default.skill_discovery_tools_enabled);

    std::env::set_var("ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED", "false");
    let disabled = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert!(!disabled.skill_discovery_tools_enabled);

    std::env::set_var("ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED", "sometimes");
    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("invalid boolean must fail closed");
    assert!(error
        .to_string()
        .contains("ZEN_AGENT_SKILL_DISCOVERY_TOOLS_ENABLED"));
    clear_service_env();
    Ok(())
}

#[test]
fn session_skill_rollback_flags_default_on_and_fail_closed() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    for (name, select) in [
        ("ZEN_AGENT_SKILL_PROPOSAL_CREATION_ENABLED", 0_u8),
        ("ZEN_AGENT_SESSION_SKILL_PROMPT_INHERITANCE_ENABLED", 1_u8),
    ] {
        std::env::remove_var(name);
        let default = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir.clone()),
        )?;
        assert!(if select == 0 {
            default.skill_proposal_creation_enabled
        } else {
            default.session_skill_prompt_inheritance_enabled
        });

        for (raw, expected) in [("true", true), ("false", false), ("sometimes", false)] {
            std::env::set_var(name, raw);
            let resolved = zen_agent_service::config::resolve_service_config(
                None,
                None,
                Some(layout.profile_dir.clone()),
            )?;
            assert_eq!(
                if select == 0 {
                    resolved.skill_proposal_creation_enabled
                } else {
                    resolved.session_skill_prompt_inheritance_enabled
                },
                expected,
                "{name}={raw}"
            );
        }
        std::env::remove_var(name);
    }
    clear_service_env();
    Ok(())
}

#[tokio::test]
async fn knowledge_config_builds_runtime_and_operator_dependencies_without_active_check(
) -> anyhow::Result<()> {
    let (config, temp) = {
        let _guard = env_lock();
        clear_service_env();
        let temp = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
        std::fs::create_dir_all(layout.profile_dir.join("knowledge"))?;
        std::fs::create_dir_all(temp.path().join("docs"))?;
        std::fs::write(
            temp.path().join("docs").join("README.md"),
            "# Docs\nKnowledge reference evidence.\n",
        )?;
        std::fs::write(
            layout.profile_dir.join("knowledge").join("docs.toml"),
            r#"
backend_id = "docs"
display_name = "Docs"
adapter_kind = "filesystem"
root = "docs"
prompt_retrieval = "automatic"
"#,
        )?;
        let config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        (config, temp)
    };
    let check_store = std::sync::Arc::new(
        zen_agent_adapters::SqliteRuntimeStateStore::connect(&format!(
            "sqlite://{}",
            temp.path()
                .join("state.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        ))
        .await?,
    );

    let knowledge = zen_agent_service::config::load_service_knowledge_runtime(
        &config,
        check_store.clone(),
        std::sync::Arc::new(zen_agent_adapters::LocalCredentialPool::new(vec![])),
        check_store,
    )?
    .deps;

    assert_eq!(
        knowledge
            .configured_backend_ids()
            .iter()
            .map(|backend_id| backend_id.as_str())
            .collect::<Vec<_>>(),
        vec!["docs"]
    );
    assert!(knowledge.operator_configured());
    assert_eq!(knowledge.operator_source_count(), 1);
    // Exercise the production filesystem trust policy through unregistered components.
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(temp.path().to_path_buf())
        .with_knowledge_deps(knowledge)
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let context = zen_agent_ports::ToolExecutionContext {
        workspace_id: session.workspace_id,
        session_id: session.session_id,
        task_id: uuid::Uuid::new_v4().to_string(),
        authorization_root: session.authorization_root,
        working_directory: session.working_directory,
        sandbox_profile: zen_agent_domain::SandboxProfile::filesystem_read(),
    };
    let harness = zen_agent_app::retrieval_test_support::KnowledgeToolHarness::new(&app);
    let now = time::OffsetDateTime::now_utc();
    let deadline = now + time::Duration::seconds(5);
    let result = harness
        .search(&context, r#"{"query":"Knowledge"}"#, deadline)
        .await?;
    assert_eq!(result.hits.len(), 1);
    let scope = zen_agent_app::retrieval_test_support::RetrievalScope::from_context(&context)?;
    let prepared = zen_agent_app::retrieval_test_support::project_knowledge_search(
        &harness.references(),
        &scope,
        &result,
        65536,
        now,
    )?;
    let projected = prepared.commit(now)?;
    let document = harness
        .fetch(
            &context,
            &serde_json::json!({"reference_id":projected["hits"][0]["reference_id"]}).to_string(),
            deadline,
            now,
        )
        .await?;
    assert!(document["content"]
        .as_str()
        .unwrap()
        .contains("Knowledge reference evidence"));
    Ok(())
}

#[test]
fn scheduler_profile_resolves_three_workers_and_safe_defaults() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50051",
  "scheduler": {
    "enabled": true, "holder_id": "service-a", "shutdown_grace_ms": 2500,
    "background_jobs": {"enabled":true,"interval_ms":50,"batch_limit":8,"max_concurrency":2,"lease_ttl_ms":30000,"execution_timeout_ms":300000},
    "stewardship": {
      "enabled": true,
      "triggers": {"enabled":true,"interval_ms":60,"batch_limit":6,"max_concurrency":1,"lease_ttl_ms":30000,"execution_timeout_ms":300000},
      "automations": {"enabled":true,"interval_ms":70,"batch_limit":4,"max_concurrency":2,"lease_ttl_ms":30000,"execution_timeout_ms":300000}
    },
    "retry": {"max_attempts":3,"base_delay_ms":5000,"max_delay_ms":300000}
  },
  "chat_model":{"provider":"stub"}
}"#,
    )?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    assert_eq!(config.scheduler.holder_id, "service-a");
    assert_eq!(config.scheduler.background_jobs.max_concurrency, 2);
    assert!(config.scheduler.stewardship.enabled);
    assert_eq!(config.scheduler.stewardship.automations.batch_limit, 4);
    Ok(())
}

#[test]
fn scheduler_defaults_keep_background_on_and_stewardship_off() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    assert!(config.scheduler.enabled);
    assert!(config.scheduler.background_jobs.enabled);
    assert!(!config.scheduler.stewardship.enabled);
    Ok(())
}

#[test]
fn scheduler_rejects_unbounded_or_inconsistent_values() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let cases = vec![
        ("empty-holder", serde_json::json!({"holder_id":""})),
        (
            "long-holder",
            serde_json::json!({"holder_id":"x".repeat(129)}),
        ),
        ("zero-grace", serde_json::json!({"shutdown_grace_ms":0})),
        (
            "zero-interval",
            serde_json::json!({"background_jobs":{"interval_ms":0}}),
        ),
        (
            "zero-batch",
            serde_json::json!({"background_jobs":{"batch_limit":0}}),
        ),
        (
            "zero-concurrency",
            serde_json::json!({"background_jobs":{"max_concurrency":0}}),
        ),
        (
            "zero-lease",
            serde_json::json!({"background_jobs":{"lease_ttl_ms":0}}),
        ),
        (
            "zero-timeout",
            serde_json::json!({"background_jobs":{"execution_timeout_ms":0}}),
        ),
        (
            "batch-below-concurrency",
            serde_json::json!({"background_jobs":{"batch_limit":1,"max_concurrency":2}}),
        ),
        (
            "zero-attempts",
            serde_json::json!({"retry":{"max_attempts":0}}),
        ),
        (
            "zero-retry-base",
            serde_json::json!({"retry":{"base_delay_ms":0}}),
        ),
        (
            "zero-retry-cap",
            serde_json::json!({"retry":{"max_delay_ms":0}}),
        ),
        (
            "retry-base-above-cap",
            serde_json::json!({"retry":{"base_delay_ms":20,"max_delay_ms":10}}),
        ),
    ];

    for (name, scheduler) in cases {
        let temp = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
        std::fs::write(
            &layout.service_config_path,
            serde_json::to_vec_pretty(&serde_json::json!({
                "auth":{"mode":"local_dev_single_user"},
                "bind_address":"127.0.0.1:50051",
                "scheduler": scheduler,
                "chat_model":{"provider":"stub"}
            }))?,
        )?;
        let result =
            zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir));
        assert!(result.is_err(), "case {name} unexpectedly resolved");
    }
    Ok(())
}

#[test]
fn resolved_service_config_prefers_explicit_then_env_then_profile_then_default(
) -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50111",
  "database_url":"sqlite://./.zen-agent/custom.sqlite3",
  "workspace_root":"./explicit-workspace",
  "background_scheduler": {
    "enabled": true,
    "tick_interval_ms": 250
  },
  "chat_model": {
    "provider":"openai-compatible",
    "base_url":"http://127.0.0.1:11434/v1",
    "model":"profile-model",
    "api_key_env":"PROFILE_API_KEY",
    "timeout_secs":41
  }
}"#,
    )?;

    let profile_only = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(profile_only.bind_address, "127.0.0.1:50111".parse()?);
    assert_eq!(
        profile_only.database_url,
        "sqlite://./.zen-agent/custom.sqlite3"
    );
    assert_eq!(
        profile_only.workspace_root,
        PathBuf::from("./explicit-workspace")
    );
    assert!(profile_only.background_scheduler_enabled);
    assert_eq!(profile_only.background_scheduler_tick_interval_ms, 250);
    match &profile_only.chat_model {
        ResolvedChatModelConfig::OpenAiCompatible {
            base_url,
            model,
            api_key_env,
            timeout_secs,
            ..
        } => {
            assert_eq!(base_url, "http://127.0.0.1:11434/v1");
            assert_eq!(model, "profile-model");
            assert_eq!(api_key_env, "PROFILE_API_KEY");
            assert_eq!(*timeout_secs, 41);
        }
        other => panic!("unexpected chat model: {other:?}"),
    }

    std::env::set_var("ZEN_AGENT_BIND_ADDRESS", "127.0.0.1:50112");
    std::env::set_var("ZEN_AGENT_MODEL_PROVIDER", "openai-compatible");
    std::env::set_var("ZEN_AGENT_MODEL_BASE_URL", "http://127.0.0.1:12456/v1");
    std::env::set_var("ZEN_AGENT_MODEL_NAME", "env-model");
    std::env::set_var("ZEN_AGENT_MODEL_API_KEY_ENV", "ENV_API_KEY");
    std::env::set_var("ZEN_AGENT_MODEL_TIMEOUT_SECS", "52");
    std::env::set_var("ZEN_AGENT_WORKSPACE_ROOT", "env-workspace-root");
    std::env::set_var("ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED", "false");
    std::env::set_var("ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS", "75");
    let env_override = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(env_override.bind_address, "127.0.0.1:50112".parse()?);
    assert_eq!(
        env_override.workspace_root,
        PathBuf::from("env-workspace-root")
    );
    assert!(!env_override.background_scheduler_enabled);
    assert_eq!(env_override.background_scheduler_tick_interval_ms, 75);
    match &env_override.chat_model {
        ResolvedChatModelConfig::OpenAiCompatible {
            base_url,
            model,
            api_key_env,
            timeout_secs,
            ..
        } => {
            assert_eq!(base_url, "http://127.0.0.1:12456/v1");
            assert_eq!(model, "env-model");
            assert_eq!(api_key_env, "ENV_API_KEY");
            assert_eq!(*timeout_secs, 52);
        }
        other => panic!("unexpected chat model: {other:?}"),
    }
    clear_service_env();

    let explicit = zen_agent_service::config::resolve_service_config(
        Some("127.0.0.1:50113".parse()?),
        Some("sqlite:///tmp/explicit.sqlite3".to_owned()),
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(explicit.bind_address, "127.0.0.1:50113".parse()?);
    assert_eq!(explicit.database_url, "sqlite:///tmp/explicit.sqlite3");
    assert_eq!(
        explicit.workspace_root,
        PathBuf::from("./explicit-workspace")
    );
    Ok(())
}

#[test]
fn resolved_service_config_defaults_to_stub_model() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;

    assert!(matches!(
        config.chat_model,
        ResolvedChatModelConfig::Stub { .. }
    ));
    assert_eq!(config.workspace_root, temp.path().to_path_buf());
    assert!(!config.memory_deposition_policy.enabled);
    assert_eq!(
        config.memory_deposition_policy.preset,
        MemoryArchivistPreset::ExplicitOnly
    );
    Ok(())
}

#[test]
fn llm_compaction_defaults_to_disabled_when_omitted() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;

    assert!(!config.llm_compaction_policy.enabled);
    assert_eq!(
        config.llm_compaction_policy.mode,
        LlmCompactionMode::Deterministic
    );
    assert_eq!(config.llm_compaction_breaker_policy.failure_threshold, 3);
    Ok(())
}

#[test]
fn llm_compaction_profile_resolves_enabled_llm_assisted_policy() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50051",
  "database_url":null,
  "llm_compaction": {
    "enabled": true,
    "mode": "llm_assisted",
    "max_input_units": 4096,
    "max_output_units": 1024,
    "timeout_ms": 3000,
    "min_pressure_state": "WARN",
    "fallback": "deterministic"
  },
  "llm_compaction_breaker": {
    "failure_threshold": 5,
    "open_cooldown_seconds": 120,
    "max_attempt_cost_micros": null
  },
  "chat_model": { "provider":"stub" }
}"#,
    )?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    assert!(config.llm_compaction_policy.enabled);
    assert_eq!(
        config.llm_compaction_policy.mode,
        LlmCompactionMode::LlmAssisted
    );
    assert_eq!(config.llm_compaction_policy.max_input_units, 4096);
    assert_eq!(config.llm_compaction_policy.max_output_units, 1024);
    assert_eq!(config.llm_compaction_policy.timeout_ms, 3_000);
    assert_eq!(config.llm_compaction_policy.min_pressure_state, "WARN");
    assert_eq!(
        config.llm_compaction_policy.fallback,
        LlmCompactionFallbackPolicy::Deterministic
    );
    assert_eq!(config.llm_compaction_breaker_policy.failure_threshold, 5);
    assert_eq!(
        config.llm_compaction_breaker_policy.open_cooldown_seconds,
        120
    );
    Ok(())
}

#[test]
fn memory_deposition_threshold_config_is_explicit_and_bounded() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50051",
  "database_url":null,
  "memory_deposition": {
    "enabled": true,
    "archivist_mode": "deterministic",
    "preset": "threshold",
    "thresholds": {
      "enabled": true,
      "turn_count": 20,
      "tool_call_count": 12,
      "context_pressure_basis_points": 7500
    }
  },
  "chat_model": { "provider":"stub" }
}"#,
    )?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let policy = config.memory_deposition_policy;
    assert!(policy.enabled);
    assert_eq!(policy.archivist_mode, MemoryArchivistMode::Deterministic);
    assert_eq!(policy.preset, MemoryArchivistPreset::Threshold);
    assert!(policy.thresholds.enabled);
    assert_eq!(policy.thresholds.turn_count, 20);
    assert_eq!(policy.thresholds.tool_call_count, 12);
    assert_eq!(policy.thresholds.context_pressure_basis_points, 7_500);
    Ok(())
}

#[test]
fn memory_deposition_threshold_config_rejects_implicit_enablement() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50051",
  "database_url":null,
  "memory_deposition": {
    "enabled": true,
    "archivist_mode": "deterministic",
    "preset": "threshold",
    "thresholds": { "enabled": false }
  },
  "chat_model": { "provider":"stub" }
}"#,
    )?;

    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("threshold preset must require explicit threshold enablement");
    assert!(error
        .to_string()
        .contains("threshold preset requires explicit threshold enablement"));
    Ok(())
}

#[test]
fn resolved_service_config_falls_back_to_profile_parent_for_workspace_root() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join("nested").join(".zen-agent");
    std::fs::create_dir_all(&profile_dir)?;
    let layout = zen_agent_core::LocalProfileLayout::from_profile_dir(&profile_dir);
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "chat_model": {
    "provider":"stub",
    "base_url":null,
    "model":null,
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30
  }
}"#,
    )?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;

    assert_eq!(
        config.workspace_root,
        profile_dir.parent().expect("profile parent").to_path_buf()
    );
    Ok(())
}

#[test]
fn resolved_service_config_expands_relative_default_profile_dir_before_workspace_fallback(
) -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let previous_dir = std::env::current_dir()?;
    std::env::set_current_dir(temp.path())?;

    let result = (|| -> anyhow::Result<()> {
        let layout = zen_agent_core::initialize_workspace_local_profile(".")?;
        let config = zen_agent_service::config::resolve_service_config(None, None, None)?;
        let expected_profile_dir = temp.path().join(&layout.profile_dir);

        assert_eq!(config.profile_dir, expected_profile_dir);
        assert_eq!(config.workspace_root, temp.path().to_path_buf());
        Ok(())
    })();

    std::env::set_current_dir(previous_dir)?;
    result
}

#[test]
fn resolved_service_config_rejects_incomplete_openai_compatible_profile() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50111",
  "database_url":null,
  "chat_model": {
    "provider":"openai-compatible",
    "base_url":null,
    "model":"profile-model",
    "api_key_env":"PROFILE_API_KEY",
    "timeout_secs":41
  }
}"#,
    )?;

    let error = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )
    .expect_err("missing base_url should fail");

    assert!(error.to_string().contains("base_url"));
    Ok(())
}

#[test]
fn resolved_service_config_carries_provider_capabilities_and_model_entries() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;

    let status = config.chat_model.provider_status();
    assert_eq!(status.provider, "openai-compatible");
    assert_eq!(status.active_model, "qwen2.5-coder");
    assert_eq!(status.max_context_units, Some(32_000));
    assert_eq!(status.models.len(), 1);
    Ok(())
}

#[test]
fn model_capabilities_override_provider_defaults_with_stable_reasons() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let status = config.chat_model.provider_status();

    assert_eq!(status.active_model, "small-model");
    assert_eq!(status.max_context_units, Some(4_000));
    assert!(!status.tool_calls);
    assert_eq!(status.tool_calls_state, "unsupported");
    assert_eq!(
        status.tool_calls_unsupported_reason.as_deref(),
        Some("model_unsupported")
    );
    assert_eq!(status.streaming_state, "supported");
    Ok(())
}

#[test]
fn synthesized_active_model_is_allowed_only_without_explicit_models() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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
    assert_eq!(status.models[0].max_context_units, Some(16_000));
    Ok(())
}

#[test]
fn explicit_model_set_rejects_missing_active_model() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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

    assert!(error
        .to_string()
        .contains("active model `missing-active-model`"));
    assert!(error.to_string().contains("configured models"));
    Ok(())
}

#[test]
fn explicit_model_set_rejects_duplicate_model_ids() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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

    assert!(error
        .to_string()
        .contains("duplicate configured model `stub`"));
    Ok(())
}

#[test]
fn provider_capability_rejects_supported_state_with_unsupported_reason() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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
    assert!(error
        .to_string()
        .contains("supported provider capabilities"));
    Ok(())
}

#[test]
fn model_capability_rejects_supported_state_with_unsupported_reason() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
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
  "auth":{"mode":"local_dev_single_user"},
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

    assert!(error
        .to_string()
        .contains("max_context_units must be greater than 0"));
    Ok(())
}

#[test]
fn channel_delivery_worker_lease_defaults_to_enabled_for_ticker() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;

    assert!(config.channel_delivery_worker_lease_enabled);
    assert_eq!(config.channel_delivery_worker_lease_ttl_ms, 10_000);
    assert!(config
        .channel_delivery_worker_holder_id
        .starts_with("zen-agent-service:"));
    Ok(())
}

#[test]
fn channel_delivery_worker_lease_profile_and_env_are_bounded() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50051",
  "database_url":null,
  "channel_delivery_ticker": {
    "enabled": true,
    "tick_interval_ms": 50,
    "batch_limit": 10,
    "lease_enabled": true,
    "lease_ttl_ms": 5000,
    "holder_id": "profile-worker"
  },
  "chat_model": { "provider":"stub" }
}"#,
    )?;

    let profile = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(profile.channel_delivery_worker_lease_ttl_ms, 5_000);
    assert_eq!(profile.channel_delivery_worker_holder_id, "profile-worker");

    std::env::set_var("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_TTL_MS", "7000");
    std::env::set_var("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_HOLDER_ID", "env-worker");
    let env = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(env.channel_delivery_worker_lease_ttl_ms, 7_000);
    assert_eq!(env.channel_delivery_worker_holder_id, "env-worker");

    std::env::set_var("ZEN_AGENT_CHANNEL_DELIVERY_WORKER_LEASE_TTL_MS", "999");
    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("lease ttl under 1000ms should fail");
    assert!(error
        .to_string()
        .contains("channel delivery worker lease_ttl_ms must be at least 1000"));
    clear_service_env();
    Ok(())
}

#[test]
fn channel_delivery_worker_lease_ttl_ms_is_not_truncated_to_seconds() {
    let grpc = concat!(
        include_str!("../src/grpc.rs"),
        "\n",
        include_str!("../src/grpc/channel_stewardship_control.rs"),
    );
    assert!(grpc.contains("time::Duration::milliseconds(lease_ttl_ms as i64)"));
    assert!(!grpc.contains("lease_ttl_ms / 1000"));
}

#[test]
fn tool_name_policy_defaults_resolves_and_validates() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let stub = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    let stub_status = stub.chat_model.provider_status();
    assert_eq!(stub_status.configured_tool_name_policy.as_str(), "auto");
    assert_eq!(
        stub_status.effective_tool_name_policy.as_str(),
        "passthrough"
    );

    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50111",
  "chat_model":{
    "provider":"openai-compatible",
    "base_url":"https://example.invalid/v1",
    "model":"test-model",
    "api_key_env":"TEST_API_KEY",
    "tool_name_policy":"auto",
    "models":[]
  }
}"#,
    )?;
    let openai = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    let openai_status = openai.chat_model.provider_status();
    assert_eq!(openai_status.configured_tool_name_policy.as_str(), "auto");
    assert_eq!(
        openai_status.effective_tool_name_policy.as_str(),
        "provider_safe_v1"
    );

    std::fs::write(
        &layout.service_config_path,
        r#"{
  "auth":{"mode":"local_dev_single_user"},
  "bind_address":"127.0.0.1:50111",
  "chat_model":{
    "provider":"openai-compatible",
    "base_url":"https://example.invalid/v1",
    "model":"test-model",
    "api_key_env":"TEST_API_KEY",
    "tool_name_policy":"invalid",
    "models":[]
  }
}"#,
    )?;
    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .unwrap_err();
    assert!(error.to_string().contains("unknown tool_name_policy"));
    Ok(())
}

#[test]
fn model_reliability_defaults_are_bounded_and_fallback_is_off() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
      "auth":{"mode":"local_dev_single_user"},
      "bind_address":"127.0.0.1:50051",
      "chat_model":{"provider":"stub"}
    }"#,
    )?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let reliability = config.chat_model.reliability();
    assert!(reliability.policy.transient_recovery_enabled);
    assert!(!reliability.policy.fallback_enabled);
    assert_eq!(reliability.policy.max_attempts_per_provider, 3);
    assert_eq!(reliability.policy.max_total_attempts, 5);
    assert_eq!(reliability.policy.client_rebuild_after_failures, Some(2));
    assert!(reliability.fallback_routes.is_empty());
    Ok(())
}

#[test]
fn calibration_rollout_profile_is_explicit_bounded_and_default_safe() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
          "auth":{"mode":"local_dev_single_user"},
          "bind_address":"127.0.0.1:50051",
          "chat_model":{"provider":"stub"}
        }"#,
    )?;
    let defaulted = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(defaulted.calibration_rollout_policy, None);

    std::fs::write(
        &layout.service_config_path,
        r#"{
          "auth":{"mode":"local_dev_single_user"},
          "bind_address":"127.0.0.1:50051",
          "calibration_rollout":{"mode":"canary","canary_basis_points":10000,"kill_switch":false},
          "chat_model":{"provider":"stub"}
        }"#,
    )?;
    let canary = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(
        canary.calibration_rollout_policy,
        Some(zen_agent_domain::CalibrationRolloutPolicy {
            configured_mode: zen_agent_domain::CalibrationRolloutMode::Canary,
            canary_basis_points: 10_000,
            kill_switch: false,
        })
    );

    std::fs::write(
        &layout.service_config_path,
        r#"{
          "auth":{"mode":"local_dev_single_user"},
          "bind_address":"127.0.0.1:50051",
          "calibration_rollout":{"mode":"canary","canary_basis_points":10001,"kill_switch":false},
          "chat_model":{"provider":"stub"}
        }"#,
    )?;
    let error = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )
    .expect_err("out-of-range canary must fail");
    assert!(error
        .to_string()
        .contains("calibration canary_basis_points must be in 0..=10000"));

    std::fs::write(
        &layout.service_config_path,
        r#"{
          "auth":{"mode":"local_dev_single_user"},
          "bind_address":"127.0.0.1:50051",
          "calibration_rollout":{"mode":"release_default","kill_switch":false},
          "chat_model":{"provider":"stub"}
        }"#,
    )?;
    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("profile must not bypass source-bound release promotion");
    assert!(error
        .to_string()
        .contains("calibration release_default cannot be selected by profile"));
    Ok(())
}

#[test]
fn model_reliability_resolves_model_timeouts_and_explicit_fallback() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
      "auth":{"mode":"local_dev_single_user"},
      "bind_address":"127.0.0.1:50051",
      "chat_model":{
        "provider":"openai-compatible",
        "base_url":"https://primary.invalid/v1",
        "model":"primary-model",
        "api_key_env":"PRIMARY_API_KEY",
        "timeout_secs":41,
        "stream_idle_timeout_secs":17,
        "reliability":{
          "fallback":{"enabled":true,"routes":[{
            "provider":"openai-compatible",
            "base_url":"https://fallback.invalid/v1",
            "model":"fallback-model",
            "api_key_env":"FALLBACK_API_KEY",
            "timeout_secs":13,
            "stream_idle_timeout_secs":7
          }]}
        },
        "models":[{
          "model":"primary-model","display_name":"Primary","max_context_units":8000,
          "supports_tools":true,"supports_streaming":true,
          "timeout_secs":23,"stream_idle_timeout_secs":11
        }]
      }
    }"#,
    )?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let reliability = config.chat_model.reliability();
    assert!(reliability.policy.fallback_enabled);
    assert_eq!(reliability.request_timeout_secs, 23);
    assert_eq!(reliability.stream_idle_timeout_secs, 11);
    assert_eq!(reliability.fallback_routes.len(), 1);
    assert_eq!(
        reliability.fallback_routes[0].active_model,
        "fallback-model"
    );
    assert_eq!(reliability.fallback_routes[0].timeout_secs, 13);
    assert_eq!(reliability.fallback_routes[0].stream_idle_timeout_secs, 7);
    assert_eq!(
        reliability.fallback_routes[0].api_key_env.as_deref(),
        Some("FALLBACK_API_KEY")
    );
    Ok(())
}

#[test]
fn model_reliability_rejects_unsafe_or_unbounded_profiles_before_provider_build(
) -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let cases = [
        (
            r#""max_attempts_per_provider":0"#,
            "max_attempts_per_provider must be in 1..=5",
        ),
        (
            r#""max_attempts_per_provider":6"#,
            "max_attempts_per_provider must be in 1..=5",
        ),
        (
            r#""max_total_attempts":0"#,
            "max_total_attempts must be in 1..=10",
        ),
        (
            r#""max_total_attempts":11"#,
            "max_total_attempts must be in 1..=10",
        ),
        (
            r#""max_attempts_per_provider":4,"max_total_attempts":3"#,
            "max_total_attempts must be greater than or equal",
        ),
        (
            r#""base_delay_ms":49"#,
            "base_delay_ms must be in 50..=60000",
        ),
        (
            r#""base_delay_ms":70000"#,
            "base_delay_ms must be in 50..=60000",
        ),
        (
            r#""base_delay_ms":500,"max_delay_ms":499"#,
            "max_delay_ms must be greater than or equal",
        ),
        (
            r#""max_delay_ms":60001"#,
            "max_delay_ms must not exceed 60000",
        ),
        (
            r#""client_rebuild_after_failures":0"#,
            "client_rebuild_after_failures must be greater than 0",
        ),
        (
            r#""max_attempts_per_provider":3,"client_rebuild_after_failures":3"#,
            "client_rebuild_after_failures must be less than max_attempts_per_provider",
        ),
        (
            r#""transient_recovery_enabled":false,"fallback":{"enabled":true,"routes":[{"provider":"stub","model":"stub-2","api_key_env":"IGNORED"}]}"#,
            "fallback cannot be enabled when transient recovery is disabled",
        ),
        (
            r#""fallback":{"enabled":true,"routes":[]}"#,
            "fallback.enabled requires at least one route",
        ),
        (
            r#""fallback":{"enabled":false,"routes":[
              {"provider":"stub","model":"a","api_key_env":"A"},{"provider":"stub","model":"b","api_key_env":"B"},
              {"provider":"stub","model":"c","api_key_env":"C"},{"provider":"stub","model":"d","api_key_env":"D"}
            ]}"#,
            "fallback routes must contain at most 3 entries",
        ),
    ];

    for (index, (reliability, expected)) in cases.into_iter().enumerate() {
        let temp = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
        let json = format!(
            r#"{{
          "auth":{{"mode":"local_dev_single_user"}},
          "bind_address":"127.0.0.1:50051",
          "chat_model":{{"provider":"stub","reliability":{{{reliability}}}}}
        }}"#
        );
        std::fs::write(&layout.service_config_path, json)?;
        let error =
            zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
                .expect_err(&format!("case {index} should fail"));
        assert!(
            error.to_string().contains(expected),
            "case {index}: {error:#}"
        );
    }

    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{
      "auth":{"mode":"local_dev_single_user"},
      "bind_address":"127.0.0.1:50051",
      "chat_model":{"provider":"stub","reliability":{"fallback":{"enabled":true,"routes":[{
        "provider":"openai-compatible","model":"fallback","api_key_env":"FALLBACK_KEY",
        "api_key":"literal-secret"
      }]}}}
    }"#,
    )?;
    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("inline api key must fail");
    assert!(error.to_string().contains("api_key"));
    Ok(())
}

#[test]
fn session_tool_budget_defaults_to_unlimited_and_accepts_a_positive_cap() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let omitted = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(omitted.session_tool_budget, None);

    std::fs::write(
        &layout.service_config_path,
        r#"{
      "auth":{"mode":"local_dev_single_user"},
      "bind_address":"127.0.0.1:50051",
      "session_tool_budget": null,
      "chat_model":{"provider":"stub"}
    }"#,
    )?;
    let explicit_null = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(explicit_null.session_tool_budget, None);

    std::fs::write(
        &layout.service_config_path,
        r#"{
      "auth":{"mode":"local_dev_single_user"},
      "bind_address":"127.0.0.1:50051",
      "session_tool_budget": 64,
      "chat_model":{"provider":"stub"}
    }"#,
    )?;
    let capped = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(capped.session_tool_budget, Some(64));

    std::fs::write(
        &layout.service_config_path,
        r#"{
      "auth":{"mode":"local_dev_single_user"},
      "bind_address":"127.0.0.1:50051",
      "session_tool_budget": 0,
      "chat_model":{"provider":"stub"}
    }"#,
    )?;
    let error =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))
            .expect_err("zero session tool budget must fail");
    assert!(error.to_string().contains("session_tool_budget"));
    Ok(())
}

#[test]
fn daily_skill_invalid_flag_is_rejected_by_config_loader() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::env::set_var("ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED", "invalid");
    let result =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir));
    clear_service_env();
    assert!(result.is_err(), "invalid daily-use flag must fail startup");
    Ok(())
}

#[test]
fn daily_skill_flag_defaults_on_and_parses_explicit_values() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    assert!(
        zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir.clone())
        )?
        .skill_daily_use_ui_enabled
    );
    for (raw, expected) in [("true", true), ("false", false)] {
        std::env::set_var("ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED", raw);
        let result = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir.clone()),
        );
        clear_service_env();
        assert_eq!(result?.skill_daily_use_ui_enabled, expected);
    }
    Ok(())
}

#[test]
fn single_request_configuration_requires_outer_limits() -> anyhow::Result<()> {
    let _guard = env_lock();
    clear_service_env();
    let key = "ZEN_AGENT_MODEL_SINGLE_REQUEST_MAX_OUTPUT_TOKENS";
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.service_config_path,
        r#"{"auth":{"mode":"local_dev_single_user"},"bind_address":"127.0.0.1:50051","chat_model":{"provider":"openai-compatible","base_url":"http://127.0.0.1:9","model":"test-model","api_key_env":"TEST_KEY"}}"#,
    )?;
    unsafe {
        std::env::set_var(key, "4096");
    }
    let unsafe_default = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    );
    unsafe {
        std::env::remove_var(key);
    }
    assert!(
        unsafe_default.is_err(),
        "single-request mode must refuse outer retry defaults"
    );
    std::fs::write(
        &layout.service_config_path,
        r#"{"auth":{"mode":"local_dev_single_user"},"bind_address":"127.0.0.1:50051","chat_model":{"provider":"openai-compatible","base_url":"http://127.0.0.1:9","model":"test-model","api_key_env":"TEST_KEY","reliability":{"transient_recovery_enabled":false,"max_attempts_per_provider":1,"max_total_attempts":1,"client_rebuild_after_failures":null,"fallback":{"enabled":false,"routes":[]}}}}"#,
    )?;
    for value in ["4096", "0", "bad"] {
        unsafe {
            std::env::set_var(key, value);
        }
        let result = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir.clone()),
        );
        unsafe {
            std::env::remove_var(key);
        }
        assert_eq!(
            result.is_ok(),
            value == "4096",
            "invalid token cap or unsafe retry settings must fail closed: {:?}",
            result.as_ref().err()
        );
    }
    clear_service_env();
    Ok(())
}
