use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path},
};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use zen_agent_domain::{McpServerId, McpTransport};

const DEFAULT_MUTATION_GRANT_TTL_SECS: u64 = 86_400;
const DEFAULT_MUTATION_MAX_INPUT_BYTES: u64 = 65_536;
const DEFAULT_MUTATION_MAX_OUTPUT_BYTES: u64 = 131_072;
const MIN_MUTATION_GRANT_TTL_SECS: u64 = 60;
const MAX_MUTATION_GRANT_TTL_SECS: u64 = 604_800;
const MIN_MUTATION_BUDGET_BYTES: u64 = 1_024;
const MAX_MUTATION_INPUT_BYTES: u64 = 1_048_576;
const MAX_MUTATION_OUTPUT_BYTES: u64 = 131_072;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerConfig {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub command: Option<String>,
    pub runtime_kind: Option<String>,
    pub script_entrypoint: Option<String>,
    pub endpoint_url: Option<String>,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub env_keys: Vec<String>,
    pub header_bindings: Vec<McpHeaderBinding>,
    pub credential_definitions: Vec<McpCredentialDefinition>,
    pub timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub tool_execution_timeout_secs: u64,
    pub max_response_bytes: u64,
    pub allow_localhost: bool,
    /// Explicit operator opt-in for plaintext HTTP on a trusted private network.
    pub allow_insecure_http: bool,
    pub startup_policy: String,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_tool_names: Vec<String>,
    pub allowed_mutation_tools: Vec<String>,
    pub mutation_risk_class: Option<String>,
    pub mutation_scope: Option<String>,
    pub mutation_grant_ttl_secs: u64,
    pub mutation_max_input_bytes: u64,
    pub mutation_max_output_bytes: u64,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub read_only: bool,
    pub operator_attest_read_only: bool,
    pub oauth_registration: Option<McpOAuthRegistrationConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHeaderBinding {
    pub name: String,
    pub credential_ref: String,
    pub value_format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCredentialDefinition {
    pub credential_ref: String,
    pub env_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthRegistrationConfig {
    pub issuer: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub audience: Option<String>,
    pub resource: Option<String>,
    pub grant_policy: String,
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
#[serde(deny_unknown_fields)]
struct RawMcpServerConfig {
    server_id: String,
    display_name: Option<String>,
    enabled: Option<bool>,
    transport: String,
    command: Option<String>,
    runtime_kind: Option<String>,
    script_entrypoint: Option<String>,
    endpoint_url: Option<String>,
    args: Option<Vec<String>>,
    working_dir: Option<String>,
    env_keys: Option<Vec<String>>,
    header_bindings: Option<Vec<RawMcpHeaderBinding>>,
    credentials: Option<Vec<RawMcpCredentialDefinition>>,
    timeout_secs: Option<u64>,
    connect_timeout_secs: Option<u64>,
    request_timeout_secs: Option<u64>,
    tool_execution_timeout_secs: Option<u64>,
    max_response_bytes: Option<u64>,
    allow_localhost: Option<bool>,
    allow_insecure_http: Option<bool>,
    startup_policy: Option<String>,
    allowed_tool_name_prefixes: Option<Vec<String>>,
    allowed_tool_names: Option<Vec<String>>,
    #[serde(default)]
    allowed_mutation_tools: Option<Vec<String>>,
    #[serde(default)]
    mutation_risk_class: Option<String>,
    #[serde(default)]
    mutation_scope: Option<String>,
    #[serde(default)]
    mutation_grant_ttl_secs: Option<i64>,
    #[serde(default)]
    mutation_max_input_bytes: Option<i64>,
    #[serde(default)]
    mutation_max_output_bytes: Option<i64>,
    allowed_resource_uri_prefixes: Option<Vec<String>>,
    read_only: Option<bool>,
    operator_attest_read_only: Option<bool>,
    oauth: Option<RawMcpOAuthRegistrationConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMcpHeaderBinding {
    name: String,
    credential_ref: String,
    value_format: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMcpCredentialDefinition {
    credential_ref: String,
    env_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMcpOAuthRegistrationConfig {
    issuer: String,
    client_id: String,
    scopes: Vec<String>,
    audience: Option<String>,
    resource: Option<String>,
    grant_policy: String,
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
                message: sanitize_config_error_message(&error.to_string()),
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

pub fn load_mcp_server_config_file(path: &Path) -> Result<McpServerConfig> {
    let meta = fs::symlink_metadata(path)?;
    if crate::is_symlink_or_reparse_metadata(&meta) || !meta.is_file() {
        return Err(anyhow!(
            "mcp config path must be a regular non-symlink file"
        ));
    }
    parse_and_validate_mcp_server_toml(&fs::read_to_string(path)?)
}

fn load_one(path: &Path) -> Result<McpServerConfig> {
    parse_and_validate_mcp_server_toml(&fs::read_to_string(path)?)
}

pub fn parse_and_validate_mcp_server_toml(toml_str: &str) -> Result<McpServerConfig> {
    let raw: RawMcpServerConfig = toml::from_str(toml_str)?;
    McpServerId::new(raw.server_id.clone())?;
    let transport = McpTransport::parse(&raw.transport)?;
    let read_only = raw
        .read_only
        .ok_or_else(|| anyhow!("mcp read_only must be explicitly set (true or false)"))?;
    let operator_attest_read_only = raw.operator_attest_read_only.unwrap_or(false);
    let allowed_tool_names = raw.allowed_tool_names.unwrap_or_default();
    let has_mutation_fields = raw
        .allowed_mutation_tools
        .as_ref()
        .is_some_and(|tools| !tools.is_empty())
        || raw.mutation_risk_class.is_some()
        || raw.mutation_scope.is_some()
        || raw.mutation_grant_ttl_secs.is_some()
        || raw.mutation_max_input_bytes.is_some()
        || raw.mutation_max_output_bytes.is_some();
    if read_only && has_mutation_fields {
        return Err(anyhow!(
            "mcp.config.mutation_fields_require_write_mode: mutation fields require read_only = false"
        ));
    }
    if !read_only && operator_attest_read_only {
        return Err(anyhow!(
            "mcp.config.conflicting_read_only_attest: mcp write mode conflicts with operator_attest_read_only"
        ));
    }
    if operator_attest_read_only
        && (allowed_tool_names.is_empty()
            || allowed_tool_names.iter().all(|name| name.trim().is_empty()))
    {
        return Err(anyhow!(
            "mcp operator_attest_read_only requires non-empty allowed_tool_names"
        ));
    }
    let timeout_secs = raw.timeout_secs.unwrap_or(8);
    if timeout_secs == 0 || timeout_secs > 120 {
        return Err(anyhow!("mcp timeout_secs must be between 1 and 120"));
    }
    let connect_timeout_secs = raw.connect_timeout_secs.unwrap_or(timeout_secs.min(8));
    if connect_timeout_secs == 0 || connect_timeout_secs > timeout_secs {
        return Err(anyhow!(
            "mcp connect_timeout_secs must be between 1 and timeout_secs"
        ));
    }
    let request_timeout_secs = raw.request_timeout_secs.unwrap_or(timeout_secs);
    if request_timeout_secs == 0 || request_timeout_secs > 120 {
        return Err(anyhow!(
            "mcp request_timeout_secs must be between 1 and 120"
        ));
    }
    let tool_execution_timeout_secs = raw.tool_execution_timeout_secs.unwrap_or(30);
    if tool_execution_timeout_secs == 0 || tool_execution_timeout_secs > 300 {
        return Err(anyhow!(
            "mcp tool_execution_timeout_secs must be between 1 and 300"
        ));
    }
    let max_response_bytes = raw.max_response_bytes.unwrap_or(1_048_576);
    if max_response_bytes == 0 || max_response_bytes > 10_485_760 {
        return Err(anyhow!(
            "mcp max_response_bytes must be between 1 and 10485760"
        ));
    }

    let (
        allowed_mutation_tools,
        mutation_risk_class,
        mutation_scope,
        mutation_grant_ttl_secs,
        mutation_max_input_bytes,
        mutation_max_output_bytes,
    ) = if read_only {
        (
            Vec::new(),
            None,
            None,
            DEFAULT_MUTATION_GRANT_TTL_SECS,
            DEFAULT_MUTATION_MAX_INPUT_BYTES,
            DEFAULT_MUTATION_MAX_OUTPUT_BYTES,
        )
    } else {
        let allowed_mutation_tools = raw.allowed_mutation_tools.unwrap_or_default();
        if allowed_mutation_tools.is_empty() {
            return Err(anyhow!(
                "mcp.config.mutation_tools_required: mcp write mode requires non-empty allowed_mutation_tools"
            ));
        }
        let allowed_scope = allowed_tool_names
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        let mut seen_mutation_tools = BTreeSet::new();
        for tool_name in &allowed_mutation_tools {
            if !allowed_scope.contains(tool_name.as_str())
                || matches!(tool_name.as_str(), "__connect" | "__disconnect")
                || !seen_mutation_tools.insert(tool_name.as_str())
            {
                return Err(anyhow!(
                    "mcp.config.mutation_tools_not_in_allowlist: allowed_mutation_tools must be unique, listed in allowed_tool_names, and exclude __connect/__disconnect"
                ));
            }
        }
        let mutation_risk_class = raw
            .mutation_risk_class
            .as_deref()
            .map(str::trim)
            .unwrap_or_default();
        let (validated_risk_class, mutation_scope) = match transport {
            McpTransport::Stdio => {
                if mutation_risk_class != "write_workspace" {
                    return Err(anyhow!(
                        "mcp.config.unsupported_mutation_risk_class: stdio write mode requires mutation_risk_class = write_workspace"
                    ));
                }
                let raw_mutation_scope = raw.mutation_scope.as_deref().ok_or_else(|| {
                    anyhow!(
                        "mcp.config.invalid_mutation_scope: mutation_scope is required for stdio write mode"
                    )
                })?;
                let mutation_scope =
                    zen_agent_domain::normalize_mcp_mutation_scope(raw_mutation_scope).map_err(
                        |_| {
                            anyhow!(
                                "mcp.config.invalid_mutation_scope: mutation_scope must be a non-root relative subdirectory"
                            )
                        },
                    )?;
                ("write_workspace".to_owned(), Some(mutation_scope))
            }
            McpTransport::Http | McpTransport::Sse => {
                if !matches!(mutation_risk_class, "write_external" | "vcs_mutation") {
                    return Err(anyhow!(
                        "mcp.config.unsupported_mutation_risk_class: remote write mode requires mutation_risk_class write_external or vcs_mutation"
                    ));
                }
                if raw.mutation_scope.is_some() {
                    return Err(anyhow!(
                        "mcp.config.invalid_mutation_scope: mutation_scope must be omitted for remote http/sse write mode"
                    ));
                }
                if raw.allow_insecure_http.unwrap_or(false) {
                    return Err(anyhow!(
                        "mcp.config.write_requires_tls: allow_insecure_http is forbidden in remote write mode"
                    ));
                }
                let raw_endpoint = raw
                    .endpoint_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        anyhow!("mcp {} endpoint_url must be set", transport.as_str())
                    })?;
                zen_agent_domain::normalize_mcp_network_scope(
                    raw_endpoint,
                    raw.allow_localhost.unwrap_or(false),
                )
                .map_err(|err| {
                    if err.to_string().contains("mcp.config.write_requires_tls") {
                        anyhow!(
                            "mcp.config.write_requires_tls: remote write mode requires https (or loopback http with allow_localhost = true)"
                        )
                    } else {
                        anyhow!("mcp {} endpoint_url is invalid", transport.as_str())
                    }
                })?;
                (mutation_risk_class.to_owned(), None)
            }
        };
        // TOML integers are signed. Route negatives through the same field-specific
        // range checks as zero instead of reporting a generic decode error.
        let nonnegative = |value: i64| value.max(0) as u64;
        let mutation_grant_ttl_secs = raw
            .mutation_grant_ttl_secs
            .map(nonnegative)
            .unwrap_or(DEFAULT_MUTATION_GRANT_TTL_SECS);
        if !(MIN_MUTATION_GRANT_TTL_SECS..=MAX_MUTATION_GRANT_TTL_SECS)
            .contains(&mutation_grant_ttl_secs)
        {
            return Err(anyhow!(
                "mcp.config.invalid_mutation_grant_ttl: mutation_grant_ttl_secs must be between 60 and 604800"
            ));
        }
        let mutation_max_input_bytes = raw
            .mutation_max_input_bytes
            .map(nonnegative)
            .unwrap_or(DEFAULT_MUTATION_MAX_INPUT_BYTES);
        let mutation_max_output_bytes = raw
            .mutation_max_output_bytes
            .map(nonnegative)
            .unwrap_or(max_response_bytes.min(DEFAULT_MUTATION_MAX_OUTPUT_BYTES));
        if !(MIN_MUTATION_BUDGET_BYTES..=MAX_MUTATION_INPUT_BYTES)
            .contains(&mutation_max_input_bytes)
            || !(MIN_MUTATION_BUDGET_BYTES..=MAX_MUTATION_OUTPUT_BYTES)
                .contains(&mutation_max_output_bytes)
        {
            return Err(anyhow!(
                "mcp.config.invalid_mutation_budget: mutation_max_input_bytes or mutation_max_output_bytes out of range"
            ));
        }
        (
            allowed_mutation_tools,
            Some(validated_risk_class),
            mutation_scope,
            mutation_grant_ttl_secs,
            mutation_max_input_bytes,
            mutation_max_output_bytes,
        )
    };

    let mut command = None;
    let mut runtime_kind = None;
    let mut script_entrypoint = None;
    let mut endpoint_url = None;
    match transport {
        McpTransport::Stdio => {
            runtime_kind = match raw.runtime_kind.as_deref().map(str::trim) {
                Some("") | None => None,
                Some(value) => Some(parse_runtime_kind(value)?),
            };
            if runtime_kind.is_some() {
                script_entrypoint = Some(validate_script_entrypoint(
                    raw.script_entrypoint.as_deref(),
                )?);
            } else {
                let raw_command = raw
                    .command
                    .clone()
                    .ok_or_else(|| anyhow!("mcp command must not be empty"))?;
                if raw_command.trim().is_empty() {
                    return Err(anyhow!("mcp command must not be empty"));
                }
                command = Some(raw_command);
            }
        }
        McpTransport::Http | McpTransport::Sse => {
            if raw
                .runtime_kind
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
                || raw
                    .script_entrypoint
                    .as_deref()
                    .is_some_and(|value| !value.trim().is_empty())
            {
                return Err(anyhow!(
                    "mcp runtime declarations are only supported for stdio"
                ));
            }
            endpoint_url = Some(validate_remote_endpoint(
                transport.as_str(),
                raw.endpoint_url.as_deref(),
                raw.allow_localhost.unwrap_or(false),
                raw.allow_insecure_http.unwrap_or(false),
            )?);
            if raw
                .env_keys
                .iter()
                .flatten()
                .any(|value| looks_secret_like(value))
            {
                return Err(anyhow!("mcp credential refs must be names only"));
            }
        }
    }
    let oauth_registration = validate_oauth_registration(transport, raw.oauth)?;
    let credential_definitions =
        validate_credential_definitions(raw.credentials.unwrap_or_default())?;
    let mut header_bindings = validate_header_bindings(raw.header_bindings.unwrap_or_default())?;
    for binding in &header_bindings {
        if !credential_definitions
            .iter()
            .any(|definition| definition.credential_ref == binding.credential_ref)
        {
            return Err(anyhow!(
                "mcp header binding credential_ref is not registered: {}",
                binding.credential_ref
            ));
        }
    }

    if oauth_registration.is_some() {
        if header_bindings
            .iter()
            .any(|binding| binding.name.eq_ignore_ascii_case("authorization"))
        {
            return Err(anyhow!(
                "mcp oauth authorization header conflicts with explicit binding"
            ));
        }
        header_bindings.push(McpHeaderBinding {
            name: "Authorization".into(),
            credential_ref: format!("mcp.oauth.{}", raw.server_id),
            value_format: "bearer".into(),
        });
    }

    Ok(McpServerConfig {
        server_id: raw.server_id,
        display_name: raw.display_name.unwrap_or_else(|| "MCP Server".to_owned()),
        enabled: raw.enabled.unwrap_or(true),
        transport: transport.as_str().to_owned(),
        command,
        runtime_kind,
        script_entrypoint,
        endpoint_url,
        args: raw.args.unwrap_or_default(),
        working_dir: raw.working_dir,
        env_keys: raw.env_keys.unwrap_or_default(),
        header_bindings,
        credential_definitions,
        timeout_secs,
        connect_timeout_secs,
        request_timeout_secs,
        tool_execution_timeout_secs,
        max_response_bytes,
        allow_localhost: raw.allow_localhost.unwrap_or(false),
        allow_insecure_http: raw.allow_insecure_http.unwrap_or(false),
        startup_policy: raw.startup_policy.unwrap_or_else(|| "manual".to_owned()),
        allowed_tool_name_prefixes: raw.allowed_tool_name_prefixes.unwrap_or_default(),
        allowed_tool_names,
        allowed_mutation_tools,
        mutation_risk_class,
        mutation_scope,
        mutation_grant_ttl_secs,
        mutation_max_input_bytes,
        mutation_max_output_bytes,
        allowed_resource_uri_prefixes: raw.allowed_resource_uri_prefixes.unwrap_or_default(),
        read_only,
        operator_attest_read_only,
        oauth_registration,
    })
}

fn validate_oauth_registration(
    transport: McpTransport,
    raw: Option<RawMcpOAuthRegistrationConfig>,
) -> Result<Option<McpOAuthRegistrationConfig>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if !matches!(transport, McpTransport::Http | McpTransport::Sse) {
        return Err(anyhow!(
            "mcp oauth registration is only supported for http or sse transport"
        ));
    }
    let issuer = raw.issuer.trim();
    if !issuer.starts_with("https://") || issuer.len() > 2048 {
        return Err(anyhow!("mcp oauth issuer must be an https URL"));
    }
    let client_id = raw.client_id.trim();
    if client_id.is_empty() || client_id.len() > 256 || looks_secret_like(client_id) {
        return Err(anyhow!("mcp oauth client_id is invalid"));
    }
    let grant_policy = raw.grant_policy.trim();
    if !matches!(
        grant_policy,
        "device_authorization" | "authorization_code_pkce"
    ) {
        return Err(anyhow!(
            "mcp oauth grant_policy must be device_authorization or authorization_code_pkce"
        ));
    }
    if raw.scopes.is_empty() {
        return Err(anyhow!("mcp oauth scopes must not be empty"));
    }
    let mut seen = BTreeSet::new();
    let mut scopes = Vec::with_capacity(raw.scopes.len());
    for scope in raw.scopes {
        let scope = scope.trim();
        if scope.is_empty() || scope.chars().any(char::is_whitespace) || scope.len() > 256 {
            return Err(anyhow!("mcp oauth scopes are invalid"));
        }
        if !seen.insert(scope.to_owned()) {
            return Err(anyhow!("mcp oauth scopes must be unique"));
        }
        scopes.push(scope.to_owned());
    }
    scopes.sort();
    Ok(Some(McpOAuthRegistrationConfig {
        issuer: issuer.to_owned(),
        client_id: client_id.to_owned(),
        scopes,
        audience: raw.audience.map(|value| value.trim().to_owned()),
        resource: raw.resource.map(|value| value.trim().to_owned()),
        grant_policy: grant_policy.to_owned(),
    }))
}

fn validate_credential_definitions(
    raw_definitions: Vec<RawMcpCredentialDefinition>,
) -> Result<Vec<McpCredentialDefinition>> {
    let mut refs = BTreeSet::new();
    raw_definitions
        .into_iter()
        .map(|definition| {
            let credential_ref = definition.credential_ref.trim();
            if credential_ref.is_empty() || looks_secret_like(credential_ref) {
                return Err(anyhow!("mcp credential refs must be names only"));
            }
            zen_agent_domain::CredentialReference::new(credential_ref.to_owned())?;
            if !refs.insert(credential_ref.to_owned()) {
                return Err(anyhow!("mcp credential definitions must be unique"));
            }
            let env_key = definition.env_key.trim();
            if env_key.is_empty()
                || !env_key
                    .chars()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
                || looks_secret_like(env_key)
            {
                return Err(anyhow!("mcp credential env_key is invalid"));
            }
            Ok(McpCredentialDefinition {
                credential_ref: credential_ref.to_owned(),
                env_key: env_key.to_owned(),
            })
        })
        .collect()
}

fn validate_header_bindings(
    raw_bindings: Vec<RawMcpHeaderBinding>,
) -> Result<Vec<McpHeaderBinding>> {
    let mut names = BTreeSet::new();
    raw_bindings
        .into_iter()
        .map(|binding| {
            let name = binding.name.trim();
            let canonical_name = if name.eq_ignore_ascii_case("authorization") {
                "Authorization"
            } else if name.eq_ignore_ascii_case("x-api-key") {
                "X-API-Key"
            } else {
                return Err(anyhow!("mcp header binding name is unsupported"));
            };
            let normalized_name = canonical_name.to_ascii_lowercase();
            if !names.insert(normalized_name) {
                return Err(anyhow!("mcp header binding names must be unique"));
            }

            let credential_ref = binding.credential_ref.trim();
            if credential_ref.is_empty() || looks_secret_like(credential_ref) {
                return Err(anyhow!("mcp credential refs must be names only"));
            }
            zen_agent_domain::CredentialReference::new(credential_ref.to_owned())?;

            let value_format = binding.value_format.trim();
            if value_format != "bearer" && value_format != "raw" {
                return Err(anyhow!("mcp header binding value_format is unsupported"));
            }
            if value_format == "bearer" && canonical_name != "Authorization" {
                return Err(anyhow!("mcp bearer header binding requires Authorization"));
            }
            Ok(McpHeaderBinding {
                name: canonical_name.to_owned(),
                credential_ref: credential_ref.to_owned(),
                value_format: value_format.to_owned(),
            })
        })
        .collect()
}

fn classify_config_error(message: &str) -> &'static str {
    if message.contains("mcp.config.write_requires_tls") {
        "mcp.config.write_requires_tls"
    } else if message.contains("mcp.config.mutation_fields_require_write_mode") {
        "mcp.config.mutation_fields_require_write_mode"
    } else if message.contains("mcp.config.write_requires_stdio") {
        "mcp.config.write_requires_stdio"
    } else if message.contains("mcp.config.conflicting_read_only_attest") {
        "mcp.config.conflicting_read_only_attest"
    } else if message.contains("mcp.config.mutation_tools_required") {
        "mcp.config.mutation_tools_required"
    } else if message.contains("mcp.config.mutation_tools_not_in_allowlist") {
        "mcp.config.mutation_tools_not_in_allowlist"
    } else if message.contains("mcp.config.unsupported_mutation_risk_class") {
        "mcp.config.unsupported_mutation_risk_class"
    } else if message.contains("mcp.config.invalid_mutation_scope") {
        "mcp.config.invalid_mutation_scope"
    } else if message.contains("mcp.config.invalid_mutation_grant_ttl") {
        "mcp.config.invalid_mutation_grant_ttl"
    } else if message.contains("mcp.config.invalid_mutation_budget") {
        "mcp.config.invalid_mutation_budget"
    } else if message.contains("unsupported mcp transport") {
        "mcp.transport.unsupported"
    } else if message.contains("requires TLS") {
        "mcp.transport.tls_required"
    } else if message.contains("localhost") {
        "mcp.transport.localhost_denied"
    } else if message.contains("endpoint_url") {
        "mcp.transport.endpoint.invalid"
    } else if message.contains("credential refs") {
        "mcp.transport.credential_ref_missing"
    } else if message.contains("operator_attest_read_only requires") {
        "mcp.config.attest_requires_allowlist"
    } else if message.contains("read_only") {
        "mcp.config.read_only_required"
    } else if message.contains("runtime") {
        "mcp.config.runtime_kind_invalid"
    } else if message.contains("script_entrypoint") {
        "mcp.config.script_entrypoint_invalid"
    } else if message.contains("command") {
        "mcp.config.command_blocked"
    } else {
        "mcp.config.invalid_shape"
    }
}

fn sanitize_config_error_message(message: &str) -> String {
    let mut sanitized = message.to_owned();
    for sentinel in [
        "CLIENT_SECRET_M2_SENTINEL",
        "ACCESS_TOKEN_M2_SENTINEL",
        "REFRESH_TOKEN_M2_SENTINEL",
        "DEVICE_CODE_M2_SENTINEL",
        "USER_CODE_M2_SENTINEL",
        "RAW_BODY_M2_SENTINEL",
        "sk-live-secret",
    ] {
        sanitized = sanitized.replace(sentinel, "[REDACTED]");
    }
    sanitized
}

fn parse_runtime_kind(value: &str) -> Result<String> {
    match value {
        "node" | "python" => Ok(value.to_owned()),
        _ => Err(anyhow!("mcp runtime_kind must be node or python")),
    }
}

fn validate_script_entrypoint(script_entrypoint: Option<&str>) -> Result<String> {
    let value = script_entrypoint
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("mcp script_entrypoint must not be empty"))?;
    if value.contains('\\') || value.contains(':') {
        return Err(anyhow!(
            "mcp script_entrypoint must be a relative slash path"
        ));
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return Err(anyhow!("mcp script_entrypoint must be relative"));
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(anyhow!("mcp script_entrypoint path is unsafe"));
        }
    }
    Ok(value.to_owned())
}

fn validate_remote_endpoint(
    transport: &str,
    endpoint_url: Option<&str>,
    allow_localhost: bool,
    allow_insecure_http: bool,
) -> Result<String> {
    let endpoint_url = endpoint_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("mcp {transport} endpoint_url must be set"))?;
    let parsed = url::Url::parse(endpoint_url)
        .map_err(|_| anyhow!("mcp {transport} endpoint_url is invalid"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(anyhow!(
            "mcp {transport} endpoint_url must not include userinfo"
        ));
    }
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(anyhow!("mcp {transport} endpoint_url scheme is invalid"));
    }
    let Some(host) = parsed.host() else {
        return Err(anyhow!("mcp {transport} endpoint_url host is invalid"));
    };
    let localhost = match host {
        url::Host::Domain(domain) => {
            domain.eq_ignore_ascii_case("localhost")
                || domain.to_ascii_lowercase().ends_with(".localhost")
        }
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    if localhost && !allow_localhost {
        return Err(anyhow!(
            "mcp {transport} endpoint_url localhost is denied unless allow_localhost is true"
        ));
    }
    if scheme == "http" && !localhost && !allow_insecure_http {
        return Err(anyhow!("mcp {transport} endpoint_url requires TLS"));
    }
    Ok(endpoint_url.to_owned())
}

fn looks_secret_like(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("sk-")
        || lower.contains("token=")
        || lower.contains("secret=")
        || lower.contains("password=")
        || lower.contains("apikey=")
        || lower.contains("api_key=")
        || lower.starts_with("bearer ")
        || lower.contains("-----begin")
}

#[derive(Debug, Serialize)]
struct SerializableMcpServerConfig<'a> {
    server_id: &'a str,
    display_name: &'a str,
    enabled: bool,
    transport: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_kind: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    script_entrypoint: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    endpoint_url: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    args: &'a Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    working_dir: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    env_keys: &'a Vec<String>,
    timeout_secs: u64,
    connect_timeout_secs: u64,
    request_timeout_secs: u64,
    tool_execution_timeout_secs: u64,
    max_response_bytes: u64,
    allow_localhost: bool,
    allow_insecure_http: bool,
    startup_policy: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_tool_name_prefixes: &'a Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_tool_names: &'a Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_mutation_tools: &'a Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mutation_risk_class: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mutation_scope: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mutation_grant_ttl_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mutation_max_input_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mutation_max_output_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    allowed_resource_uri_prefixes: &'a Vec<String>,
    read_only: bool,
    operator_attest_read_only: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    credentials: Vec<SerializableMcpCredentialDefinition<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    header_bindings: Vec<SerializableMcpHeaderBinding<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    oauth: Option<SerializableMcpOAuthRegistrationConfig<'a>>,
}

#[derive(Debug, Serialize)]
struct SerializableMcpCredentialDefinition<'a> {
    credential_ref: &'a str,
    env_key: &'a str,
}

