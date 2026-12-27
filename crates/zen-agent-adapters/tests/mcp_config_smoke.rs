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
fn mcp_config_loader_requires_mutation_tools_for_write_mode() -> Result<()> {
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
        "mcp.config.mutation_tools_required"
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

fn load_single_toml(contents: &str) -> Result<zen_agent_adapters::McpConfigLoadReport> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(mcp_dir.join("server.toml"), contents)?;
    load_mcp_server_configs_from_dir(&mcp_dir)
}

fn assert_single_config_error(contents: &str, expected_reason_code: &str) -> Result<()> {
    let report = load_single_toml(contents)?;
    assert!(
        report.configs.is_empty(),
        "expected config rejection but got {:?}",
        report.configs
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!(
        report.errors[0].reason_code, expected_reason_code,
        "unexpected reason code with message: {}",
        report.errors[0].message
    );
    Ok(())
}

fn valid_write_config_toml(extra: &str) -> String {
    format!(
        r#"
server_id = "doc_writer"
display_name = "Workspace Doc Writer"
enabled = true
transport = "stdio"
command = "bundles/doc-writer/server"
read_only = false
allowed_tool_names = ["read_doc", "write_doc"]
allowed_mutation_tools = ["write_doc"]
mutation_risk_class = "write_workspace"
mutation_scope = "docs/out"
{extra}
"#
    )
}

#[test]
fn mcp_config_loader_accepts_stdio_write_config_and_defaults() -> Result<()> {
    let report = load_single_toml(&valid_write_config_toml(""))?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.configs.len(), 1);
    let config = &report.configs[0];
    assert!(!config.read_only);
    assert_eq!(config.allowed_mutation_tools, vec!["write_doc".to_owned()]);
    assert_eq!(
        config.mutation_risk_class.as_deref(),
        Some("write_workspace")
    );
    assert_eq!(config.mutation_scope.as_deref(), Some("docs/out"));
    assert_eq!(config.mutation_grant_ttl_secs, 86_400);
    assert_eq!(config.mutation_max_input_bytes, 65_536);
    assert_eq!(config.mutation_max_output_bytes, 131_072);

    let report = load_single_toml(&valid_write_config_toml(
        "max_response_bytes = 65536\nmutation_grant_ttl_secs = 60\nmutation_max_input_bytes = 1024\nmutation_max_output_bytes = 1024",
    ))?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let config = &report.configs[0];
    assert_eq!(config.mutation_grant_ttl_secs, 60);
    assert_eq!(config.mutation_max_input_bytes, 1024);
    assert_eq!(config.mutation_max_output_bytes, 1024);

    let report = load_single_toml(&valid_write_config_toml("max_response_bytes = 65536\n"))?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.configs[0].mutation_max_output_bytes, 65_536);
    Ok(())
}

#[test]
fn mcp_config_loader_requires_explicit_read_only_when_omitted() -> Result<()> {
    let toml = r#"
server_id = "omitted"
transport = "stdio"
command = "node"
"#;
    assert_single_config_error(toml, "mcp.config.read_only_required")
}

