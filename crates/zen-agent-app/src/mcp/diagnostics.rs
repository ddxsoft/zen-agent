use std::collections::{BTreeMap, BTreeSet};

use zen_agent_domain::{
    McpReadinessReasonCode, McpServerCheckEvidence, McpServerReadinessState, ToolPermissionLevel,
    ToolSpec,
};
use zen_agent_ports::ToolRegistryConflict;

use super::snapshot::{
    McpResourceReadOutcomeSnapshot, McpRuntimeDiagnosticsSnapshot, McpServerDiagnosticsSnapshot,
    McpToolInvokeOutcomeSnapshot,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpCatalogDiagnosticsInput {
    pub server_id: String,
    pub transport: Option<String>,
    pub endpoint_summary: Option<String>,
    pub network_egress_posture: Option<String>,
    pub tls_policy: Option<String>,
    pub resource_count: u32,
    pub trust_state: Option<String>,
    pub read_only: bool,
    pub catalog_state: String,
    pub connection_state: String,
    pub degraded_reason: Option<String>,
    pub degraded_reason_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpRuntimeDiagnosticsInput {
    pub registered_tools: Vec<ToolSpec>,
    pub conflicts: Vec<ToolRegistryConflict>,
    pub catalog_sources: Vec<McpCatalogDiagnosticsInput>,
    pub latest_server_checks: Vec<McpServerCheckEvidence>,
    pub latest_resource_read: Option<McpResourceReadOutcomeSnapshot>,
    pub latest_tool_invoke: Option<McpToolInvokeOutcomeSnapshot>,
}

pub fn build_mcp_tool_invoke_outcome_from_tool_output(
    tool_name: &str,
    output_json: &str,
) -> Option<McpToolInvokeOutcomeSnapshot> {
    let (server_id, raw_tool_name) = parse_mcp_tool_name(tool_name)?;
    let value = serde_json::from_str::<serde_json::Value>(output_json).ok()?;
    if value
        .get("contract_kind")
        .and_then(|value| value.as_str())?
        != "mcp_tool_output"
    {
        return None;
    }
    let normalized_tool_name = value
        .get("normalized_tool_name")
        .and_then(|value| value.as_str())
        .unwrap_or(tool_name);
    if normalized_tool_name != tool_name {
        return None;
    }
    let original_bytes = value
        .get("original_bytes")
        .and_then(|value| value.as_u64())
        .unwrap_or(output_json.len() as u64) as u32;
    let returned_bytes = value
        .get("returned_bytes")
        .and_then(|value| value.as_u64())
        .unwrap_or(output_json.len() as u64) as u32;
    let truncated = value
        .get("truncated")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    Some(McpToolInvokeOutcomeSnapshot {
        server_id,
        transport: value
            .get("transport")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
        normalized_tool_name: tool_name.to_owned(),
        raw_tool_name: value
            .get("raw_tool_name")
            .and_then(|value| value.as_str())
            .map(ToOwned::to_owned)
            .unwrap_or(raw_tool_name),
        outcome: "SUCCEEDED".to_owned(),
        original_bytes,
        returned_bytes,
        truncated,
        reason_code: McpReadinessReasonCode::ToolInvokeSucceeded
            .as_str()
            .to_owned(),
        truncation_reason_code: truncated
            .then(|| McpReadinessReasonCode::OutputTruncated.as_str().to_owned()),
    })
}

pub fn build_mcp_runtime_diagnostics_snapshot(
    registered_tools: &[ToolSpec],
    conflicts: &[ToolRegistryConflict],
) -> Option<McpRuntimeDiagnosticsSnapshot> {
    build_mcp_runtime_diagnostics_snapshot_from_input(McpRuntimeDiagnosticsInput {
        registered_tools: registered_tools.to_vec(),
        conflicts: conflicts.to_vec(),
        ..McpRuntimeDiagnosticsInput::default()
    })
}

pub fn build_mcp_runtime_diagnostics_snapshot_from_input(
    input: McpRuntimeDiagnosticsInput,
) -> Option<McpRuntimeDiagnosticsSnapshot> {
    let mut server_tool_counts = BTreeMap::<String, u32>::new();
    let mut read_only_by_server = BTreeMap::<String, bool>::new();
    for tool in input
        .registered_tools
        .iter()
        .filter(|tool| tool.name.starts_with("mcp."))
    {
        if let Some(server_id) = parse_mcp_server_id(&tool.name) {
            *server_tool_counts.entry(server_id.clone()).or_default() += 1;
            let read_only = tool.permission_level == ToolPermissionLevel::Read;
            read_only_by_server
                .entry(server_id)
                .and_modify(|all_read_only| *all_read_only = *all_read_only && read_only)
                .or_insert(read_only);
        }
    }

    let mcp_conflicts = input
        .conflicts
        .iter()
        .filter(|conflict| conflict.tool_name.starts_with("mcp."))
        .collect::<Vec<_>>();
    if server_tool_counts.is_empty()
        && mcp_conflicts.is_empty()
        && input.catalog_sources.is_empty()
        && input.latest_server_checks.is_empty()
    {
        return None;
    }

    let mut conflict_owners = BTreeMap::<String, BTreeSet<String>>::new();
    for conflict in &mcp_conflicts {
        if let Some(server_id) = parse_mcp_server_id(&conflict.tool_name) {
            let owners = conflict_owners.entry(server_id).or_default();
            for source_name in &conflict.source_names {
                owners.insert(source_name.clone());
            }
        }
    }

    let catalog_by_server = input
        .catalog_sources
        .into_iter()
        .map(|catalog| (catalog.server_id.clone(), catalog))
        .collect::<BTreeMap<_, _>>();
    let latest_check_by_server = input
        .latest_server_checks
        .into_iter()
        .map(|check| (check.server_id.clone(), check))
        .collect::<BTreeMap<_, _>>();
    let server_ids = server_tool_counts
        .keys()
        .chain(conflict_owners.keys())
        .chain(catalog_by_server.keys())
        .chain(latest_check_by_server.keys())
        .cloned()
        .collect::<BTreeSet<_>>();

    let servers = server_ids
        .into_iter()
        .map(|server_id| {
            let catalog = catalog_by_server.get(&server_id);
            let latest_check = latest_check_by_server.get(&server_id);
            let owners = conflict_owners
                .get(&server_id)
                .map(|owners| owners.iter().cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            let has_conflict = !owners.is_empty();
            let degraded_reason = catalog.and_then(|catalog| catalog.degraded_reason.clone());
            let degraded_reason_code = catalog
                .and_then(|catalog| catalog.degraded_reason_code.clone())
                .or_else(|| {
                    degraded_reason.as_ref().map(|_| {
                        McpReadinessReasonCode::RuntimeConnectionDegraded
                            .as_str()
                            .to_owned()
                    })
                });
            let reason_code = if has_conflict {
                Some(McpReadinessReasonCode::CatalogConflict.as_str().to_owned())
            } else if let Some(latest_check) = latest_check {
                Some(latest_check.reason_code.clone())
            } else {
                degraded_reason_code
            };
            let catalog_state = if has_conflict {
                McpServerReadinessState::Conflicted.as_str().to_owned()
            } else if let Some(latest_check) = latest_check {
                latest_check.runtime_state.clone()
            } else {
                catalog
                    .map(|catalog| catalog.catalog_state.clone())
                    .unwrap_or_else(|| McpServerReadinessState::CatalogVisible.as_str().to_owned())
            };
            let connection_state = if has_conflict {
                McpServerReadinessState::Conflicted.as_str().to_owned()
            } else if let Some(latest_check) = latest_check {
                latest_check.runtime_state.clone()
            } else {
                catalog
                    .map(|catalog| catalog.connection_state.clone())
                    .unwrap_or_else(|| McpServerReadinessState::CatalogVisible.as_str().to_owned())
            };

            McpServerDiagnosticsSnapshot {
                server_id: server_id.clone(),
                transport: latest_check
                    .map(|check| check.transport.clone())
                    .filter(|value| !value.is_empty())
                    .or_else(|| catalog.and_then(|catalog| catalog.transport.clone())),
                endpoint_summary: latest_check
                    .and_then(|check| check.endpoint_summary.clone())
                    .or_else(|| catalog.and_then(|catalog| catalog.endpoint_summary.clone())),
                network_egress_posture: latest_check
                    .map(|check| check.network_egress_posture.clone())
                    .filter(|value| !value.is_empty())
                    .or_else(|| catalog.and_then(|catalog| catalog.network_egress_posture.clone())),
                tls_policy: latest_check
                    .map(|check| check.tls_policy.clone())
                    .filter(|value| !value.is_empty())
                    .or_else(|| catalog.and_then(|catalog| catalog.tls_policy.clone())),
                connection_state,
                catalog_state,
                trust_state: catalog.and_then(|catalog| catalog.trust_state.clone()),
                read_only: catalog.map(|catalog| catalog.read_only).unwrap_or_else(|| {
                    read_only_by_server.get(&server_id).copied().unwrap_or(true)
                }),
                tool_count: server_tool_counts.get(&server_id).copied().unwrap_or(0),
                resource_count: catalog.map(|catalog| catalog.resource_count).unwrap_or(0),
                conflict_owners: owners,
                reason_code,
                degraded_reason,
                latest_check_reason_code: latest_check.map(|check| check.reason_code.clone()),
                latest_check_message: latest_check.map(|check| check.message.clone()),
                latest_check_checked_at: latest_check.map(|check| check.checked_at.clone()),
                latest_check_transport: latest_check
                    .map(|check| check.transport.clone())
                    .filter(|value| !value.is_empty()),
                latest_check_network_egress_posture: latest_check
                    .map(|check| check.network_egress_posture.clone())
                    .filter(|value| !value.is_empty()),
                latest_check_tls_policy: latest_check
                    .map(|check| check.tls_policy.clone())
                    .filter(|value| !value.is_empty()),
                latest_runtime_kind: latest_check
                    .and_then(|check| check.runtime_resolution.as_ref())
                    .map(|runtime| runtime.runtime_kind.as_str().to_owned()),
                latest_runtime_source: latest_check
                    .and_then(|check| check.runtime_resolution.as_ref())
                    .map(|runtime| runtime.source.as_str().to_owned()),
                latest_runtime_state: latest_check
                    .and_then(|check| check.runtime_resolution.as_ref())
                    .map(|runtime| runtime.state.as_str().to_owned()),
                latest_runtime_version: latest_check
                    .and_then(|check| check.runtime_resolution.as_ref())
                    .and_then(|runtime| runtime.resolved_version.clone()),
                latest_runtime_path_label: latest_check
                    .and_then(|check| check.runtime_resolution.as_ref())
                    .and_then(|runtime| runtime.path_label.clone()),
                latest_runtime_reason_code: latest_check
                    .and_then(|check| check.runtime_resolution.as_ref())
                    .map(|runtime| runtime.reason_code.as_str().to_owned()),
            }
        })
        .collect::<Vec<_>>();
    let degraded_connection_count = servers
        .iter()
        .filter(|server| {
            server.reason_code.as_deref()
                == Some(McpReadinessReasonCode::RuntimeConnectionDegraded.as_str())
        })
        .count() as u32;
    let active_connection_count = servers
        .iter()
        .filter(|server| {
            server.reason_code.is_none()
                && matches!(
                    server.connection_state.as_str(),
                    "ready" | "catalog_visible" | "configured"
                )
        })
        .count() as u32;

    Some(McpRuntimeDiagnosticsSnapshot {
        configured_server_count: servers.len() as u32,
        active_connection_count,
        degraded_connection_count,
        conflict_count: mcp_conflicts.len() as u32,
        servers,
        latest_resource_read: input.latest_resource_read,
        latest_tool_invoke: input.latest_tool_invoke,
    })
}

fn parse_mcp_server_id(tool_name: &str) -> Option<String> {
    parse_mcp_tool_name(tool_name).map(|(server_id, _)| server_id)
}

fn parse_mcp_tool_name(tool_name: &str) -> Option<(String, String)> {
    let rest = tool_name.strip_prefix("mcp.")?;
    let (server_id, _) = rest.split_once('.')?;
    if server_id.is_empty() {
        None
    } else {
        Some((server_id.to_owned(), rest[server_id.len() + 1..].to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use zen_agent_domain::{
        McpServerCheckEvidence, ToolBackend, ToolInputSchema, ToolPermissionLevel, ToolSpec,
    };
    use zen_agent_ports::ToolRegistryConflict;

    use super::{
        build_mcp_runtime_diagnostics_snapshot, build_mcp_runtime_diagnostics_snapshot_from_input,
        build_mcp_tool_invoke_outcome_from_tool_output, McpCatalogDiagnosticsInput,
        McpRuntimeDiagnosticsInput,
    };

    fn tool(name: &str) -> ToolSpec {
        ToolSpec::native(name, "Search docs", ToolInputSchema::object(vec![]))
    }

    fn http_check_evidence() -> McpServerCheckEvidence {
        McpServerCheckEvidence {
            evidence_id: "evidence-1".to_owned(),
            workspace_id: "workspace".to_owned(),
            server_id: "docs_http".to_owned(),
            config_digest: "digest".to_owned(),
            runtime_state: "ready".to_owned(),
            reason_code: "mcp.operator.check.succeeded".to_owned(),
            message: "HTTP MCP check succeeded".to_owned(),
            credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
            trust_state: Some("trusted".to_owned()),
            startup_result: "initialized".to_owned(),
            timeout_ms: 5000,
            tool_count: 1,
            resource_count: 0,
            degraded_resource_count: 0,
            degraded_tool_count: 0,
            transport: "http".to_owned(),
            endpoint_summary: Some("https://mcp.example.test/rpc".to_owned()),
            network_egress_posture: "policy_allowed".to_owned(),
            tls_policy: "required".to_owned(),
            response_byte_bound: 65536,
            transport_error_category: None,
            redaction_marker: "redacted".to_owned(),
            runtime_resolution: None,
            checked_at: "2026-05-26T00:00:00Z".to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn mcp_diagnostics_counts_visible_mcp_servers_and_tools() {
        let tool = tool("mcp.docs.search_docs").with_backend(ToolBackend::McpStdio);

        let snapshot = build_mcp_runtime_diagnostics_snapshot(&[tool], &[]).expect("mcp snapshot");

        assert_eq!(snapshot.configured_server_count, 1);
        assert_eq!(snapshot.active_connection_count, 1);
        assert_eq!(snapshot.servers[0].server_id, "docs");
        assert_eq!(snapshot.servers[0].tool_count, 1);
    }

    #[test]
    fn mcp_diagnostics_reports_conflicted_server_with_owners() {
        let tool = tool("mcp.docs.search_docs").with_backend(ToolBackend::McpStdio);
        let conflict = ToolRegistryConflict {
            tool_name: "mcp.docs.search_docs".to_owned(),
            source_names: vec!["mcp:docs".to_owned(), "mcp:docs-shadow".to_owned()],
            reason: "duplicate tool name across registry sources".to_owned(),
        };

        let snapshot =
            build_mcp_runtime_diagnostics_snapshot(&[tool], &[conflict]).expect("mcp diagnostics");

        assert_eq!(snapshot.conflict_count, 1);
        assert_eq!(snapshot.servers[0].server_id, "docs");
        assert_eq!(snapshot.servers[0].catalog_state, "conflicted");
        assert_eq!(snapshot.servers[0].connection_state, "conflicted");
        assert_eq!(
            snapshot.servers[0].reason_code.as_deref(),
            Some("mcp.catalog.conflict")
        );
        assert_eq!(
            snapshot.servers[0].conflict_owners,
            vec!["mcp:docs".to_owned(), "mcp:docs-shadow".to_owned()]
        );
    }

    #[test]
    fn mcp_diagnostics_includes_catalog_resource_and_read_only_evidence() {
        let tool = tool("mcp.docs.search_docs")
            .with_backend(ToolBackend::McpStdio)
            .with_permission_level(ToolPermissionLevel::Read);
        let input = McpRuntimeDiagnosticsInput {
            registered_tools: vec![tool],
            conflicts: vec![],
            catalog_sources: vec![McpCatalogDiagnosticsInput {
                server_id: "docs".to_owned(),
                transport: None,
                endpoint_summary: None,
                network_egress_posture: None,
                tls_policy: None,
                resource_count: 2,
                trust_state: Some("trusted".to_owned()),
                read_only: true,
                catalog_state: "catalog_visible".to_owned(),
                connection_state: "ready".to_owned(),
                degraded_reason: None,
                degraded_reason_code: None,
            }],
            latest_server_checks: vec![],
            latest_resource_read: None,
            latest_tool_invoke: None,
        };

        let snapshot =
            build_mcp_runtime_diagnostics_snapshot_from_input(input).expect("mcp diagnostics");

        assert_eq!(snapshot.servers[0].resource_count, 2);
        assert_eq!(snapshot.servers[0].trust_state.as_deref(), Some("trusted"));
        assert!(snapshot.servers[0].read_only);
        assert_eq!(snapshot.servers[0].catalog_state, "catalog_visible");
    }

    #[test]
    fn mcp_diagnostics_projects_transport_and_latest_check_network_evidence() {
        let tool = tool("mcp.docs_http.search_docs")
            .with_backend(ToolBackend::Mcp)
            .with_permission_level(ToolPermissionLevel::Read);
        let input = McpRuntimeDiagnosticsInput {
            registered_tools: vec![tool],
            conflicts: vec![],
            catalog_sources: vec![McpCatalogDiagnosticsInput {
                server_id: "docs_http".to_owned(),
                transport: Some("http".to_owned()),
                endpoint_summary: Some("https://mcp.example.test/rpc".to_owned()),
                network_egress_posture: Some("policy_allowed".to_owned()),
                tls_policy: Some("required".to_owned()),
                resource_count: 0,
                trust_state: Some("trusted".to_owned()),
                read_only: true,
                catalog_state: "catalog_visible".to_owned(),
                connection_state: "ready".to_owned(),
                degraded_reason: None,
                degraded_reason_code: None,
            }],
            latest_server_checks: vec![http_check_evidence()],
            latest_resource_read: None,
            latest_tool_invoke: None,
        };

        let snapshot =
            build_mcp_runtime_diagnostics_snapshot_from_input(input).expect("mcp diagnostics");
        let server = &snapshot.servers[0];

        assert_eq!(server.transport.as_deref(), Some("http"));
        assert_eq!(
            server.endpoint_summary.as_deref(),
            Some("https://mcp.example.test/rpc")
        );
        assert_eq!(
            server.network_egress_posture.as_deref(),
            Some("policy_allowed")
        );
        assert_eq!(server.tls_policy.as_deref(), Some("required"));
        assert_eq!(server.latest_check_transport.as_deref(), Some("http"));
        assert_eq!(
            server.latest_check_network_egress_posture.as_deref(),
            Some("policy_allowed")
        );
        assert_eq!(server.latest_check_tls_policy.as_deref(), Some("required"));
    }

    #[test]
    fn mcp_tool_invoke_outcome_extracts_transport_from_tool_output() {
        let output_json = serde_json::json!({
            "contract_kind": "mcp_tool_output",
            "backend": "mcp",
            "transport": "http",
            "server_id": "docs_http",
            "normalized_tool_name": "mcp.docs_http.search_docs",
            "raw_tool_name": "search_docs",
            "original_bytes": 42,
            "returned_bytes": 42,
            "truncated": false,
            "output_json": { "matches": [] }
        })
        .to_string();

        let invoke = build_mcp_tool_invoke_outcome_from_tool_output(
            "mcp.docs_http.search_docs",
            &output_json,
        )
        .expect("invoke outcome");

        assert_eq!(invoke.transport.as_deref(), Some("http"));
    }
}
