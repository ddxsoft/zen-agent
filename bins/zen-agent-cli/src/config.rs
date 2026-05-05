use anyhow::Result;
use std::env;
use std::path::PathBuf;
use zen_agent_core::{load_client_profile_config, LocalProfileLayout};

pub const DEFAULT_SERVICE_ENDPOINT: &str = "http://127.0.0.1:50051";

pub fn default_profile_dir() -> PathBuf {
    PathBuf::from(".zen-agent")
}

pub fn service_endpoint_with_profile(
    explicit: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<String> {
    if let Some(endpoint) = explicit {
        return Ok(endpoint);
    }

    if let Ok(endpoint) = env::var("ZEN_AGENT_ENDPOINT") {
        return Ok(endpoint);
    }

    let profile_dir = explicit_profile_dir.unwrap_or_else(default_profile_dir);
    let layout = LocalProfileLayout::from_profile_dir(profile_dir);
    if let Some(config) = load_client_profile_config(&layout.client_config_path)? {
        return Ok(config.service_endpoint);
    }

    Ok(DEFAULT_SERVICE_ENDPOINT.to_owned())
}

pub fn service_endpoint(explicit: Option<String>) -> String {
    service_endpoint_with_profile(explicit, None)
        .expect("service endpoint resolution should succeed with default configuration")
}