#[test]
fn mcp_config_loader_validates_remote_write_tls_origin_risk_and_scope_matrix() -> Result<()> {
    // 1. Valid http + write_external + https endpoint (no mutation_scope)
    let valid_http = r#"
server_id = "github_remote"
display_name = "GitHub Remote"
transport = "http"
endpoint_url = "https://mcp.example.com/rpc"
read_only = false
allowed_tool_names = ["list_issues", "create_issue"]
allowed_mutation_tools = ["create_issue"]
mutation_risk_class = "write_external"
"#;
    let dir = tempfile::tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(mcp_dir.join("github_remote.toml"), valid_http)?;
    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(report.errors.is_empty(), "unexpected errors: {:?}", report.errors);
    assert_eq!(report.configs.len(), 1);
    assert_eq!(
        report.configs[0].mutation_risk_class.as_deref(),
        Some("write_external")
    );
    assert_eq!(report.configs[0].mutation_scope, None);

    // 2. Valid sse + vcs_mutation + IPv6 loopback http://[::1]:8080/sse + allow_localhost = true
    let valid_sse_loopback = r#"
server_id = "vcs_remote"
display_name = "VCS Remote"
transport = "sse"
endpoint_url = "http://[::1]:8080/sse"
allow_localhost = true
read_only = false
allowed_tool_names = ["list_prs", "merge_pr"]
allowed_mutation_tools = ["merge_pr"]
mutation_risk_class = "vcs_mutation"
"#;
    let dir2 = tempfile::tempdir()?;
    let mcp_dir2 = dir2.path().join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir2)?;
    std::fs::write(mcp_dir2.join("vcs_remote.toml"), valid_sse_loopback)?;
    let report2 = load_mcp_server_configs_from_dir(&mcp_dir2)?;
    assert!(
        report2.errors.is_empty(),
        "unexpected errors: {:?}",
        report2.errors
    );
    assert_eq!(report2.configs.len(), 1);
    assert_eq!(
        report2.configs[0].mutation_risk_class.as_deref(),
        Some("vcs_mutation")
    );

    // 3. Rejects write mode with allow_insecure_http = true -> mcp.config.write_requires_tls
    for transport in ["http", "sse"] {
        let toml = format!(
            r#"
server_id = "remote_writer"
transport = "{transport}"
endpoint_url = "https://mcp.example.com/rpc"
allow_insecure_http = true
read_only = false
allowed_tool_names = ["create_issue"]
allowed_mutation_tools = ["create_issue"]
mutation_risk_class = "write_external"
"#
        );
        assert_single_config_error(&toml, "mcp.config.write_requires_tls")?;
    }

    // 4. Rejects plain http loopback when allow_localhost = false -> mcp.config.write_requires_tls
    for transport in ["http", "sse"] {
        let toml = format!(
            r#"
server_id = "remote_writer"
transport = "{transport}"
endpoint_url = "http://127.0.0.1:8080/mcp"
allow_localhost = false
read_only = false
allowed_tool_names = ["create_issue"]
allowed_mutation_tools = ["create_issue"]
mutation_risk_class = "write_external"
"#
        );
        assert_single_config_error(&toml, "mcp.config.write_requires_tls")?;
    }

    // 5. Rejects plain http non-loopback even when allow_localhost = true -> mcp.config.write_requires_tls
    for transport in ["http", "sse"] {
        let toml = format!(
            r#"
server_id = "remote_writer"
transport = "{transport}"
endpoint_url = "http://example.com/mcp"
allow_localhost = true
read_only = false
allowed_tool_names = ["create_issue"]
allowed_mutation_tools = ["create_issue"]
mutation_risk_class = "write_external"
"#
        );
        assert_single_config_error(&toml, "mcp.config.write_requires_tls")?;
    }

    // 6. Rejects remote write_workspace -> mcp.config.unsupported_mutation_risk_class
    for transport in ["http", "sse"] {
        let toml = format!(
            r#"
server_id = "remote_writer"
transport = "{transport}"
endpoint_url = "https://mcp.example.test/rpc"
read_only = false
allowed_tool_names = ["write_doc"]
allowed_mutation_tools = ["write_doc"]
mutation_risk_class = "write_workspace"
"#
        );
        assert_single_config_error(&toml, "mcp.config.unsupported_mutation_risk_class")?;
    }

    // 7. Rejects stdio write_external -> mcp.config.unsupported_mutation_risk_class
    let stdio_external = valid_write_config_toml("").replace(
        "mutation_risk_class = \"write_workspace\"",
        "mutation_risk_class = \"write_external\"",
    );
    assert_single_config_error(&stdio_external, "mcp.config.unsupported_mutation_risk_class")?;

    // 8. Rejects remote write with mutation_scope set -> mcp.config.invalid_mutation_scope
    for transport in ["http", "sse"] {
        let toml = format!(
            r#"
server_id = "remote_writer"
transport = "{transport}"
endpoint_url = "https://mcp.example.test/rpc"
read_only = false
allowed_tool_names = ["create_issue"]
allowed_mutation_tools = ["create_issue"]
mutation_risk_class = "write_external"
mutation_scope = "docs/out"
"#
        );
        assert_single_config_error(&toml, "mcp.config.invalid_mutation_scope")?;
    }

    // 9. Rejects URL with userinfo
    let userinfo = r#"
server_id = "remote_writer"
transport = "http"
endpoint_url = "https://user:pass@mcp.example.com/rpc"
read_only = false
allowed_tool_names = ["create_issue"]
allowed_mutation_tools = ["create_issue"]
mutation_risk_class = "write_external"
"#;
    assert_single_config_error(userinfo, "mcp.transport.endpoint.invalid")?;

    Ok(())
}

#[test]
fn mcp_config_loader_rejects_conflicting_read_only_attestation() -> Result<()> {
    let toml = valid_write_config_toml("operator_attest_read_only = true");
    assert_single_config_error(&toml, "mcp.config.conflicting_read_only_attest")
}