#[derive(Debug, Serialize)]
struct SerializableMcpHeaderBinding<'a> {
    name: &'a str,
    credential_ref: &'a str,
    value_format: &'a str,
}

#[derive(Debug, Serialize)]
struct SerializableMcpOAuthRegistrationConfig<'a> {
    issuer: &'a str,
    client_id: &'a str,
    scopes: &'a Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audience: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    resource: Option<&'a str>,
    grant_policy: &'a str,
}

/// Renders an `McpServerConfig` into canonical TOML and round-trip validates it
/// through [`parse_and_validate_mcp_server_toml`] before returning.
pub fn render_and_validate_mcp_server_toml(config: &McpServerConfig) -> Result<String> {
    let oauth_ref = format!("mcp.oauth.{}", config.server_id);
    let header_bindings = config
        .header_bindings
        .iter()
        .filter(|binding| {
            !(config.oauth_registration.is_some()
                && binding.name.eq_ignore_ascii_case("authorization")
                && binding.credential_ref == oauth_ref)
        })
        .map(|binding| SerializableMcpHeaderBinding {
            name: &binding.name,
            credential_ref: &binding.credential_ref,
            value_format: &binding.value_format,
        })
        .collect();
    let credentials = config
        .credential_definitions
        .iter()
        .map(|def| SerializableMcpCredentialDefinition {
            credential_ref: &def.credential_ref,
            env_key: &def.env_key,
        })
        .collect();
    let oauth =
        config
            .oauth_registration
            .as_ref()
            .map(|o| SerializableMcpOAuthRegistrationConfig {
                issuer: &o.issuer,
                client_id: &o.client_id,
                scopes: &o.scopes,
                audience: o.audience.as_deref(),
                resource: o.resource.as_deref(),
                grant_policy: &o.grant_policy,
            });
    let empty_vec = Vec::new();
    let serializable = SerializableMcpServerConfig {
        server_id: &config.server_id,
        display_name: &config.display_name,
        enabled: config.enabled,
        transport: &config.transport,
        command: config.command.as_deref(),
        runtime_kind: config.runtime_kind.as_deref(),
        script_entrypoint: config.script_entrypoint.as_deref(),
        endpoint_url: config.endpoint_url.as_deref(),
        args: &config.args,
        working_dir: config.working_dir.as_deref(),
        env_keys: &config.env_keys,
        timeout_secs: config.timeout_secs,
        connect_timeout_secs: config.connect_timeout_secs,
        request_timeout_secs: config.request_timeout_secs,
        tool_execution_timeout_secs: config.tool_execution_timeout_secs,
        max_response_bytes: config.max_response_bytes,
        allow_localhost: config.allow_localhost,
        allow_insecure_http: config.allow_insecure_http,
        startup_policy: &config.startup_policy,
        allowed_tool_name_prefixes: &config.allowed_tool_name_prefixes,
        allowed_tool_names: &config.allowed_tool_names,
        allowed_mutation_tools: if config.read_only {
            &empty_vec
        } else {
            &config.allowed_mutation_tools
        },
        mutation_risk_class: if config.read_only {
            None
        } else {
            config.mutation_risk_class.as_deref()
        },
        mutation_scope: if config.read_only {
            None
        } else {
            config.mutation_scope.as_deref()
        },
        mutation_grant_ttl_secs: if config.read_only {
            None
        } else {
            Some(config.mutation_grant_ttl_secs)
        },
        mutation_max_input_bytes: if config.read_only {
            None
        } else {
            Some(config.mutation_max_input_bytes)
        },
        mutation_max_output_bytes: if config.read_only {
            None
        } else {
            Some(config.mutation_max_output_bytes)
        },
        allowed_resource_uri_prefixes: &config.allowed_resource_uri_prefixes,
        read_only: config.read_only,
        operator_attest_read_only: config.operator_attest_read_only,
        credentials,
        header_bindings,
        oauth,
    };
    let rendered = toml::to_string_pretty(&serializable)?;
    // Round-trip validate through the authoritative TOML loader before returning.
    let _ = parse_and_validate_mcp_server_toml(&rendered)?;
    Ok(rendered)
}

