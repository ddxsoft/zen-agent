use anyhow::Result;
use std::path::PathBuf;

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
    assert_eq!(
        service_config
            .background_scheduler
            .as_ref()
            .and_then(|scheduler| scheduler.enabled),
        Some(true)
    );
    assert_eq!(
        service_config
            .background_scheduler
            .as_ref()
            .and_then(|scheduler| scheduler.tick_interval_ms),
        Some(100)
    );
    assert_eq!(service_config.chat_model.provider, "stub");
    assert_eq!(service_config.chat_model.base_url, None);
    assert_eq!(service_config.chat_model.model, None);
    assert_eq!(
        service_config.chat_model.api_key_env.as_deref(),
        Some("OPENAI_API_KEY")
    );
    assert_eq!(service_config.chat_model.timeout_secs, Some(30));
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
fn service_profile_config_round_trips_chat_model_block() -> Result<()> {
    let config = zen_agent_core::ServiceProfileConfig {
        bind_address: "127.0.0.1:50061".to_owned(),
        database_url: Some("sqlite:///tmp/zen-agent.sqlite3".to_owned()),
        workspace_root: Some("/tmp/zen-agent-workspace".to_owned()),
        background_scheduler: Some(zen_agent_core::BackgroundSchedulerProfileConfig {
            enabled: Some(true),
            tick_interval_ms: Some(250),
        }),
        chat_model: zen_agent_core::ChatModelProfileConfig {
            provider: "openai-compatible".to_owned(),
            base_url: Some("http://127.0.0.1:11434/v1".to_owned()),
            model: Some("gpt-4.1-mini".to_owned()),
            api_key_env: Some("ZEN_AGENT_REAL_API_KEY".to_owned()),
            timeout_secs: Some(45),
        },
    };

    let payload = serde_json::to_string_pretty(&config)?;
    let decoded: zen_agent_core::ServiceProfileConfig = serde_json::from_str(&payload)?;

    assert_eq!(decoded, config);
    Ok(())
}
