use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use zen_agent_service::config::ResolvedChatModelConfig;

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
fn resolved_service_config_prefers_explicit_then_env_then_profile_then_default() -> anyhow::Result<()>
{
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    std::fs::write(
        &layout.service_config_path,
        r#"{
  "bind_address":"127.0.0.1:50111",
  "database_url":"sqlite://./.zen-agent/custom.sqlite3",
  "chat_model": {
    "provider":"openai-compatible",
    "base_url":"http://127.0.0.1:11434/v1",
    "model":"profile-model",
    "api_key_env":"PROFILE_API_KEY",
    "timeout_secs":41
  }
}"#,
    )?;

    let profile_only =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir.clone()))?;
    assert_eq!(profile_only.bind_address, "127.0.0.1:50111".parse()?);
    assert_eq!(
        profile_only.database_url,
        "sqlite://./.zen-agent/custom.sqlite3"
    );
    assert_eq!(
        profile_only.chat_model,
        ResolvedChatModelConfig::OpenAiCompatible {
            base_url: "http://127.0.0.1:11434/v1".to_owned(),
            model: "profile-model".to_owned(),
            api_key_env: "PROFILE_API_KEY".to_owned(),
            timeout_secs: 41,
        }
    );

    std::env::set_var("ZEN_AGENT_BIND_ADDRESS", "127.0.0.1:50112");
    std::env::set_var("ZEN_AGENT_MODEL_PROVIDER", "openai-compatible");
    std::env::set_var("ZEN_AGENT_MODEL_BASE_URL", "http://127.0.0.1:12456/v1");
    std::env::set_var("ZEN_AGENT_MODEL_NAME", "env-model");
    std::env::set_var("ZEN_AGENT_MODEL_API_KEY_ENV", "ENV_API_KEY");
    std::env::set_var("ZEN_AGENT_MODEL_TIMEOUT_SECS", "52");
    let env_override =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir.clone()))?;
    assert_eq!(env_override.bind_address, "127.0.0.1:50112".parse()?);
    assert_eq!(
        env_override.chat_model,
        ResolvedChatModelConfig::OpenAiCompatible {
            base_url: "http://127.0.0.1:12456/v1".to_owned(),
            model: "env-model".to_owned(),
            api_key_env: "ENV_API_KEY".to_owned(),
            timeout_secs: 52,
        }
    );
    std::env::remove_var("ZEN_AGENT_BIND_ADDRESS");
    std::env::remove_var("ZEN_AGENT_MODEL_PROVIDER");
    std::env::remove_var("ZEN_AGENT_MODEL_BASE_URL");
    std::env::remove_var("ZEN_AGENT_MODEL_NAME");
    std::env::remove_var("ZEN_AGENT_MODEL_API_KEY_ENV");
    std::env::remove_var("ZEN_AGENT_MODEL_TIMEOUT_SECS");

    let explicit = zen_agent_service::config::resolve_service_config(
        Some("127.0.0.1:50113".parse()?),
        Some("sqlite:///tmp/explicit.sqlite3".to_owned()),
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(explicit.bind_address, "127.0.0.1:50113".parse()?);
    assert_eq!(explicit.database_url, "sqlite:///tmp/explicit.sqlite3");
    Ok(())
}

#[test]
fn resolved_service_config_defaults_to_stub_model() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;

    assert_eq!(config.chat_model, ResolvedChatModelConfig::Stub);
    Ok(())
}

#[test]
fn resolved_service_config_rejects_incomplete_openai_compatible_profile() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    std::fs::write(
        &layout.service_config_path,
        r#"{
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
