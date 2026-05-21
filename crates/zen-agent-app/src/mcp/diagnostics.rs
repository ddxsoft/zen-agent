use std::collections::BTreeMap;

use zen_agent_domain::ToolSpec;
use zen_agent_ports::ToolRegistryConflict;

use super::snapshot::{McpRuntimeDiagnosticsSnapshot, McpServerDiagnosticsSnapshot};

pub fn build_mcp_runtime_diagnostics_snapshot(
    registered_tools: &[ToolSpec],
    conflicts: &[ToolRegistryConflict],
) -> Option<McpRuntimeDiagnosticsSnapshot> {
    let mut server_tool_counts = BTreeMap::<String, u32>::new();
    for tool in registered_tools
        .iter()
        .filter(|tool| tool.name.starts_with("mcp."))
    {
        if let Some(server_id) = parse_mcp_server_id(&tool.name) {
            *server_tool_counts.entry(server_id).or_default() += 1;
        }
    }
    let mcp_conflicts = conflicts
        .iter()
        .filter(|conflict| conflict.tool_name.starts_with("mcp."))
        .count() as u32;
    if server_tool_counts.is_empty() && mcp_conflicts == 0 {
        return None;
    }

    let servers = server_tool_counts
        .into_iter()
        .map(|(server_id, tool_count)| McpServerDiagnosticsSnapshot {
            server_id,
            connection_state: "catalog_visible".to_owned(),
            tool_count,
            resource_count: 0,
        })
        .collect::<Vec<_>>();

    Some(McpRuntimeDiagnosticsSnapshot {
        configured_server_count: servers.len() as u32,
        active_connection_count: servers.len() as u32,
        degraded_connection_count: 0,
        conflict_count: mcp_conflicts,
        servers,
        latest_resource_read: None,
        latest_tool_invoke: None,
    })
}

fn parse_mcp_server_id(tool_name: &str) -> Option<String> {
    let rest = tool_name.strip_prefix("mcp.")?;
    let (server_id, _) = rest.split_once('.')?;
    if server_id.is_empty() {
        None
    } else {
        Some(server_id.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use zen_agent_domain::{ToolBackend, ToolInputSchema, ToolSpec};

    use super::build_mcp_runtime_diagnostics_snapshot;

    #[test]
    fn mcp_diagnostics_counts_visible_mcp_servers_and_tools() {
        let tool = ToolSpec::native(
            "mcp.docs.search_docs",
            "Search docs",
            ToolInputSchema::object(vec![]),
        )
        .with_backend(ToolBackend::McpStdio);

        let snapshot =
            build_mcp_runtime_diagnostics_snapshot(&[tool], &[]).expect("mcp snapshot");

        assert_eq!(snapshot.configured_server_count, 1);
        assert_eq!(snapshot.active_connection_count, 1);
        assert_eq!(snapshot.servers[0].server_id, "docs");
        assert_eq!(snapshot.servers[0].tool_count, 1);
    }
}
