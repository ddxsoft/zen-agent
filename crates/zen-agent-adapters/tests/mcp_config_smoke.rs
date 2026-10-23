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
    assert!(config.read_only);
    assert!(!format!("{config:?}").contains("secret"));
    Ok(())
}

#[test]
fn mcp_config_loader_accepts_runtime_declared_stdio_server_with_script_entrypoint() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("runtime-docs.toml"),
        r#"
server_id = "runtime_docs"
display_name = "Runtime Docs"
enabled = true
transport = "stdio"
runtime_kind = "node"
script_entrypoint = "servers/docs.js"
args = ["--stdio"]
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    let config = &report.configs[0];
    assert_eq!(config.command, None);
    assert_eq!(config.runtime_kind.as_deref(), Some("node"));
    assert_eq!(config.script_entrypoint.as_deref(), Some("servers/docs.js"));
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_runtime_declared_stdio_unsafe_script_entrypoint() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("unsafe-runtime.toml"),
        r#"
server_id = "unsafe_runtime"
enabled = true
transport = "stdio"
runtime_kind = "node"
script_entrypoint = "../outside.js"
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(
        report.errors[0].reason_code,
        "mcp.config.script_entrypoint_invalid"
    );
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_unsupported_transport_and_non_read_only_stdio_servers() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("bad.toml"),
        r#"
server_id = "bad"
display_name = "Bad Server"
enabled = true
transport = "websocket"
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
    assert_eq!(report.errors[0].reason_code, "mcp.transport.unsupported");
    assert!(report.errors[0]
        .message
        .contains("unsupported mcp transport"));
    Ok(())
}

#[test]
fn mcp_config_loader_accepts_https_server_with_explicit_header_bindings() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs-http.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs HTTP"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
connect_timeout_secs = 3
request_timeout_secs = 8
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["search_"]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]
read_only = true
[[credentials]]
credential_ref = "credential.mcp.docs"
env_key = "ZEN_AGENT_MCP_DOCS_TOKEN"
[[header_bindings]]
name = "Authorization"
credential_ref = "credential.mcp.docs"
value_format = "bearer"
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    let config = &report.configs[0];
    assert_eq!(config.server_id, "docs_http");
    assert_eq!(config.transport, "http");
    assert_eq!(
        config.endpoint_url.as_deref(),
        Some("https://mcp.example.test/rpc")
    );
    assert_eq!(config.header_bindings.len(), 1);
    assert_eq!(config.header_bindings[0].name, "Authorization");
    assert_eq!(
        config.header_bindings[0].credential_ref,
        "credential.mcp.docs"
    );
    assert_eq!(config.header_bindings[0].value_format, "bearer");
    assert_eq!(config.credential_definitions.len(), 1);
    assert_eq!(
        config.credential_definitions[0].env_key,
        "ZEN_AGENT_MCP_DOCS_TOKEN"
    );
    assert!(!format!("{config:?}").contains("sk-live-secret"));
    Ok(())
}

#[test]
fn mcp_config_loader_accepts_http_oauth_device_registration() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs-oauth.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs HTTP"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
startup_policy = "manual"
read_only = true
[oauth]
issuer = "https://issuer.example"
client_id = "zen-agent-cli"
scopes = ["mcp.read"]
audience = "https://mcp.example"
grant_policy = "device_authorization"
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    let oauth = report.configs[0]
        .oauth_registration
        .as_ref()
        .expect("oauth registration");
    assert_eq!(oauth.issuer, "https://issuer.example");
    assert_eq!(oauth.client_id, "zen-agent-cli");
    assert_eq!(oauth.scopes, vec!["mcp.read".to_owned()]);
    assert_eq!(oauth.grant_policy, "device_authorization");
    assert_eq!(report.configs[0].header_bindings.len(), 1);
    assert_eq!(report.configs[0].header_bindings[0].name, "Authorization");
    assert_eq!(report.configs[0].header_bindings[0].value_format, "bearer");
    assert_eq!(
        report.configs[0].header_bindings[0].credential_ref,
        "mcp.oauth.docs_http"
    );
    assert!(!format!("{oauth:?}").contains("CLIENT_SECRET_M2_SENTINEL"));
    Ok(())
}

#[test]
fn mcp_config_loader_accepts_http_oauth_pkce_registration() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs-pkce.toml"),
        r#"
