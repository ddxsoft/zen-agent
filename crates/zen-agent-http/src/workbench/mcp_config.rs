use std::collections::{HashMap, HashSet};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    error::{WorkbenchApiError, WorkbenchJson},
    mcp::InFlightMcpServerOpGuard,
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";
const MAX_DISPLAY_NAME_BYTES: usize = 200;
const MAX_URL_BYTES: usize = 2048;
const MAX_COMMAND_BYTES: usize = 512;
const MAX_ARGS: usize = 64;
const MAX_ENV_VARS: usize = 32;
const MAX_HEADERS: usize = 8;
const MAX_LIST_ITEMS: usize = 128;
const DEFAULT_TIMEOUT_SECS: u64 = 15;
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 5;
const DEFAULT_TOOL_TIMEOUT_SECS: u64 = 30;
const DEFAULT_MAX_RESPONSE_BYTES: u64 = 1_048_576;
const DEFAULT_MUTATION_GRANT_TTL_SECS: u64 = 86_400;
const DEFAULT_MUTATION_MAX_INPUT_BYTES: u64 = 65_536;
const DEFAULT_MUTATION_MAX_OUTPUT_BYTES: u64 = 131_072;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkbenchMcpHeaderEnvBinding {
    pub name: String,
    pub env_var: String,
    pub value_format: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchMcpServerConfigView {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default)]
    pub env_vars: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub header_envs: Vec<WorkbenchMcpHeaderEnvBinding>,
    pub allow_localhost: bool,
    pub allow_insecure_http: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network_scope: Option<String>,
    pub startup_policy: String,
    pub timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub tool_execution_timeout_secs: u64,
    pub max_response_bytes: u64,
    pub read_only: bool,
    pub operator_attest_read_only: bool,
    #[serde(default)]
    pub allowed_tool_names: Vec<String>,
    #[serde(default)]
    pub allowed_tool_name_prefixes: Vec<String>,
    #[serde(default)]
    pub allowed_resource_uri_prefixes: Vec<String>,
    #[serde(default)]
    pub allowed_mutation_tools: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mutation_risk_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mutation_scope: Option<String>,
    pub mutation_grant_ttl_secs: u64,
    pub mutation_max_input_bytes: u64,
    pub mutation_max_output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchMcpServerConfigSnapshot {
    pub server_id: String,
    pub revision: u64,
    pub config: WorkbenchMcpServerConfigView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hot_reloaded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchMcpServerConfigUpsertRequest {
    pub expected_revision: u64,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub env_vars: Vec<String>,
    pub url: Option<String>,
    pub header_envs: Vec<WorkbenchMcpHeaderEnvBinding>,
    pub allow_localhost: bool,
    pub allow_insecure_http: bool,
    pub startup_policy: String,
    pub timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub tool_execution_timeout_secs: u64,
    pub max_response_bytes: u64,
    pub read_only: bool,
    pub operator_attest_read_only: bool,
    pub allowed_tool_names: Vec<String>,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub allowed_mutation_tools: Vec<String>,
    pub mutation_risk_class: Option<String>,
    pub mutation_scope: Option<String>,
    pub mutation_grant_ttl_secs: u64,
    pub mutation_max_input_bytes: u64,
    pub mutation_max_output_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchMcpServerConfigDeleteOutcome {
    pub server_id: String,
    pub deleted: bool,
    pub revoked_grant_count: usize,
    pub hot_reloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchMcpConfigControlError {
    InvalidInput(String),
    NotFound,
    Conflict(String),
    Forbidden,
    Unavailable(String),
}

impl WorkbenchMcpConfigControlError {
    pub fn into_api_error(self) -> WorkbenchApiError {
        match self {
            Self::InvalidInput(_) => WorkbenchApiError::invalid_input(),
            Self::NotFound => WorkbenchApiError::not_found(),
            Self::Conflict(message) => WorkbenchApiError::conflict(message),
            Self::Forbidden => {
                WorkbenchApiError::forbidden("MCP configuration write requires personal edition")
            }
            Self::Unavailable(_) => WorkbenchApiError::unavailable(),
        }
    }
}

#[axum::async_trait]
pub trait WorkbenchMcpConfigControlPort: Send + Sync {
    async fn get_config(
        &self,
        server_id: &str,
    ) -> Result<WorkbenchMcpServerConfigSnapshot, WorkbenchMcpConfigControlError>;

    async fn upsert_config(
        &self,
        server_id: &str,
        request: WorkbenchMcpServerConfigUpsertRequest,
    ) -> Result<WorkbenchMcpServerConfigSnapshot, WorkbenchMcpConfigControlError>;

    async fn delete_config(
        &self,
        server_id: &str,
        expected_revision: u64,
    ) -> Result<WorkbenchMcpServerConfigDeleteOutcome, WorkbenchMcpConfigControlError>;
}

fn require_port(
    state: &WorkbenchState,
) -> Result<std::sync::Arc<dyn WorkbenchMcpConfigControlPort>, WorkbenchApiError> {
    state
        .mcp_config_control
        .clone()
        .ok_or_else(WorkbenchApiError::unavailable)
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

fn validate_env_name(raw: &str) -> Result<String, WorkbenchApiError> {
    let trimmed = raw.trim();
    if trimmed != raw
        || trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.contains('=')
        || looks_secret_like(trimmed)
        || !trimmed
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    Ok(trimmed.to_owned())
}

fn validate_string_list(
    values: Vec<String>,
    max_items: usize,
    max_len: usize,
) -> Result<Vec<String>, WorkbenchApiError> {
    if values.len() > max_items {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        if value.trim().is_empty() || value.len() > max_len || value.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
        if !out.contains(&value) {
            out.push(value);
        }
    }
    Ok(out)
}

fn validate_header_envs(
    headers: Vec<WorkbenchMcpHeaderEnvBinding>,
) -> Result<Vec<WorkbenchMcpHeaderEnvBinding>, WorkbenchApiError> {
    if headers.len() > MAX_HEADERS {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut seen_names = HashSet::new();
    let mut out = Vec::with_capacity(headers.len());
    for binding in headers {
        let name = binding.name.trim();
        let canonical = if name.eq_ignore_ascii_case("authorization") {
            "Authorization"
        } else if name.eq_ignore_ascii_case("x-api-key") {
            "X-API-Key"
        } else {
            return Err(WorkbenchApiError::invalid_input());
        };
        if !seen_names.insert(canonical.to_ascii_lowercase()) {
            return Err(WorkbenchApiError::invalid_input());
        }
        let env_var = validate_env_name(&binding.env_var)?;
        let value_format = binding.value_format.trim();
        if value_format != "bearer" && value_format != "raw" {
            return Err(WorkbenchApiError::invalid_input());
        }
        if value_format == "bearer" && canonical != "Authorization" {
            return Err(WorkbenchApiError::invalid_input());
        }
        out.push(WorkbenchMcpHeaderEnvBinding {
            name: canonical.to_owned(),
            env_var,
            value_format: value_format.to_owned(),
        });
    }
    Ok(out)
}

fn parse_expected_revision_query(params: Vec<(String, String)>) -> Result<u64, WorkbenchApiError> {
    let mut seen = HashSet::new();
    let mut map = HashMap::new();
    for (k, v) in params {
        if k != "expected_revision" || !seen.insert(k.clone()) || v.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
        map.insert(k, v);
    }
    map.get("expected_revision")
        .ok_or_else(WorkbenchApiError::invalid_input)?
        .parse::<u64>()
        .map_err(|_| WorkbenchApiError::invalid_input())
}

fn default_true() -> bool {
    true
}

fn default_startup_policy() -> String {
    "manual".to_owned()
}

fn default_timeout_secs() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

fn default_connect_timeout_secs() -> u64 {
    DEFAULT_CONNECT_TIMEOUT_SECS
}

fn default_tool_timeout_secs() -> u64 {
    DEFAULT_TOOL_TIMEOUT_SECS
}

fn default_max_response_bytes() -> u64 {
    DEFAULT_MAX_RESPONSE_BYTES
}

fn default_mutation_grant_ttl_secs() -> u64 {
    DEFAULT_MUTATION_GRANT_TTL_SECS
}

fn default_mutation_max_input_bytes() -> u64 {
    DEFAULT_MUTATION_MAX_INPUT_BYTES
}

fn default_mutation_max_output_bytes() -> u64 {
    DEFAULT_MUTATION_MAX_OUTPUT_BYTES
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpsertMcpConfigBody {
    expected_revision: u64,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
    transport: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    working_dir: Option<String>,
    #[serde(default)]
    env_vars: Vec<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    header_envs: Vec<WorkbenchMcpHeaderEnvBinding>,
    #[serde(default)]
    allow_localhost: bool,
    #[serde(default)]
    allow_insecure_http: bool,
    #[serde(default = "default_startup_policy")]
    startup_policy: String,
    #[serde(default = "default_timeout_secs")]
    timeout_secs: u64,
    #[serde(default = "default_connect_timeout_secs")]
    connect_timeout_secs: u64,
    #[serde(default = "default_timeout_secs")]
    request_timeout_secs: u64,
    #[serde(default = "default_tool_timeout_secs")]
    tool_execution_timeout_secs: u64,
    #[serde(default = "default_max_response_bytes")]
    max_response_bytes: u64,
    #[serde(default = "default_true")]
    read_only: bool,
    #[serde(default)]
    operator_attest_read_only: bool,
    #[serde(default)]
    allowed_tool_names: Vec<String>,
    #[serde(default)]
    allowed_tool_name_prefixes: Vec<String>,
    #[serde(default)]
    allowed_resource_uri_prefixes: Vec<String>,
    #[serde(default)]
    allowed_mutation_tools: Vec<String>,
    #[serde(default)]
    mutation_risk_class: Option<String>,
    #[serde(default)]
    mutation_scope: Option<String>,
    #[serde(default = "default_mutation_grant_ttl_secs")]
    mutation_grant_ttl_secs: u64,
    #[serde(default = "default_mutation_max_input_bytes")]
    mutation_max_input_bytes: u64,
    #[serde(default = "default_mutation_max_output_bytes")]
    mutation_max_output_bytes: u64,
}

pub(crate) async fn get_config(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let Path(raw_server_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let server_id = zen_agent_domain::McpServerId::new(raw_server_id)
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    let snapshot = port
        .get_config(server_id.as_str())
        .await
        .map_err(WorkbenchMcpConfigControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "server_id": snapshot.server_id,
        "revision": snapshot.revision,
        "config": snapshot.config,
    })))
}

pub(crate) async fn upsert_config(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    WorkbenchJson(body): WorkbenchJson<UpsertMcpConfigBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let Path(raw_server_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let server_id = zen_agent_domain::McpServerId::new(raw_server_id)
        .map_err(|_| WorkbenchApiError::invalid_input())?;

    if !matches!(body.transport.as_str(), "stdio" | "http" | "sse") {
        return Err(WorkbenchApiError::invalid_input());
    }
    let display_name = match body.display_name {
        Some(name) => {
            let trimmed = name.trim();
            if trimmed.is_empty()
                || trimmed.len() > MAX_DISPLAY_NAME_BYTES
                || trimmed.chars().any(char::is_control)
            {
                return Err(WorkbenchApiError::invalid_input());
            }
            trimmed.to_owned()
        }
        None => server_id.as_str().to_owned(),
    };
    let mut env_vars = Vec::with_capacity(body.env_vars.len());
    if body.env_vars.len() > MAX_ENV_VARS {
        return Err(WorkbenchApiError::invalid_input());
    }
    for env in body.env_vars {
        let name = validate_env_name(&env)?;
        if !env_vars.contains(&name) {
            env_vars.push(name);
        }
    }
    let header_envs = validate_header_envs(body.header_envs)?;
    if let Some(ref cmd) = body.command {
        if cmd.trim().is_empty()
            || cmd.len() > MAX_COMMAND_BYTES
            || cmd.chars().any(char::is_control)
        {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    if let Some(ref url) = body.url {
        if url.trim().is_empty() || url.len() > MAX_URL_BYTES || url.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    if let Some(ref wd) = body.working_dir {
        if wd.trim().is_empty() || wd.len() > MAX_URL_BYTES || wd.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    if body.args.len() > MAX_ARGS || body.args.iter().any(|a| a.chars().any(char::is_control)) {
        return Err(WorkbenchApiError::invalid_input());
    }
    if body.read_only
        && (!body.allowed_mutation_tools.is_empty()
            || body.mutation_risk_class.is_some()
            || body.mutation_scope.is_some())
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    if !body.read_only && body.allow_insecure_http && body.transport != "stdio" {
        return Err(WorkbenchApiError::invalid_input());
    }

    let allowed_tool_names = validate_string_list(body.allowed_tool_names, MAX_LIST_ITEMS, 256)?;
    let allowed_tool_name_prefixes =
        validate_string_list(body.allowed_tool_name_prefixes, MAX_LIST_ITEMS, 256)?;
    let allowed_resource_uri_prefixes =
        validate_string_list(body.allowed_resource_uri_prefixes, MAX_LIST_ITEMS, 512)?;
    let allowed_mutation_tools =
        validate_string_list(body.allowed_mutation_tools, MAX_LIST_ITEMS, 256)?;

    if !matches!(body.startup_policy.as_str(), "manual" | "auto" | "lazy") {
        return Err(WorkbenchApiError::invalid_input());
    }

    let _guard = InFlightMcpServerOpGuard::acquire(
        &state,
        server_id.as_str(),
        "an MCP operation is already in flight for this server",
    )?;

    let snapshot = port
        .upsert_config(
            server_id.as_str(),
            WorkbenchMcpServerConfigUpsertRequest {
                expected_revision: body.expected_revision,
                display_name,
                enabled: body.enabled,
                transport: body.transport,
                command: body.command,
                args: body.args,
                working_dir: body.working_dir,
                env_vars,
                url: body.url,
                header_envs,
                allow_localhost: body.allow_localhost,
                allow_insecure_http: body.allow_insecure_http,
                startup_policy: body.startup_policy,
                timeout_secs: body.timeout_secs,
                connect_timeout_secs: body.connect_timeout_secs,
                request_timeout_secs: body.request_timeout_secs,
                tool_execution_timeout_secs: body.tool_execution_timeout_secs,
                max_response_bytes: body.max_response_bytes,
                read_only: body.read_only,
                operator_attest_read_only: body.operator_attest_read_only,
                allowed_tool_names,
                allowed_tool_name_prefixes,
                allowed_resource_uri_prefixes,
                allowed_mutation_tools,
                mutation_risk_class: body.mutation_risk_class,
                mutation_scope: body.mutation_scope,
                mutation_grant_ttl_secs: body.mutation_grant_ttl_secs,
                mutation_max_input_bytes: body.mutation_max_input_bytes,
                mutation_max_output_bytes: body.mutation_max_output_bytes,
            },
        )
        .await
        .map_err(WorkbenchMcpConfigControlError::into_api_error)?;

    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "server_id": snapshot.server_id,
        "revision": snapshot.revision,
        "config": snapshot.config,
        "hot_reloaded": snapshot.hot_reloaded.unwrap_or(false),
    })))
}

pub(crate) async fn delete_config(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let Path(raw_server_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let server_id = zen_agent_domain::McpServerId::new(raw_server_id)
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let expected_revision = parse_expected_revision_query(params)?;

    let _guard = InFlightMcpServerOpGuard::acquire(
        &state,
        server_id.as_str(),
        "an MCP operation is already in flight for this server",
    )?;

    let outcome = port
        .delete_config(server_id.as_str(), expected_revision)
        .await
        .map_err(WorkbenchMcpConfigControlError::into_api_error)?;

    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "server_id": outcome.server_id,
        "deleted": outcome.deleted,
        "revoked_grant_count": outcome.revoked_grant_count,
        "hot_reloaded": outcome.hot_reloaded,
    })))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::http::{Method, StatusCode};
    use serde_json::json;

    use super::super::test_support::{call, fixture};
    use super::*;
    use crate::workbench::router;

    struct MockMcpConfigControl {
        items: Mutex<HashMap<String, (u64, WorkbenchMcpServerConfigView)>>,
    }

    impl MockMcpConfigControl {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                items: Mutex::new(HashMap::new()),
            })
        }
    }

    #[axum::async_trait]
    impl WorkbenchMcpConfigControlPort for MockMcpConfigControl {
        async fn get_config(
            &self,
            server_id: &str,
        ) -> Result<WorkbenchMcpServerConfigSnapshot, WorkbenchMcpConfigControlError> {
            let guard = self.items.lock().unwrap();
            let (revision, config) = guard
                .get(server_id)
                .cloned()
                .ok_or(WorkbenchMcpConfigControlError::NotFound)?;
            Ok(WorkbenchMcpServerConfigSnapshot {
                server_id: server_id.to_owned(),
                revision,
                config,
                hot_reloaded: None,
            })
        }

        async fn upsert_config(
            &self,
            server_id: &str,
            request: WorkbenchMcpServerConfigUpsertRequest,
        ) -> Result<WorkbenchMcpServerConfigSnapshot, WorkbenchMcpConfigControlError> {
            let mut guard = self.items.lock().unwrap();
            let current = guard.get(server_id).map_or(0, |(rev, _)| *rev);
            if request.expected_revision != current {
                return Err(WorkbenchMcpConfigControlError::Conflict(
                    "revision conflict".to_owned(),
                ));
            }
            let next_rev = current + 1;
            let view = WorkbenchMcpServerConfigView {
                server_id: server_id.to_owned(),
                display_name: request.display_name,
                enabled: request.enabled,
                transport: request.transport,
                command: request.command,
                args: request.args,
                working_dir: request.working_dir,
                env_vars: request.env_vars,
                url: request.url,
                header_envs: request.header_envs,
                allow_localhost: request.allow_localhost,
                allow_insecure_http: request.allow_insecure_http,
                network_scope: None,
                startup_policy: request.startup_policy,
                timeout_secs: request.timeout_secs,
                connect_timeout_secs: request.connect_timeout_secs,
                request_timeout_secs: request.request_timeout_secs,
                tool_execution_timeout_secs: request.tool_execution_timeout_secs,
                max_response_bytes: request.max_response_bytes,
                read_only: request.read_only,
                operator_attest_read_only: request.operator_attest_read_only,
                allowed_tool_names: request.allowed_tool_names,
                allowed_tool_name_prefixes: request.allowed_tool_name_prefixes,
                allowed_resource_uri_prefixes: request.allowed_resource_uri_prefixes,
                allowed_mutation_tools: request.allowed_mutation_tools,
                mutation_risk_class: request.mutation_risk_class,
                mutation_scope: request.mutation_scope,
                mutation_grant_ttl_secs: request.mutation_grant_ttl_secs,
                mutation_max_input_bytes: request.mutation_max_input_bytes,
                mutation_max_output_bytes: request.mutation_max_output_bytes,
            };
            guard.insert(server_id.to_owned(), (next_rev, view.clone()));
            Ok(WorkbenchMcpServerConfigSnapshot {
                server_id: server_id.to_owned(),
                revision: next_rev,
                config: view,
                hot_reloaded: Some(true),
            })
        }

        async fn delete_config(
            &self,
            server_id: &str,
            expected_revision: u64,
        ) -> Result<WorkbenchMcpServerConfigDeleteOutcome, WorkbenchMcpConfigControlError> {
            let mut guard = self.items.lock().unwrap();
            let Some((current, _)) = guard.get(server_id) else {
                return Err(WorkbenchMcpConfigControlError::NotFound);
            };
            if *current != expected_revision {
                return Err(WorkbenchMcpConfigControlError::Conflict(
                    "revision conflict".to_owned(),
                ));
            }
            guard.remove(server_id);
            Ok(WorkbenchMcpServerConfigDeleteOutcome {
                server_id: server_id.to_owned(),
                deleted: true,
                revoked_grant_count: 1,
                hot_reloaded: true,
            })
        }
    }

    #[tokio::test]
    async fn mcp_config_endpoints_return_503_when_port_missing() {
        let (router, _app, _state) = fixture().await;
        for (method, path, body) in [
            (
                Method::GET,
                "/api/workbench/v1/mcp/servers/docs/config",
                None,
            ),
            (
                Method::PUT,
                "/api/workbench/v1/mcp/servers/docs/config",
                Some(json!({
                    "expected_revision": 0,
                    "transport": "stdio",
                    "command": "npx",
                    "read_only": true
                })),
            ),
            (
                Method::DELETE,
                "/api/workbench/v1/mcp/servers/docs/config?expected_revision=0",
                None,
            ),
        ] {
            let (status, _, payload) = call(&router, method, path, body.as_ref()).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {payload}");
        }
    }

    #[tokio::test]
    async fn mcp_config_crud_validation_conflict_and_delete() {
        let (_router, _app, state) = fixture().await;
        let router = router(state.with_mcp_config_control(MockMcpConfigControl::new()));

        let (status, _, caps) =
            call(&router, Method::GET, "/api/workbench/v1/capabilities", None).await;
        assert_eq!(status, StatusCode::OK, "{caps}");
        assert_eq!(caps["features"]["mcp_config_write"], true);

        // Reject secret-like env_var.
        let (status, _, bad_env) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/mcp/servers/docs/config",
            Some(&json!({
                "expected_revision": 0,
                "transport": "stdio",
                "command": "npx",
                "env_vars": ["API_KEY=secret"],
                "read_only": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_env}");

        // Reject unknown field.
        let (status, _, unknown) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/mcp/servers/docs/config",
            Some(&json!({
                "expected_revision": 0,
                "transport": "stdio",
                "command": "npx",
                "read_only": true,
                "bogus": 1
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{unknown}");

        // Create read-only stdio server.
        let (status, _, created) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/mcp/servers/fs-ro/config",
            Some(&json!({
                "expected_revision": 0,
                "display_name": "Filesystem Readonly",
                "transport": "stdio",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "."],
                "env_vars": ["NODE_ENV"],
                "read_only": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["revision"], 1);
        assert_eq!(created["hot_reloaded"], true);

        // Stale revision conflict.
        let (status, _, conflict) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/mcp/servers/fs-ro/config",
            Some(&json!({
                "expected_revision": 0,
                "transport": "stdio",
                "command": "npx",
                "read_only": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

        // Create remote http server with header_envs.
        let (status, _, http_created) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/mcp/servers/docs-http/config",
            Some(&json!({
                "expected_revision": 0,
                "transport": "http",
                "url": "https://mcp.example.com/v1",
                "header_envs": [{
                    "name": "Authorization",
                    "env_var": "DOCS_MCP_TOKEN",
                    "value_format": "bearer"
                }],
                "read_only": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{http_created}");

        // Delete fs-ro and verify GET returns 404.
        let (status, _, deleted) = call(
            &router,
            Method::DELETE,
            "/api/workbench/v1/mcp/servers/fs-ro/config?expected_revision=1",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{deleted}");
        assert_eq!(deleted["deleted"], true);
        assert_eq!(deleted["revoked_grant_count"], 1);

        let (status, _, missing) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/mcp/servers/fs-ro/config",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }
}
