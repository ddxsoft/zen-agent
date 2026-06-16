use anyhow::Result;
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ExternalSourceTrustPolicy, ExternalSourceTrustReadinessState, McpOperatorReasonCode,
    McpOperatorServerRuntimeState, McpServerCheckEvidence, McpServerOperatorSnapshot,
    RuntimeResolutionEvidence, SourceTransport,
};

use crate::session_runtime::SessionRuntimeAppService;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpOperatorConfigCatalogInput {
    pub configs: Vec<McpOperatorConfigInput>,
    pub errors: Vec<McpOperatorConfigErrorInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOperatorConfigInput {
    pub server_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub transport: String,
    pub command: Option<String>,
    pub runtime_kind: Option<String>,
    pub script_entrypoint: Option<String>,
    pub runtime_resolution: Option<RuntimeResolutionEvidence>,
    pub endpoint_url: Option<String>,
    pub args: Vec<String>,
    pub working_dir: Option<String>,
    pub env_keys: Vec<String>,
    pub credential_ref: Option<String>,
    pub header_ref_names: Vec<String>,
    pub timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub max_response_bytes: u64,
    pub allow_localhost: bool,
    pub startup_policy: String,
    pub allowed_tool_name_prefixes: Vec<String>,
    pub allowed_resource_uri_prefixes: Vec<String>,
    pub read_only: bool,
    pub trust_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOperatorConfigErrorInput {
    pub file_name: String,
    pub reason_code: String,
    pub message: String,
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub async fn list_mcp_servers_for_operator(&self) -> Result<Vec<McpServerOperatorSnapshot>> {
        self.runtime_architecture_ref()
            .list_mcp_servers_for_operator()
            .await
    }

    pub async fn inspect_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime_architecture_ref()
            .inspect_mcp_server_for_operator(server_id.as_ref())
            .await
    }

    pub async fn enable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime_architecture_ref()
            .enable_mcp_server_for_operator(server_id.as_ref())
            .await
    }

    pub async fn disable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime_architecture_ref()
            .disable_mcp_server_for_operator(server_id.as_ref(), disabled_reason)
            .await
    }

    pub async fn check_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerCheckEvidence> {
        self.runtime_architecture_ref()
            .check_mcp_server_for_operator(server_id.as_ref())
            .await
    }
}

pub(crate) fn runtime_state_for_network(runtime_state: &str) -> McpOperatorServerRuntimeState {
    if runtime_state == McpOperatorServerRuntimeState::Blocked.as_str() {
        McpOperatorServerRuntimeState::Blocked
    } else {
        McpOperatorServerRuntimeState::Enabled
    }
}

pub(crate) fn snapshot_for_invalid_mcp_config(
    error: &McpOperatorConfigErrorInput,
) -> McpServerOperatorSnapshot {
    McpServerOperatorSnapshot {
        server_id: error.file_name.clone(),
        display_name: error.file_name.clone(),
        enabled: false,
        transport: "unknown".to_owned(),
        endpoint_summary: None,
        network_egress_posture: "not_applicable".to_owned(),
        tls_policy: "not_applicable".to_owned(),
        runtime_state: McpOperatorServerRuntimeState::Blocked.as_str().to_owned(),
        reason_code: if error.reason_code.is_empty() {
            McpOperatorReasonCode::ConfigInvalid.as_str().to_owned()
        } else {
            error.reason_code.clone()
        },
        config_digest: digest_invalid_mcp_config(error),
        startup_policy: "never".to_owned(),
        read_only: true,
        credential_refs: vec![],
        trust_state: None,
        allowed_tool_name_prefixes: vec![],
        allowed_resource_uri_prefixes: vec![],
        latest_check: None,
        next_action: None,
        runtime_resolution: None,
    }
}

pub(crate) fn digest_mcp_config(config: &McpOperatorConfigInput) -> String {
    let value = serde_json::json!({
        "server_id": config.server_id,
        "display_name": config.display_name,
        "enabled": config.enabled,
        "transport": config.transport,
        "command": config.command,
        "runtime_kind": config.runtime_kind,
        "script_entrypoint": config.script_entrypoint,
        "endpoint_url": config.endpoint_url,
        "args": config.args,
        "working_dir": config.working_dir,
        "env_keys": config.env_keys,
        "credential_ref": config.credential_ref,
        "header_ref_names": config.header_ref_names,
        "timeout_secs": config.timeout_secs,
        "connect_timeout_secs": config.connect_timeout_secs,
        "request_timeout_secs": config.request_timeout_secs,
        "max_response_bytes": config.max_response_bytes,
        "allow_localhost": config.allow_localhost,
        "startup_policy": config.startup_policy,
        "allowed_tool_name_prefixes": config.allowed_tool_name_prefixes,
        "allowed_resource_uri_prefixes": config.allowed_resource_uri_prefixes,
        "read_only": config.read_only,
        "trust_state": config.trust_state,
    });
    format_sha256(&value.to_string())
}

