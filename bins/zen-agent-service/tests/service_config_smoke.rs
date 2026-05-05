use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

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
        r#"{"bind_address":"127.0.0.1:50111","database_url":"sqlite://./.zen-agent/custom.sqlite3"}"#,
    )?;

    let profile_only =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir.clone()))?;
    assert_eq!(profile_only.bind_address, "127.0.0.1:50111".parse()?);
    assert_eq!(
        profile_only.database_url,
        "sqlite://./.zen-agent/custom.sqlite3"
    );

    std::env::set_var("ZEN_AGENT_BIND_ADDRESS", "127.0.0.1:50112");
    let env_override =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir.clone()))?;
    assert_eq!(env_override.bind_address, "127.0.0.1:50112".parse()?);
    std::env::remove_var("ZEN_AGENT_BIND_ADDRESS");

    let explicit = zen_agent_service::config::resolve_service_config(
        Some("127.0.0.1:50113".parse()?),
        Some("sqlite:///tmp/explicit.sqlite3".to_owned()),
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(explicit.bind_address, "127.0.0.1:50113".parse()?);
    assert_eq!(explicit.database_url, "sqlite:///tmp/explicit.sqlite3");
    Ok(())
}
