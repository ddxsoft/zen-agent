use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustReadinessState, McpOperatorAction, McpOperatorReasonCode,
    McpOperatorServerRuntimeState, McpServerCheckEvidence, McpServerEnabledOverride,
    McpServerOperatorSnapshot, RuntimeResolutionEvidence, RuntimeResolutionState, SourceTransport,
};
use zen_agent_ports::{McpInitializeRequest, McpListResourcesRequest, McpListToolsRequest};

use crate::{build_bootstrap_workspace, session_runtime::SessionRuntimeAppService};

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
        let mut snapshots = Vec::new();
        for config in &self.mcp_operator_config_catalog_ref().configs {
            snapshots.push(self.snapshot_for_mcp_config(config).await?);
        }
        for error in &self.mcp_operator_config_catalog_ref().errors {
            snapshots.push(snapshot_for_invalid_mcp_config(error));
        }
        snapshots.sort_by(|left, right| left.server_id.cmp(&right.server_id));
        Ok(snapshots)
    }

    pub async fn inspect_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        let server_id = server_id.as_ref();
        if let Some(config) = self.mcp_operator_config(server_id) {
            return self.snapshot_for_mcp_config(config).await;
        }
        if let Some(error) = self
            .mcp_operator_config_catalog_ref()
            .errors
            .iter()
            .find(|error| error.file_name == server_id)
        {
            return Ok(snapshot_for_invalid_mcp_config(error));
        }
        Err(anyhow!("unknown MCP server: {server_id}"))
    }

    pub async fn enable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.set_mcp_server_enabled_override(server_id.as_ref(), true, None)
            .await
    }

    pub async fn disable_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.set_mcp_server_enabled_override(server_id.as_ref(), false, disabled_reason)
            .await
    }

    pub async fn check_mcp_server_for_operator(
        &self,
        server_id: impl AsRef<str>,
    ) -> Result<McpServerCheckEvidence> {
        let server_id = server_id.as_ref();
        let config = self
            .mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        let override_record = store
            .get_mcp_server_enabled_override(&workspace_id, server_id)
            .await?;
        let effective_enabled = override_record
            .as_ref()
            .map(|record| record.enabled)
            .unwrap_or(config.enabled);
        if !effective_enabled {
            let evidence = self
                .build_mcp_check_evidence(
                    config,
                    McpOperatorServerRuntimeState::Disabled,
                    McpOperatorReasonCode::ConfigDisabled.as_str().to_owned(),
                    "MCP server is disabled by configuration or operator override".to_owned(),
                    "skipped".to_owned(),
                    0,
                    None,
                    0,
                    0,
                    0,
                    0,
                )
                .await?;
            store
                .record_mcp_server_check_evidence(evidence.clone())
                .await?;
            return Ok(evidence);
        }

        if is_remote_mcp_transport(&config.transport) {
            if let Some(reason_code) = self.mcp_check_trust_block_reason(config).await? {
                let evidence = self
                    .build_mcp_check_evidence(
                        config,
                        McpOperatorServerRuntimeState::Blocked,
                        reason_code,
                        "MCP remote check is blocked by trust policy".to_owned(),
                        "trust_blocked".to_owned(),
                        config.timeout_secs.saturating_mul(1000),
                        None,
                        0,
                        0,
                        0,
                        0,
                    )
                    .await?;
                store
                    .record_mcp_server_check_evidence(evidence.clone())
                    .await?;
                return Ok(evidence);
            }
        }

        if config.transport == "stdio" && config.runtime_kind.is_some() {
            let runtime_resolution = config.runtime_resolution.clone();
            if !runtime_resolution
                .as_ref()
                .is_some_and(|evidence| evidence.state == RuntimeResolutionState::Ready)
            {
                let evidence = self
                    .build_mcp_check_evidence(
                        config,
                        McpOperatorServerRuntimeState::Blocked,
                        McpOperatorReasonCode::RuntimeSetupNeeded
                            .as_str()
                            .to_owned(),
                        "MCP stdio runtime is not ready".to_owned(),
                        "runtime_setup_needed".to_owned(),
                        config.timeout_secs.saturating_mul(1000),
                        None,
                        0,
                        0,
                        0,
                        0,
                    )
                    .await?;
                store
                    .record_mcp_server_check_evidence(evidence.clone())
                    .await?;
                return Ok(evidence);
            }
        }

        let mcp_client = self
            .mcp_client_for_operator()
            .ok_or_else(|| anyhow!("MCP client is not configured"))?;
        let timeout_ms = config.timeout_secs.saturating_mul(1000);
        let init_result = mcp_client
            .initialize(McpInitializeRequest {
                server_id: server_id.to_owned(),
            })
            .await;
        let (
            runtime_state,
            reason_code,
            message,
            startup_result,
            transport_error_category,
            tool_count,
            resource_count,
        ) = match init_result {
            Ok(status) => {
                let tools = mcp_client
                    .list_tools(McpListToolsRequest {
                        server_id: server_id.to_owned(),
                    })
                    .await;
                let resources = mcp_client
                    .list_resources(McpListResourcesRequest {
                        server_id: server_id.to_owned(),
                    })
                    .await;
                match (tools, resources) {
                    (Ok(tools), Ok(resources)) => (
                        McpOperatorServerRuntimeState::Ready,
                        McpOperatorReasonCode::CheckSucceeded.as_str().to_owned(),
                        status.message,
                        "initialized".to_owned(),
                        None,
                        tools.len() as u32,
                        resources.len() as u32,
                    ),
                    (tools, resources) => (
                        McpOperatorServerRuntimeState::Degraded,
                        McpOperatorReasonCode::CatalogDegraded.as_str().to_owned(),
                        format!(
                            "MCP catalog check failed after initialize: tools={} resources={}",
                            error_message(tools.err()),
                            error_message(resources.err())
                        ),
                        "initialized_catalog_degraded".to_owned(),
                        None,
                        0,
                        0,
                    ),
                }
            }
            Err(error) => {
                let (reason_code, transport_error_category) =
                    classify_mcp_operator_transport_error(&error);
                (
                    McpOperatorServerRuntimeState::Degraded,
                    reason_code.as_str().to_owned(),
                    format!("MCP initialize failed: {error}"),
                    "failed".to_owned(),
                    Some(transport_error_category),
                    0,
                    0,
                )
            }
        };

        let evidence = self
            .build_mcp_check_evidence(
                config,
                runtime_state,
                reason_code,
                message,
                startup_result,
                timeout_ms,
                transport_error_category,
                tool_count,
                resource_count,
                0,
                0,
            )
            .await?;
        store
            .record_mcp_server_check_evidence(evidence.clone())
            .await?;
        Ok(evidence)
    }

    fn mcp_operator_config(&self, server_id: &str) -> Option<&McpOperatorConfigInput> {
        self.mcp_operator_config_catalog_ref()
            .configs
            .iter()
            .find(|config| config.server_id == server_id)
    }

    fn mcp_operator_store(&self) -> Result<&dyn zen_agent_ports::McpOperatorStorePort> {
        self.mcp_operator_store_ref()
            .ok_or_else(|| anyhow!("MCP operator store is not configured"))
    }

    async fn mcp_check_trust_block_reason(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<Option<String>> {
        let Some(store) = self.external_source_trust_policy_store_ref() else {
            return Ok(Some("mcp.trust.missing_policy".to_owned()));
        };
        let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
        let Some(policy) = store
            .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source_id)
            .await?
        else {
            return Ok(Some("mcp.trust.missing_policy".to_owned()));
        };
        Ok(remote_trust_block_reason(&policy, &config.transport))
    }

    async fn set_mcp_server_enabled_override(
        &self,
        server_id: &str,
        enabled: bool,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.mcp_operator_config(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))?;
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        store
            .set_mcp_server_enabled_override(McpServerEnabledOverride {
                workspace_id: workspace_id.0,
                server_id: server_id.to_owned(),
                enabled,
                disabled_reason: if enabled { None } else { disabled_reason },
                updated_at: now_rfc3339()?,
            })
            .await?;
        self.inspect_mcp_server_for_operator(server_id).await
    }

    async fn snapshot_for_mcp_config(
        &self,
        config: &McpOperatorConfigInput,
    ) -> Result<McpServerOperatorSnapshot> {
        let store = self.mcp_operator_store()?;
        let workspace_id = build_bootstrap_workspace();
        let override_record = store
            .get_mcp_server_enabled_override(&workspace_id, &config.server_id)
            .await?;
        let latest_check = store
            .latest_mcp_server_check_evidence(&workspace_id, &config.server_id)
            .await?;
        let enabled = override_record
            .as_ref()
            .map(|record| record.enabled)
            .unwrap_or(config.enabled);
        let runtime_state = if !enabled {
            McpOperatorServerRuntimeState::Disabled.as_str().to_owned()
        } else {
            latest_check
                .as_ref()
                .map(|check| check.runtime_state.clone())
                .unwrap_or_else(|| McpOperatorServerRuntimeState::Enabled.as_str().to_owned())
        };
        let reason_code = if !enabled {
            McpOperatorReasonCode::ConfigDisabled.as_str().to_owned()
        } else {
            latest_check
                .as_ref()
                .map(|check| check.reason_code.clone())
                .unwrap_or_else(|| McpOperatorReasonCode::ConfigReady.as_str().to_owned())
        };
        Ok(McpServerOperatorSnapshot {
            server_id: config.server_id.clone(),
            display_name: config.display_name.clone(),
            enabled,
            transport: config.transport.clone(),
            endpoint_summary: endpoint_summary(config.endpoint_url.as_deref()),
            network_egress_posture: network_egress_posture(
                config,
                runtime_state_for_network(&runtime_state),
            ),
            tls_policy: tls_policy(config.endpoint_url.as_deref()),
            runtime_state,
            reason_code,
            config_digest: digest_mcp_config(config),
            startup_policy: config.startup_policy.clone(),
            read_only: config.read_only,
            credential_refs: config.env_keys.clone(),
            trust_state: config.trust_state.clone(),
            allowed_tool_name_prefixes: config.allowed_tool_name_prefixes.clone(),
            allowed_resource_uri_prefixes: config.allowed_resource_uri_prefixes.clone(),
            latest_check: latest_check.clone(),
            next_action: Some(
                if enabled {
                    McpOperatorAction::Check
                } else {
                    McpOperatorAction::Enable
                }
                .as_str()
                .to_owned(),
            ),
            runtime_resolution: latest_check
                .as_ref()
                .and_then(|check| check.runtime_resolution.clone())
                .or_else(|| config.runtime_resolution.clone()),
        })
    }

    async fn build_mcp_check_evidence(
        &self,
        config: &McpOperatorConfigInput,
        runtime_state: McpOperatorServerRuntimeState,
        reason_code: impl Into<String>,
        message: String,
        startup_result: String,
        timeout_ms: u64,
        transport_error_category: Option<String>,
        tool_count: u32,
        resource_count: u32,
        degraded_resource_count: u32,
        degraded_tool_count: u32,
    ) -> Result<McpServerCheckEvidence> {
        Ok(McpServerCheckEvidence {
            evidence_id: Uuid::new_v4().to_string(),
            workspace_id: build_bootstrap_workspace().0,
            server_id: config.server_id.clone(),
            config_digest: digest_mcp_config(config),
            runtime_state: runtime_state.as_str().to_owned(),
            reason_code: reason_code.into(),
            message,
            credential_refs: mcp_credential_refs(config),
            trust_state: config.trust_state.clone(),
            startup_result,
            timeout_ms,
            tool_count,
            resource_count,
            degraded_resource_count,
            degraded_tool_count,
            transport: config.transport.clone(),
            endpoint_summary: endpoint_summary(config.endpoint_url.as_deref()),
            network_egress_posture: network_egress_posture(config, runtime_state),
            tls_policy: tls_policy(config.endpoint_url.as_deref()),
            response_byte_bound: config.max_response_bytes,
            transport_error_category,
            redaction_marker: "credential_refs_only".to_owned(),
            checked_at: now_rfc3339()?,
            runtime_resolution: config.runtime_resolution.clone(),
        })
    }
}

