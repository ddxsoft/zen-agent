use anyhow::{Context, Result};
use std::env;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use zen_agent_core::{load_service_profile_config, LocalProfileLayout};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedServiceConfig {
    pub bind_address: SocketAddr,
    pub database_url: String,
    pub profile_dir: PathBuf,
}

pub fn default_bind_address() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051)
}

pub fn default_database_url() -> String {
    "sqlite://./.zen-agent/state.sqlite3".to_owned()
}

pub fn default_profile_dir() -> PathBuf {
    PathBuf::from(".zen-agent")
}

pub fn resolve_service_config(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<ResolvedServiceConfig> {
    let profile_dir = explicit_profile_dir
        .or_else(|| env::var_os("ZEN_AGENT_PROFILE_DIR").map(PathBuf::from))
        .unwrap_or_else(default_profile_dir);
    let layout = LocalProfileLayout::from_profile_dir(&profile_dir);
    let profile = load_service_profile_config(&layout.service_config_path)?;

    let bind_address = if let Some(bind_address) = explicit_bind_address {
        bind_address
    } else if let Some(raw) = env::var_os("ZEN_AGENT_BIND_ADDRESS") {
        raw.to_string_lossy()
            .parse()
            .context("invalid ZEN_AGENT_BIND_ADDRESS")?
    } else if let Some(bind_address) = profile.as_ref().map(|config| config.bind_address.as_str()) {
        bind_address
            .parse()
            .context("invalid bind_address in profile service.json")?
    } else {
        default_bind_address()
    };

    let database_url = explicit_database_url
        .or_else(|| env::var("ZEN_AGENT_DATABASE_URL").ok())
        .or_else(|| profile.and_then(|config| config.database_url))
        .unwrap_or_else(|| layout.database_url());

    Ok(ResolvedServiceConfig {
        bind_address,
        database_url,
        profile_dir,
    })
}