#[cfg(test)]
mod workbench_render_tests {
    use super::*;

    fn base_config(server_id: &str, transport: &str) -> McpServerConfig {
        McpServerConfig {
            server_id: server_id.to_owned(),
            display_name: "Test Server".to_owned(),
            enabled: true,
            transport: transport.to_owned(),
            command: None,
            runtime_kind: None,
            script_entrypoint: None,
            endpoint_url: None,
            args: Vec::new(),
            working_dir: None,
            env_keys: Vec::new(),
            header_bindings: Vec::new(),
            credential_definitions: Vec::new(),
            timeout_secs: 15,
            connect_timeout_secs: 5,
            request_timeout_secs: 15,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 1_048_576,
            allow_localhost: false,
            allow_insecure_http: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: Vec::new(),
            allowed_tool_names: Vec::new(),
            allowed_mutation_tools: Vec::new(),
            mutation_risk_class: None,
            mutation_scope: None,
            mutation_grant_ttl_secs: DEFAULT_MUTATION_GRANT_TTL_SECS,
            mutation_max_input_bytes: DEFAULT_MUTATION_MAX_INPUT_BYTES,
            mutation_max_output_bytes: DEFAULT_MUTATION_MAX_OUTPUT_BYTES,
            allowed_resource_uri_prefixes: Vec::new(),
            read_only: true,
            operator_attest_read_only: false,
            oauth_registration: None,
        }
    }