pub(crate) fn digest_invalid_mcp_config(error: &McpOperatorConfigErrorInput) -> String {
    let value = serde_json::json!({
        "file_name": error.file_name,
        "reason_code": error.reason_code,
        "message": error.message,
    });
    format_sha256(&value.to_string())
}

pub(crate) fn is_remote_mcp_transport(transport: &str) -> bool {
    matches!(transport, "http" | "sse")
}

pub(crate) fn source_transport_for_mcp(transport: &str) -> Option<SourceTransport> {
    match transport {
        "stdio" => Some(SourceTransport::Stdio),
        "http" => Some(SourceTransport::Http),
        "sse" => Some(SourceTransport::Sse),
        _ => None,
    }
}

pub(crate) fn remote_trust_block_reason(
    policy: &ExternalSourceTrustPolicy,
    transport: &str,
) -> Option<String> {
    if policy.readiness_state != ExternalSourceTrustReadinessState::Trusted {
        return Some("mcp.trust.missing_policy".to_owned());
    }
    let Some(requested_transport) = source_transport_for_mcp(transport) else {
        return Some("mcp.trust.transport_denied".to_owned());
    };
    if !policy.allowed_transports.contains(&requested_transport) {
        return Some("mcp.trust.transport_denied".to_owned());
    }
    if is_remote_mcp_transport(transport) && !policy.allow_network_egress {
        return Some("mcp.trust.network_egress_denied".to_owned());
    }
    None
}

pub(crate) fn network_egress_posture(
    config: &McpOperatorConfigInput,
    runtime_state: McpOperatorServerRuntimeState,
) -> String {
    if !is_remote_mcp_transport(&config.transport) {
        "not_required".to_owned()
    } else if runtime_state == McpOperatorServerRuntimeState::Blocked {
        "denied".to_owned()
    } else {
        "allowed".to_owned()
    }
}

pub(crate) fn endpoint_summary(endpoint_url: Option<&str>) -> Option<String> {
    let endpoint_url = endpoint_url?;
    let (scheme, rest) = endpoint_url.split_once("://")?;
    let host = rest.split('/').next().unwrap_or_default();
    Some(format!("{scheme}://{host}"))
}

pub(crate) fn tls_policy(endpoint_url: Option<&str>) -> String {
    match endpoint_url {
        Some(value) if value.starts_with("https://") => "required".to_owned(),
        Some(value) if value.starts_with("http://") => "allowed_local_only".to_owned(),
        _ => "not_applicable".to_owned(),
    }
}

pub(crate) fn mcp_credential_refs(config: &McpOperatorConfigInput) -> Vec<String> {
    config
        .env_keys
        .iter()
        .map(|key| format!("env:{key}"))
        .chain(config.credential_ref.iter().cloned())
        .chain(
            config
                .header_ref_names
                .iter()
                .map(|name| format!("header:{name}")),
        )
        .collect()
}

pub(crate) fn classify_mcp_operator_transport_error(
    error: &anyhow::Error,
) -> (McpOperatorReasonCode, String) {
    let message = error.to_string().to_ascii_lowercase();
    if message.contains("unauthorized") || message.contains("401") {
        (
            McpOperatorReasonCode::TransportUnauthorized,
            "unauthorized".to_owned(),
        )
    } else if message.contains("timeout") {
        (
            McpOperatorReasonCode::TransportTimeout,
            "timeout".to_owned(),
        )
    } else if message.contains("tls") || message.contains("certificate") {
        (
            McpOperatorReasonCode::TransportTlsFailed,
            "tls_failed".to_owned(),
        )
    } else if message.contains("json") || message.contains("protocol") || message.contains("result")
    {
        (
            McpOperatorReasonCode::TransportProtocolInvalid,
            "protocol_invalid".to_owned(),
        )
    } else {
        (
            McpOperatorReasonCode::TransportConnectFailed,
            "connect_failed".to_owned(),
        )
    }
}

pub(crate) fn format_sha256(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

pub(crate) fn error_message(error: Option<anyhow::Error>) -> String {
    error
        .map(|error| error.to_string())
        .unwrap_or_else(|| "ok".to_owned())
}