server_id = "docs_pkce"
display_name = "Docs PKCE"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
startup_policy = "manual"
read_only = true
[oauth]
issuer = "https://issuer.example"
client_id = "zen-agent-cli"
scopes = ["mcp.read"]
audience = "https://mcp.example"
grant_policy = "authorization_code_pkce"
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    let oauth = report.configs[0]
        .oauth_registration
        .as_ref()
        .expect("oauth registration");
    assert_eq!(oauth.grant_policy, "authorization_code_pkce");
    Ok(())
}

#[test]
fn sse_oauth_gets_a_protected_bearer_binding() -> Result<()> {
    let dir = tempdir()?;
    fs::write(
        dir.path().join("sse.toml"),
        r#"
server_id = "docs_sse"
transport = "sse"
endpoint_url = "https://mcp.example/events"
read_only = true
[oauth]
issuer = "https://issuer.example"
client_id = "zen-agent-cli"
scopes = ["mcp.read"]
grant_policy = "authorization_code_pkce"
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(dir.path())?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        report.configs[0].header_bindings[0].credential_ref,
        "mcp.oauth.docs_sse"
    );
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_oauth_registration_outside_http_or_with_secrets() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    for (file_name, transport, extra) in [
        ("stdio-oauth.toml", "stdio", "command = \"node\"\n"),
        (
            "client-secret.toml",
            "http",
            "endpoint_url = \"https://mcp.example.test/rpc\"\nclient_secret = \"CLIENT_SECRET_M2_SENTINEL\"\n",
        ),
        (
            "endpoint-override.toml",
            "http",
            "endpoint_url = \"https://mcp.example.test/rpc\"\ntoken_endpoint = \"https://issuer.example/token\"\n",
        ),
    ] {
        fs::write(
            mcp_dir.join(file_name),
            format!(
                "server_id = \"{}\"\ntransport = \"{transport}\"\n{extra}read_only = true\n[oauth]\nissuer = \"https://issuer.example\"\nclient_id = \"zen-agent-cli\"\nscopes = [\"mcp.read\"]\ngrant_policy = \"device_authorization\"\n",
                file_name.trim_end_matches(".toml").replace('-', "_")
            ),
        )?;
    }

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 3);
    let rendered_errors = format!("{:?}", report.errors);
    assert!(!rendered_errors.contains("CLIENT_SECRET_M2_SENTINEL"));
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_invalid_oauth_registration_values() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    for (file_name, oauth) in [
        (
            "non-https-issuer.toml",
            "issuer = \"http://issuer.example\"\nclient_id = \"zen-agent-cli\"\nscopes = [\"mcp.read\"]\ngrant_policy = \"device_authorization\"",
        ),
        (
            "empty-scope.toml",
            "issuer = \"https://issuer.example\"\nclient_id = \"zen-agent-cli\"\nscopes = [\"\"]\ngrant_policy = \"device_authorization\"",
        ),
        (
            "duplicate-scope.toml",
            "issuer = \"https://issuer.example\"\nclient_id = \"zen-agent-cli\"\nscopes = [\"mcp.read\", \"mcp.read\"]\ngrant_policy = \"device_authorization\"",
        ),
    ] {
        fs::write(
            mcp_dir.join(file_name),
            format!(
                "server_id = \"{}\"\ntransport = \"http\"\nendpoint_url = \"https://mcp.example.test/rpc\"\nread_only = true\n[oauth]\n{oauth}\n",
                file_name.trim_end_matches(".toml").replace('-', "_")
            ),
        )?;
    }

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 3);
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_invalid_credential_definitions() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    for (file_name, definition) in [
        ("missing-env.toml", "credential_ref = \"credential.mcp.docs\""),
        ("secret-ref.toml", "credential_ref = \"sk-live-secret\"\nenv_key = \"ZEN_AGENT_MCP_DOCS_TOKEN\""),
        ("duplicate.toml", "credential_ref = \"credential.mcp.docs\"\nenv_key = \"ZEN_AGENT_MCP_DOCS_TOKEN\"\n[[credentials]]\ncredential_ref = \"credential.mcp.docs\"\nenv_key = \"ZEN_AGENT_MCP_OTHER_TOKEN\""),
    ] {
        fs::write(
            mcp_dir.join(file_name),
            format!(
                "server_id = \"{}\"\ntransport = \"http\"\nendpoint_url = \"https://mcp.example.test/rpc\"\nread_only = true\n[[credentials]]\n{definition}\n",
                file_name.trim_end_matches(".toml")
            ),
        )?;
    }

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 3);
    Ok(())
}

