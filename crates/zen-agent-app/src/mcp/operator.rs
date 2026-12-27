use sha2::{Digest, Sha256};
use zen_agent_domain::{
    ExternalSourceTrustPolicy, ExternalSourceTrustReadinessState,
    McpOperatorOAuthRegistrationSummary, McpOperatorReasonCode, McpOperatorServerRuntimeState,
    McpServerOperatorSnapshot, RuntimeResolutionEvidence, SourceTransport,
};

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
    pub credential_env_keys: Vec<String>,
    pub timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub tool_execution_timeout_secs: u64,
    pub max_response_bytes: u64,
    pub allow_localhost: bool,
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
    pub trust_state: Option<String>,
    pub oauth_registration: Option<McpOperatorOAuthRegistrationSummary>,
}

impl Default for McpOperatorConfigInput {
    fn default() -> Self {
        Self {
            server_id: String::new(),
            display_name: String::new(),
            enabled: false,
            transport: String::new(),
            command: None,
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: Vec::new(),
            working_dir: None,
            env_keys: Vec::new(),
            credential_ref: None,
            header_ref_names: Vec::new(),
            credential_env_keys: Vec::new(),
            timeout_secs: 0,
            connect_timeout_secs: 0,
            request_timeout_secs: 0,
            tool_execution_timeout_secs: 0,
            max_response_bytes: 1_048_576,
            allow_localhost: false,
            allow_insecure_http: false,
            startup_policy: String::new(),
            allowed_tool_name_prefixes: Vec::new(),
            allowed_tool_names: Vec::new(),
            allowed_mutation_tools: Vec::new(),
            mutation_risk_class: None,
            mutation_scope: None,
            mutation_grant_ttl_secs: 86_400,
            mutation_max_input_bytes: 65_536,
            mutation_max_output_bytes: 131_072,
            allowed_resource_uri_prefixes: Vec::new(),
            read_only: true,
            operator_attest_read_only: false,
            trust_state: None,
            oauth_registration: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOperatorConfigErrorInput {
    pub file_name: String,
    pub reason_code: String,
    pub message: String,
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
        catalog_digest: String::new(),
        startup_policy: "never".to_owned(),
        read_only: true,
        operator_attest_read_only: false,
        read_only_source: Some("none".to_owned()),
        credential_refs: vec![],
        trust_state: None,
        allowed_tool_name_prefixes: vec![],
        allowed_resource_uri_prefixes: vec![],
        latest_check: None,
        next_action: None,
        authorization_state: None,
        authorization_reason_code: None,
        authorization_expiry: None,
        authorization_redaction_marker: None,
        runtime_resolution: None,
        oauth_registration: None,
        grant_status: None,
        active_mutation_grant_count: 0,
        mutation_scope: None,
        descriptor_hint_conflicts: Vec::new(),
        mutation_risk_class: None,
        network_scope: None,
    }
}

pub fn digest_mcp_config(config: &McpOperatorConfigInput) -> String {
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
        "credential_env_keys": config.credential_env_keys,
        "timeout_secs": config.timeout_secs,
        "connect_timeout_secs": config.connect_timeout_secs,
        "request_timeout_secs": config.request_timeout_secs,
        "tool_execution_timeout_secs": config.tool_execution_timeout_secs,
        "max_response_bytes": config.max_response_bytes,
        "allow_localhost": config.allow_localhost,
        "allow_insecure_http": config.allow_insecure_http,
        "startup_policy": config.startup_policy,
        "allowed_tool_name_prefixes": config.allowed_tool_name_prefixes,
        "allowed_tool_names": config.allowed_tool_names,
        "allowed_mutation_tools": config.allowed_mutation_tools,
        "mutation_risk_class": config.mutation_risk_class,
        "mutation_scope": config.mutation_scope,
        "mutation_grant_ttl_secs": config.mutation_grant_ttl_secs,
        "mutation_max_input_bytes": config.mutation_max_input_bytes,
        "mutation_max_output_bytes": config.mutation_max_output_bytes,
        "allowed_resource_uri_prefixes": config.allowed_resource_uri_prefixes,
        "read_only": config.read_only,
        "operator_attest_read_only": config.operator_attest_read_only,
        "trust_state": config.trust_state,
        "oauth_registration": config.oauth_registration,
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

pub(crate) fn stdio_trust_block_reason(policy: &ExternalSourceTrustPolicy) -> Option<String> {
    if policy.readiness_state != ExternalSourceTrustReadinessState::Trusted {
        return Some("mcp.trust.missing_policy".to_owned());
    }
    if !policy.allowed_transports.contains(&SourceTransport::Stdio) {
        return Some("mcp.trust.transport_denied".to_owned());
    }
    if !policy.allow_local_process {
        return Some("mcp.trust.local_process_denied".to_owned());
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

pub(crate) fn mcp_operator_next_action(
    config: &McpOperatorConfigInput,
    enabled: bool,
    reason_code: &str,
) -> String {
    if !enabled {
        return "enable".to_owned();
    }
    if reason_code == "mcp.mutation.personal_edition_required" {
        return format!(
            "MCP write mode is personal-edition only; keep {} read_only = true in team edition.",
            config.server_id
        );
    }
    if reason_code.starts_with("mcp.trust.") {
        let mut command = format!(
            "external-source-trust upsert --source-kind mcp --source-id mcp.{} --transport {}",
            config.server_id, config.transport
        );
        if matches!(config.transport.as_str(), "http" | "sse") {
            command.push_str(" --allow-network-egress");
        }
        if config.transport == "stdio" {
            command.push_str(" --allow-local-process");
        }
        return command;
    }
    if reason_code == McpOperatorReasonCode::CredentialMissing.as_str() {
        let env_key = config
            .credential_env_keys
            .first()
            .map(String::as_str)
            .unwrap_or("the configured MCP credential environment variable");
        return format!("Set {env_key}, then run mcp check.");
    }
    if reason_code == McpOperatorReasonCode::TransportUnauthorized.as_str() {
        return format!(
            "Renew or reissue the credential for {}, then run mcp check.",
            config.server_id
        );
    }
    if reason_code == McpOperatorReasonCode::TransportForbidden.as_str() {
        return format!(
            "Check the server-side principal permissions and allowed project scope for {}, then run mcp check.",
            config.server_id
        );
    }
    if reason_code == McpOperatorReasonCode::TransportSessionExpired.as_str() {
        return format!(
            "Reinitialize the MCP session for {} and run mcp check.",
            config.server_id
        );
    }
    "check".to_owned()
}

pub(crate) fn classify_mcp_operator_transport_error(
    error: &anyhow::Error,
) -> (McpOperatorReasonCode, String) {
    let message = error.to_string().to_ascii_lowercase();
    if message.contains("mcp.operator.credential.missing")
        || message.contains("credential.disabled")
    {
        (
            McpOperatorReasonCode::CredentialMissing,
            "credential_missing".to_owned(),
        )
    } else if message.contains("unauthorized") || message.contains("401") {
        (
            McpOperatorReasonCode::TransportUnauthorized,
            "unauthorized".to_owned(),
        )
    } else if message.contains("forbidden") || message.contains("403") {
        (
            McpOperatorReasonCode::TransportForbidden,
            "forbidden".to_owned(),
        )
    } else if message.contains("session_expired") || message.contains("session expired") {
        (
            McpOperatorReasonCode::TransportSessionExpired,
            "session_expired".to_owned(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_operator_config() -> McpOperatorConfigInput {
        McpOperatorConfigInput {
            server_id: "tavily".to_owned(),
            display_name: "Tavily".to_owned(),
            enabled: true,
            transport: "stdio".to_owned(),
            command: Some("npx.cmd".to_owned()),
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
            endpoint_url: None,
            args: vec![],
            working_dir: None,
            env_keys: vec![],
            credential_ref: None,
            header_ref_names: vec![],
            credential_env_keys: vec![],
            timeout_secs: 30,
            connect_timeout_secs: 8,
            request_timeout_secs: 30,
            tool_execution_timeout_secs: 30,
            max_response_bytes: 1_048_576,
            allow_localhost: false,
            startup_policy: "manual".to_owned(),
            allowed_tool_name_prefixes: vec![],
            allowed_tool_names: vec!["tavily_search".to_owned()],
            allowed_resource_uri_prefixes: vec![],
            read_only: true,
            operator_attest_read_only: false,
            trust_state: None,
            oauth_registration: None,
            ..Default::default()
        }
    }

    #[test]
    fn digest_mcp_config_changes_when_operator_attest_toggles() {
        let mut config = sample_operator_config();
        let d1 = digest_mcp_config(&config);
        config.operator_attest_read_only = true;
        let d2 = digest_mcp_config(&config);
        assert_ne!(d1, d2);
    }

    #[test]
    fn digest_mcp_config_changes_when_tool_execution_timeout_changes() {
        let mut config = sample_operator_config();
        let d1 = digest_mcp_config(&config);
        config.tool_execution_timeout_secs = 300;
        let d2 = digest_mcp_config(&config);
        assert_ne!(d1, d2);
    }

    #[test]
    fn digest_mcp_config_changes_when_any_mutation_field_changes() {
        let base = sample_operator_config();
        let mutations: Vec<Box<dyn FnOnce(&mut McpOperatorConfigInput)>> = vec![
            Box::new(|config| {
                config.allowed_mutation_tools = vec!["write_doc".to_owned()];
            }),
            Box::new(|config| {
                config.mutation_risk_class = Some("write_workspace".to_owned());
            }),
            Box::new(|config| {
                config.mutation_scope = Some("docs/out".to_owned());
            }),
            Box::new(|config| {
                config.mutation_grant_ttl_secs = 172_800;
            }),
            Box::new(|config| {
                config.mutation_max_input_bytes = 32_768;
            }),
            Box::new(|config| {
                config.mutation_max_output_bytes = 65_536;
            }),
            Box::new(|config| {
                config.allow_insecure_http = true;
            }),
        ];
        for mutate in mutations {
            let mut config = base.clone();
            let before = digest_mcp_config(&config);
            mutate(&mut config);
            assert_ne!(before, digest_mcp_config(&config));
        }
    }

    #[test]
    fn transport_error_classification_distinguishes_forbidden_and_session_expired() {
        let forbidden = anyhow::anyhow!("mcp.operator.transport.forbidden");
        let (reason, category) = classify_mcp_operator_transport_error(&forbidden);
        assert_eq!(reason, McpOperatorReasonCode::TransportForbidden);
        assert_eq!(category, "forbidden");

        let expired = anyhow::anyhow!("mcp.operator.transport.session_expired");
        let (reason, category) = classify_mcp_operator_transport_error(&expired);
        assert_eq!(reason, McpOperatorReasonCode::TransportSessionExpired);
        assert_eq!(category, "session_expired");

        let config = sample_operator_config();
        assert!(mcp_operator_next_action(&config, true, reason.as_str()).contains("Reinitialize"));
        assert!(mcp_operator_next_action(
            &config,
            true,
            McpOperatorReasonCode::TransportForbidden.as_str()
        )
        .contains("principal permissions"));
    }
}
