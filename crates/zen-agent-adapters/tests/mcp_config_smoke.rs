use std::fs;

use anyhow::Result;
use tempfile::tempdir;
use zen_agent_adapters::load_mcp_server_configs_from_dir;

#[test]
fn mcp_config_loader_accepts_stdio_read_only_server_without_secret_values() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
display_name = "Docs Server"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
working_dir = "."
env_keys = ["DOCS_TOKEN"]
timeout_secs = 8
startup_policy = "manual"
allowed_tool_name_prefixes = ["search_"]
allowed_resource_uri_prefixes = ["file:///"]
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    let config = &report.configs[0];
    assert_eq!(config.server_id, "docs");
    assert_eq!(config.transport, "stdio");
    assert_eq!(config.env_keys, vec!["DOCS_TOKEN".to_owned()]);
    assert_eq!(config.read_only, true);
    assert!(!format!("{config:?}").contains("secret"));
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_non_stdio_and_non_read_only_servers() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("bad.toml"),
        r#"
server_id = "bad"
display_name = "Bad Server"
enabled = true
transport = "http"
command = "node"
args = []
timeout_secs = 8
startup_policy = "manual"
read_only = false
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].reason_code, "mcp.config.invalid_transport");
    assert!(report.errors[0].message.contains("stdio"));
    Ok(())
}

#[test]
fn mcp_config_loader_uses_v0_6_5_read_only_reason_code() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("write.toml"),
        r#"
server_id = "write"
display_name = "Write Server"
enabled = true
transport = "stdio"
command = "node"
args = []
timeout_secs = 8
startup_policy = "manual"
read_only = false
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(
        report.errors[0].reason_code,
        "mcp.config.read_only_required"
    );
    Ok(())
}

#[test]
fn mcp_config_loader_uses_invalid_shape_for_malformed_toml() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(mcp_dir.join("broken.toml"), "not = [valid")?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].reason_code, "mcp.config.invalid_shape");
    Ok(())
}

#[test]
fn mcp_config_loader_ignores_disabled_servers_but_reports_them() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("disabled.toml"),
        r#"
server_id = "off"
display_name = "Off"
enabled = false
transport = "stdio"
command = "node"
args = []
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert_eq!(report.configs[0].enabled, false);
    assert_eq!(report.disabled_count, 1);
    Ok(())
}