#[test]
fn mcp_config_loader_accepts_sse_server_with_bounded_timeouts() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs-sse.toml"),
        r#"
server_id = "docs_sse"
display_name = "Docs SSE"
enabled = true
transport = "sse"
endpoint_url = "https://mcp.example.test/events"
timeout_secs = 8
connect_timeout_secs = 3
request_timeout_secs = 8
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["search_"]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]
read_only = true
[[credentials]]
credential_ref = "credential.mcp.docs"
env_key = "ZEN_AGENT_MCP_DOCS_TOKEN"
[[header_bindings]]
name = "X-API-Key"
credential_ref = "credential.mcp.docs"
value_format = "raw"
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    assert_eq!(report.configs[0].transport, "sse");
    assert_eq!(report.configs[0].max_response_bytes, 65536);
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_public_http_without_tls() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("plain-http.toml"),
        r#"
server_id = "plain_http"
enabled = true
transport = "http"
endpoint_url = "http://mcp.example.test/rpc"
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].reason_code, "mcp.transport.tls_required");
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_localhost_without_explicit_allow() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("local.toml"),
        r#"
server_id = "local_http"
enabled = true
transport = "http"
endpoint_url = "http://localhost:8080/rpc"
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(
        report.errors[0].reason_code,
        "mcp.transport.localhost_denied"
    );
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_missing_endpoint_and_secret_like_refs() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("missing-endpoint.toml"),
        r#"
server_id = "missing_endpoint"
enabled = true
transport = "http"
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;
    fs::write(
        mcp_dir.join("secret-ref.toml"),
        r#"
server_id = "secret_ref"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
startup_policy = "manual"
read_only = true
[[header_bindings]]
name = "Authorization"
credential_ref = "sk-live-secret"
value_format = "bearer"
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 2);
    assert_eq!(
        report.errors[0].reason_code,
        "mcp.transport.endpoint.invalid"
    );
    assert_eq!(
        report.errors[1].reason_code,
        "mcp.transport.credential_ref_missing"
    );
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_legacy_or_unsafe_header_bindings() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    for (file_name, binding) in [
        ("legacy.toml", "credential_ref = \"credential.mcp.docs\"\nheader_ref_names = [\"Authorization\"]"),
        ("duplicate.toml", "[[header_bindings]]\nname = \"Authorization\"\ncredential_ref = \"credential.mcp.docs\"\nvalue_format = \"bearer\"\n[[header_bindings]]\nname = \"authorization\"\ncredential_ref = \"credential.mcp.other\"\nvalue_format = \"bearer\""),
        ("hop.toml", "[[header_bindings]]\nname = \"Connection\"\ncredential_ref = \"credential.mcp.docs\"\nvalue_format = \"raw\""),
        ("format.toml", "[[header_bindings]]\nname = \"X-API-Key\"\ncredential_ref = \"credential.mcp.docs\"\nvalue_format = \"bearer\""),
    ] {
        fs::write(
            mcp_dir.join(file_name),
            format!(
                "server_id = \"{}\"\ntransport = \"http\"\nendpoint_url = \"https://mcp.example.test/rpc\"\nread_only = true\n{binding}\n",
                file_name.trim_end_matches(".toml")
            ),
        )?;
    }

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;

    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 4);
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
    assert!(!report.configs[0].enabled);
    assert_eq!(report.disabled_count, 1);
    Ok(())
}

#[test]
fn mcp_config_accepts_operator_attest_read_only_with_allowlist() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("tavily.toml"),
        r#"
server_id = "tavily"
enabled = true
transport = "stdio"
command = "npx.cmd"
args = ["-y", "tavily-mcp@latest"]
read_only = true
operator_attest_read_only = true
allowed_tool_names = ["tavily_search"]
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.configs.len(), 1);
    assert!(report.configs[0].operator_attest_read_only);
    Ok(())
}

#[test]
fn mcp_config_rejects_operator_attest_without_allowlist() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("bad.toml"),
        r#"
server_id = "bad"
enabled = true
transport = "stdio"
command = "npx.cmd"
read_only = true
operator_attest_read_only = true
allowed_tool_names = []
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(report.configs.is_empty());
    assert_eq!(report.errors.len(), 1);
    assert_eq!(
        report.errors[0].reason_code,
        "mcp.config.attest_requires_allowlist"
    );
    Ok(())
}

#[test]
fn mcp_config_defaults_tool_execution_timeout_to_30() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
timeout_secs = 8
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    assert_eq!(report.configs[0].tool_execution_timeout_secs, 30);
    Ok(())
}

