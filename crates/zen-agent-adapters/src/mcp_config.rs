use std::{fs, path::Path};

use anyhow::{anyhow, Result};
use serde::Deserialize;
use zen_agent_domain::McpServerId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerConfig {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub env_keys: Vec<String>,
    pub timeout_secs: u64,
    pub startup_policy: String,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpConfigError {
    pub file_name: String,
    pub reason_code: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpConfigLoadReport {
    pub configs: Vec<McpServerConfig>,
    pub errors: Vec<McpConfigError>,
    pub disabled_count: usize,
}

#[derive(Debug, Deserialize)]
struct RawMcpServerConfig {
    server_id: String,
    display_name: Option<String>,
    enabled: Option<bool>,
    transport: String,
    command: String,
    args: Option<Vec<String>>,
    working_dir: Option<String>,
    env_keys: Option<Vec<String>>,
    timeout_secs: Option<u64>,
    startup_policy: Option<String>,
    allowed_tool_name_prefixes: Option<Vec<String>>,
    allowed_resource_uri_prefixes: Option<Vec<String>>,
    read_only: Option<bool>,
}

pub fn load_mcp_server_configs_from_dir(path: &Path) -> Result<McpConfigLoadReport> {
    let mut report = McpConfigLoadReport::default();
    if !path.exists() {
        return Ok(report);
    }

    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let file_path = entry.path();
        if file_path.extension().and_then(|value| value.to_str()) != Some("toml") {
            continue;
        }
        let file_name = file_path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("<unknown>")
            .to_owned();
        match load_one(&file_path) {
            Ok(config) => {
                if !config.enabled {
                    report.disabled_count += 1;
                }
                report.configs.push(config);
            }
            Err(error) => report.errors.push(McpConfigError {
                file_name,
                reason_code: classify_config_error(&error.to_string()).to_owned(),
                message: error.to_string(),
            }),
        }
    }

    report
        .configs
        .sort_by(|left, right| left.server_id.cmp(&right.server_id));
    report
        .errors
        .sort_by(|left, right| left.file_name.cmp(&right.file_name));
    Ok(report)
}

fn load_one(path: &Path) -> Result<McpServerConfig> {
    let raw: RawMcpServerConfig = toml::from_str(&fs::read_to_string(path)?)?;
    McpServerId::new(raw.server_id.clone())?;
    if raw.transport != "stdio" {
        return Err(anyhow!("mcp transport must be stdio in v0.6.2 M1"));
    }
    if raw.read_only != Some(true) {
        return Err(anyhow!("mcp read_only must be true in v0.6.2"));
    }
    if raw.command.trim().is_empty() {
        return Err(anyhow!("mcp command must not be empty"));
    }
    let timeout_secs = raw.timeout_secs.unwrap_or(8);
    if timeout_secs == 0 || timeout_secs > 60 {
        return Err(anyhow!("mcp timeout_secs must be between 1 and 60"));
    }

    Ok(McpServerConfig {
        server_id: raw.server_id,
        display_name: raw.display_name.unwrap_or_else(|| "MCP Server".to_owned()),
        enabled: raw.enabled.unwrap_or(true),
        transport: raw.transport,
        command: raw.command,
        args: raw.args.unwrap_or_default(),
        working_dir: raw.working_dir,
        env_keys: raw.env_keys.unwrap_or_default(),
        timeout_secs,
        startup_policy: raw.startup_policy.unwrap_or_else(|| "manual".to_owned()),
        allowed_tool_name_prefixes: raw.allowed_tool_name_prefixes.unwrap_or_default(),
        allowed_resource_uri_prefixes: raw.allowed_resource_uri_prefixes.unwrap_or_default(),
        read_only: raw.read_only.unwrap_or(false),
    })
}

fn classify_config_error(message: &str) -> &'static str {
    if message.contains("transport") {
        "mcp.config.invalid_transport"
    } else if message.contains("read_only") {
        "mcp.config.read_only_required"
    } else if message.contains("command") {
        "mcp.config.command_blocked"
    } else if message.contains("server_id") {
        "mcp.config.invalid_shape"
    } else {
        "mcp.config.invalid_shape"
    }
}
