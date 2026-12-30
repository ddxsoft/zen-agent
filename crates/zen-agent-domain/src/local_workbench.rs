use std::net::SocketAddr;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::is_sensitive_workspace_path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    #[default]
    TeamEnforced,
    LocalDevSingleUser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalWorkbenchProfileConfig {
    #[serde(default)]
    pub enabled: bool,
    pub listen_address: String,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub static_dir: Option<String>,
    #[serde(default = "default_workbench_max_sse_connections")]
    pub max_sse_connections: usize,
}

fn default_workbench_max_sse_connections() -> usize {
    8
}

pub fn path_contains_sensitive_static_component(path: &Path) -> bool {
    for component in path.components() {
        if let std::path::Component::Normal(segment) = component {
            let lowered = segment.to_string_lossy().to_ascii_lowercase();
            let cleaned = lowered
                .split(':')
                .next()
                .unwrap_or(&lowered)
                .trim_end_matches(['.', ' ']);
            if matches!(cleaned, ".zen-agent" | ".git" | ".ssh") {
                return true;
            }
        }
    }
    is_sensitive_workspace_path(&path.to_string_lossy())
}

pub fn validate_local_workbench_static_dir_syntax(raw: &str) -> anyhow::Result<()> {
    const MAX_STATIC_DIR_BYTES: usize = 512;
    if raw.is_empty()
        || raw.len() > MAX_STATIC_DIR_BYTES
        || raw.trim().is_empty()
        || raw.trim() != raw
        || raw.chars().any(|ch| ch.is_control())
    {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    let raw_path = Path::new(raw);
    if !raw_path.is_absolute() && (raw.contains('\\') || raw.contains(':')) {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    for component in raw_path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            anyhow::bail!("workbench.invalid_static_dir");
        }
        if let std::path::Component::Prefix(prefix) = component {
            if !raw_path.is_absolute()
                || matches!(
                    prefix.kind(),
                    std::path::Prefix::UNC(..)
                        | std::path::Prefix::VerbatimUNC(..)
                        | std::path::Prefix::DeviceNS(..)
                )
            {
                anyhow::bail!("workbench.invalid_static_dir");
            }
        }
    }
    if path_contains_sensitive_static_component(raw_path) {
        anyhow::bail!("workbench.invalid_static_dir");
    }
    Ok(())
}

pub fn validate_local_workbench_origin(raw: &str) -> anyhow::Result<String> {
    const MAX_ORIGIN_BYTES: usize = 512;
    if raw.is_empty()
        || raw.len() > MAX_ORIGIN_BYTES
        || raw.trim() != raw
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        || raw.contains('*')
        || raw.ends_with('/')
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let Some((_, authority_and_more)) = raw.split_once("://") else {
        anyhow::bail!("workbench.invalid_allowed_origin");
    };
    if authority_and_more.is_empty()
        || authority_and_more.ends_with(':')
        || authority_and_more.contains(['/', '\\', '?', '#', '@'])
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let url =
        url::Url::parse(raw).map_err(|_| anyhow::anyhow!("workbench.invalid_allowed_origin"))?;
    let scheme = url.scheme();
    if !matches!(scheme, "http" | "https" | "tauri" | "app")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.path().is_empty() || url.path() == "/")
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    if url.port() == Some(0) {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let Some(host) = url.host_str() else {
        anyhow::bail!("workbench.invalid_allowed_origin");
    };
    if matches!(scheme, "http" | "https") {
        if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
            anyhow::bail!("workbench.invalid_allowed_origin");
        }
    } else if host.is_empty()
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    let mut origin = format!("{scheme}://{host}");
    if let Some(port) = url.port() {
        origin.push(':');
        origin.push_str(&port.to_string());
    }
    Ok(origin)
}

/// Pure, filesystem-free validation of `[local_workbench]` fields (loopback listen address,
/// allowed origins, SSE limits, and port conflict checks). Callers performing filesystem
/// canonicalization of `static_dir` should run `validate_local_workbench_static_dir_syntax`
/// or their filesystem-backed static directory validator alongside this helper.
pub fn validate_local_workbench_profile_syntax(
    configured: &LocalWorkbenchProfileConfig,
    bind_address: Option<SocketAddr>,
    mobile_http_listen_address: Option<SocketAddr>,
) -> anyhow::Result<(SocketAddr, Vec<String>)> {
    let listen_address: SocketAddr = configured
        .listen_address
        .parse()
        .map_err(|_| anyhow::anyhow!("workbench.non_loopback_listen_forbidden"))?;
    if !listen_address.ip().is_loopback() {
        anyhow::bail!("workbench.non_loopback_listen_forbidden");
    }
    if configured.allowed_origins.len() > 16
        || (configured.allowed_origins.is_empty() && configured.static_dir.is_none())
    {
        anyhow::bail!("workbench.invalid_allowed_origin");
    }
    if !(1..=16).contains(&configured.max_sse_connections) {
        anyhow::bail!("workbench.invalid_sse_limit");
    }
    let mut allowed_origins = Vec::new();
    for raw in &configured.allowed_origins {
        let origin = validate_local_workbench_origin(raw)?;
        if !allowed_origins.contains(&origin) {
            allowed_origins.push(origin);
        }
    }
    let port = listen_address.port();
    if port != 0
        && (bind_address.is_some_and(|address| address.port() == port)
            || mobile_http_listen_address.is_some_and(|address| address.port() == port))
    {
        anyhow::bail!("workbench.listen_address_conflict");
    }
    Ok((listen_address, allowed_origins))
}