#[test]
fn mcp_config_accepts_tool_execution_timeout_300() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
timeout_secs = 8
tool_execution_timeout_secs = 300
startup_policy = "manual"
read_only = true
"#,
    )?;

    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert_eq!(report.configs.len(), 1);
    assert!(report.errors.is_empty());
    assert_eq!(report.configs[0].tool_execution_timeout_secs, 300);
    Ok(())
}

#[test]
fn mcp_config_rejects_tool_execution_timeout_zero_and_301() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    for value in [0_u64, 301_u64] {
        fs::write(
            mcp_dir.join("docs.toml"),
            format!(
                r#"
server_id = "docs"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
timeout_secs = 8
tool_execution_timeout_secs = {value}
startup_policy = "manual"
read_only = true
"#
            ),
        )?;
        let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
        assert!(report.configs.is_empty(), "value={value}");
        assert_eq!(report.errors.len(), 1, "value={value}");
        assert!(
            report.errors[0]
                .message
                .contains("tool_execution_timeout_secs"),
            "value={value} message={}",
            report.errors[0].message
        );
    }
    Ok(())
}

#[test]
fn mcp_config_accepts_timeout_secs_120_and_rejects_121() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("ok.toml"),
        r#"
server_id = "ok"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
timeout_secs = 120
startup_policy = "manual"
read_only = true
"#,
    )?;
    let ok = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert_eq!(ok.configs.len(), 1);
    assert!(ok.errors.is_empty());
    assert_eq!(ok.configs[0].timeout_secs, 120);

    fs::write(
        mcp_dir.join("bad.toml"),
        r#"
server_id = "bad"
enabled = true
transport = "stdio"
command = "node"
args = ["server.js"]
timeout_secs = 121
startup_policy = "manual"
read_only = true
"#,
    )?;
    let bad = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(bad
        .errors
        .iter()
        .any(|error| error.message.contains("between 1 and 120")));
    Ok(())
}

#[test]
fn mcp_config_accepts_request_timeout_secs_120_and_rejects_121() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("ok.toml"),
        r#"
server_id = "ok"
enabled = true
transport = "http"
endpoint_url = "https://example.com/mcp"
timeout_secs = 120
connect_timeout_secs = 8
request_timeout_secs = 120
startup_policy = "manual"
read_only = true
[[credentials]]
credential_ref = "credential.mcp.ok"
env_key = "OK_TOKEN"
[[header_bindings]]
name = "Authorization"
credential_ref = "credential.mcp.ok"
value_format = "bearer"
"#,
    )?;
    let ok = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert_eq!(ok.configs.len(), 1);
    assert!(ok.errors.is_empty());
    assert_eq!(ok.configs[0].request_timeout_secs, 120);

    fs::write(
        mcp_dir.join("bad.toml"),
        r#"
server_id = "bad"
enabled = true
transport = "http"
endpoint_url = "https://example.com/mcp"
timeout_secs = 120
connect_timeout_secs = 8
request_timeout_secs = 121
startup_policy = "manual"
read_only = true
[[credentials]]
credential_ref = "credential.mcp.bad"
env_key = "BAD_TOKEN"
[[header_bindings]]
name = "Authorization"
credential_ref = "credential.mcp.bad"
value_format = "bearer"
"#,
    )?;
    let bad = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(bad
        .errors
        .iter()
        .any(|error| error.message.contains("between 1 and 120")));
    Ok(())
}

#[test]
fn mcp_config_loader_requires_explicit_opt_in_for_private_http() -> Result<()> {
    for opt_in in [None, Some(false), Some(true)] {
        let dir = tempdir()?;
        let flag = opt_in
            .map(|v| format!("allow_insecure_http = {v}\n"))
            .unwrap_or_default();
        fs::write(dir.path().join("internal.toml"), format!(
            "server_id = \"internal\"\ntransport = \"http\"\nendpoint_url = \"http://internal-mcp:8088/mcp\"\nread_only = true\nallowed_tool_names = [\"read\"]\n{flag}"))?;
        let report = load_mcp_server_configs_from_dir(dir.path())?;
        if opt_in == Some(true) {
            assert_eq!(report.configs.len(), 1);
            assert!(report.errors.is_empty());
        } else {
            assert!(report.configs.is_empty());
            assert_eq!(report.errors[0].reason_code, "mcp.transport.tls_required");
        }
    }
    Ok(())
}