fn runtime_state_for_network(runtime_state: &str) -> McpOperatorServerRuntimeState {
    if runtime_state == McpOperatorServerRuntimeState::Blocked.as_str() {
        McpOperatorServerRuntimeState::Blocked
    } else {
        McpOperatorServerRuntimeState::Enabled
    }
}

fn snapshot_for_invalid_mcp_config(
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

fn digest_mcp_config(config: &McpOperatorConfigInput) -> String {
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

fn digest_invalid_mcp_config(error: &McpOperatorConfigErrorInput) -> String {
    let value = serde_json::json!({
        "file_name": error.file_name,
        "reason_code": error.reason_code,
        "message": error.message,
    });
    format_sha256(&value.to_string())
}

fn is_remote_mcp_transport(transport: &str) -> bool {
    matches!(transport, "http" | "sse")
}

fn source_transport_for_mcp(transport: &str) -> Option<SourceTransport> {
    match transport {
        "stdio" => Some(SourceTransport::Stdio),
        "http" => Some(SourceTransport::Http),
        "sse" => Some(SourceTransport::Sse),
        _ => None,
    }
}

fn remote_trust_block_reason(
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

fn network_egress_posture(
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

fn endpoint_summary(endpoint_url: Option<&str>) -> Option<String> {
    let endpoint_url = endpoint_url?;
    let (scheme, rest) = endpoint_url.split_once("://")?;
    let host = rest.split('/').next().unwrap_or_default();
    Some(format!("{scheme}://{host}"))
}

fn tls_policy(endpoint_url: Option<&str>) -> String {
    match endpoint_url {
        Some(value) if value.starts_with("https://") => "required".to_owned(),
        Some(value) if value.starts_with("http://") => "allowed_local_only".to_owned(),
        _ => "not_applicable".to_owned(),
    }
}

fn mcp_credential_refs(config: &McpOperatorConfigInput) -> Vec<String> {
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

fn classify_mcp_operator_transport_error(error: &anyhow::Error) -> (McpOperatorReasonCode, String) {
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

fn format_sha256(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

fn now_rfc3339() -> Result<String> {
    Ok(OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?)
}

fn error_message(error: Option<anyhow::Error>) -> String {
    error
        .map(|error| error.to_string())
        .unwrap_or_else(|| "ok".to_owned())
}