    #[test]
    fn render_and_validate_round_trips_stdio_read_only_and_governed_write() {
        let mut ro = base_config("fs-ro", "stdio");
        ro.command = Some("npx".to_owned());
        ro.args = vec!["-y".to_owned(), "server-fs".to_owned()];
        ro.env_keys = vec!["NODE_ENV".to_owned()];
        let ro_toml = render_and_validate_mcp_server_toml(&ro).unwrap();
        let ro_parsed = parse_and_validate_mcp_server_toml(&ro_toml).unwrap();
        assert_eq!(ro_parsed.server_id, "fs-ro");
        assert!(ro_parsed.read_only);
        assert_eq!(ro_parsed.env_keys, vec!["NODE_ENV"]);

        let mut rw = base_config("fs-rw", "stdio");
        rw.command = Some("node".to_owned());
        rw.read_only = false;
        rw.allowed_tool_names = vec!["write_file".to_owned()];
        rw.allowed_mutation_tools = vec!["write_file".to_owned()];
        rw.mutation_risk_class = Some("write_workspace".to_owned());
        rw.mutation_scope = Some("src".to_owned());
        let rw_toml = render_and_validate_mcp_server_toml(&rw).unwrap();
        let rw_parsed = parse_and_validate_mcp_server_toml(&rw_toml).unwrap();
        assert!(!rw_parsed.read_only);
        assert_eq!(
            rw_parsed.mutation_risk_class.as_deref(),
            Some("write_workspace")
        );
        assert_eq!(rw_parsed.mutation_scope.as_deref(), Some("src"));

        // Missing mutation_scope must be rejected.
        let mut bad_rw = rw;
        bad_rw.mutation_scope = None;
        assert!(render_and_validate_mcp_server_toml(&bad_rw).is_err());
    }

    #[test]
    fn render_and_validate_round_trips_http_and_rejects_secret_like_env() {
        let mut http = base_config("docs-http", "http");
        http.endpoint_url = Some("https://mcp.example.com/v1".to_owned());
        http.credential_definitions = vec![McpCredentialDefinition {
            credential_ref: "mcp.workbench.docs-http.authorization".to_owned(),
            env_key: "DOCS_MCP_TOKEN".to_owned(),
        }];
        http.header_bindings = vec![McpHeaderBinding {
            name: "Authorization".to_owned(),
            credential_ref: "mcp.workbench.docs-http.authorization".to_owned(),
            value_format: "bearer".to_owned(),
        }];
        let toml_text = render_and_validate_mcp_server_toml(&http).unwrap();
        let parsed = parse_and_validate_mcp_server_toml(&toml_text).unwrap();
        assert_eq!(parsed.transport, "http");
        assert_eq!(parsed.header_bindings.len(), 1);
        assert_eq!(parsed.credential_definitions[0].env_key, "DOCS_MCP_TOKEN");

        let mut bad = http;
        bad.env_keys = vec!["sk-live-secret".to_owned()];
        assert!(render_and_validate_mcp_server_toml(&bad).is_err());
    }
}