#[test]
fn mcp_config_loader_rejects_invalid_mutation_tool_lists() -> Result<()> {
    let base = valid_write_config_toml("");
    let cases = [
        base.replace(
            "allowed_mutation_tools = [\"write_doc\"]",
            "allowed_mutation_tools = [\"missing_doc\"]",
        ),
        base.replace(
            "allowed_mutation_tools = [\"write_doc\"]",
            "allowed_mutation_tools = [\"write_doc\", \"write_doc\"]",
        ),
        base.replace(
            "allowed_tool_names = [\"read_doc\", \"write_doc\"]",
            "allowed_tool_names = [\"read_doc\", \"write_doc\", \"__connect\", \"__disconnect\"]",
        )
        .replace(
            "allowed_mutation_tools = [\"write_doc\"]",
            "allowed_mutation_tools = [\"__connect\"]",
        ),
        base.replace(
            "allowed_tool_names = [\"read_doc\", \"write_doc\"]",
            "allowed_tool_names = [\"read_doc\", \"write_doc\", \"__connect\", \"__disconnect\"]",
        )
        .replace(
            "allowed_mutation_tools = [\"write_doc\"]",
            "allowed_mutation_tools = [\"__disconnect\"]",
        ),
    ];
    for toml in cases {
        assert_single_config_error(&toml, "mcp.config.mutation_tools_not_in_allowlist")?;
    }
    Ok(())
}

#[test]
fn mcp_config_loader_validates_mutation_risk_class() -> Result<()> {
    let base = valid_write_config_toml("");
    let missing = base.replace("mutation_risk_class = \"write_workspace\"\n", "");
    assert_single_config_error(&missing, "mcp.config.unsupported_mutation_risk_class")?;
    for risk_class in ["vcs_mutation", "read_only", "write_external"] {
        let toml = base.replace(
            "mutation_risk_class = \"write_workspace\"",
            &format!("mutation_risk_class = \"{risk_class}\""),
        );
        assert_single_config_error(&toml, "mcp.config.unsupported_mutation_risk_class")?;
    }
    Ok(())
}

#[test]
fn mcp_config_loader_validates_mutation_scope() -> Result<()> {
    let base = valid_write_config_toml("");
    let missing = base.replace("mutation_scope = \"docs/out\"\n", "");
    assert_single_config_error(&missing, "mcp.config.invalid_mutation_scope")?;
    for scope in ["", ".", "../outside", ".zen-agent", ".git", "out:ads"] {
        let toml = base.replace(
            "mutation_scope = \"docs/out\"",
            &format!("mutation_scope = \"{scope}\""),
        );
        assert_single_config_error(&toml, "mcp.config.invalid_mutation_scope")?;
    }
    Ok(())
}

#[test]
fn mcp_config_loader_validates_mutation_grant_ttl() -> Result<()> {
    for ttl in [-1, 59, 604_801] {
        let toml = valid_write_config_toml(&format!("mutation_grant_ttl_secs = {ttl}"));
        assert_single_config_error(&toml, "mcp.config.invalid_mutation_grant_ttl")?;
    }
    Ok(())
}

#[test]
fn mcp_config_loader_validates_mutation_budgets() -> Result<()> {
    for extra in [
        "mutation_max_input_bytes = -1",
        "mutation_max_output_bytes = -1",
        "mutation_max_input_bytes = 1023",
        "mutation_max_input_bytes = 1048577",
        "mutation_max_output_bytes = 1023",
        "mutation_max_output_bytes = 131073",
    ] {
        let toml = valid_write_config_toml(extra);
        assert_single_config_error(&toml, "mcp.config.invalid_mutation_budget")?;
    }
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_mutation_fields_in_read_only_mode() -> Result<()> {
    let base = r#"
server_id = "doc_reader"
transport = "stdio"
command = "node"
read_only = true
allowed_tool_names = ["read_doc", "write_doc"]
"#;
    for extra in [
        "allowed_mutation_tools = [\"write_doc\"]",
        "mutation_risk_class = \"write_workspace\"",
        "mutation_scope = \"docs/out\"",
        "mutation_grant_ttl_secs = 86400",
        "mutation_max_input_bytes = 65536",
        "mutation_max_output_bytes = 65536",
    ] {
        let toml = format!("{base}{extra}\n");
        assert_single_config_error(&toml, "mcp.config.mutation_fields_require_write_mode")?;
    }
    Ok(())
}
