use std::collections::{BTreeMap, BTreeSet};

use zen_agent_domain::ToolSpec;
use zen_agent_ports::ToolRegistryConflict;

use crate::mcp::diagnostics::{
    build_mcp_runtime_diagnostics_snapshot, build_mcp_runtime_diagnostics_snapshot_from_input,
    McpRuntimeDiagnosticsInput,
};
use crate::task::{
    snapshot::{
        ToolDiagnosticsEntrySnapshot, ToolDiagnosticsSnapshot, ToolRegistryConflictSnapshot,
    },
    workflow::visible_tools::{VisibleToolDecision, VisibleToolResolution, VISIBLE},
};

#[cfg(test)]
pub(crate) fn build_tool_diagnostics_snapshot(
    registered_tools: Vec<ToolSpec>,
    visible_resolution: VisibleToolResolution,
    conflicts: Vec<ToolRegistryConflict>,
) -> ToolDiagnosticsSnapshot {
    build_tool_diagnostics_snapshot_with_mcp_evidence(
        registered_tools,
        visible_resolution,
        conflicts,
        McpRuntimeDiagnosticsInput::default(),
    )
}

pub(crate) fn build_tool_diagnostics_snapshot_with_mcp_evidence(
    registered_tools: Vec<ToolSpec>,
    visible_resolution: VisibleToolResolution,
    conflicts: Vec<ToolRegistryConflict>,
    mut mcp_evidence: McpRuntimeDiagnosticsInput,
) -> ToolDiagnosticsSnapshot {
    let decisions = visible_resolution
        .decisions
        .into_iter()
        .map(|decision| (decision.tool_name.clone(), decision))
        .collect::<BTreeMap<_, _>>();
    let visible_names = visible_resolution
        .visible_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let toolsets = registered_tools
        .iter()
        .map(|tool| tool.toolset.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    mcp_evidence.registered_tools = registered_tools.clone();
    mcp_evidence.conflicts = conflicts.clone();
    let mcp_runtime = build_mcp_runtime_diagnostics_snapshot_from_input(mcp_evidence)
        .or_else(|| build_mcp_runtime_diagnostics_snapshot(&registered_tools, &conflicts));

    let tools = registered_tools
        .into_iter()
        .map(|tool| {
            let tool_name = tool.name.clone();
            let decision =
                decisions
                    .get(&tool_name)
                    .cloned()
                    .unwrap_or_else(|| VisibleToolDecision {
                        tool_name: tool_name.clone(),
                        reason_code: VISIBLE.to_owned(),
                        reason: "tool is model-visible".to_owned(),
                    });
            ToolDiagnosticsEntrySnapshot {
                name: tool_name.clone(),
                description: tool.description,
                source: tool.source.as_str().to_owned(),
                category: tool.category.as_str().to_owned(),
                scope: tool.scope.as_str().to_owned(),
                permission_level: tool.permission_level.as_str().to_owned(),
                toolset: tool.toolset,
                required_sandbox_capabilities: tool.required_sandbox_capabilities,
                requires_approval_hint: tool.requires_approval_hint,
                availability: tool.availability.as_str().to_owned(),
                is_high_frequency: tool.is_high_frequency,
                max_result_bytes: tool.max_result_bytes.map(|value| value as u32),
                default_compaction_rule: tool.default_compaction_rule,
                concurrency_safe: tool.concurrency_safe,
                model_visible: visible_names.contains(&tool_name),
                visibility_reason_code: decision.reason_code,
                visibility_reason: decision.reason,
            }
        })
        .collect::<Vec<_>>();
    let conflict_snapshots = conflicts
        .into_iter()
        .map(|conflict| ToolRegistryConflictSnapshot {
            tool_name: conflict.tool_name,
            source_names: conflict.source_names,
            reason: conflict.reason,
        })
        .collect::<Vec<_>>();

    ToolDiagnosticsSnapshot {
        registered_tool_count: tools.len() as u32,
        visible_tool_count: visible_names.len() as u32,
        conflict_count: conflict_snapshots.len() as u32,
        toolsets,
        tools,
        conflicts: conflict_snapshots,
        mcp_runtime,
    }
}

#[cfg(test)]
mod tests {
    use zen_agent_domain::{
        ToolCategory, ToolInputSchema, ToolPermissionLevel, ToolScope, ToolSpec,
    };
    use zen_agent_ports::ToolRegistryConflict;

    use crate::task::workflow::visible_tools::{
        resolve_visible_tools, VisibleToolResolverContext, FILTERED_SCOPE, VISIBLE,
    };

    use super::build_tool_diagnostics_snapshot;

    fn tool(name: &str) -> ToolSpec {
        ToolSpec::native(
            name,
            "Test tool",
            ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
        )
    }

    #[test]
    fn tool_diagnostics_projects_registered_visible_and_filtered_tools() {
        let registered = vec![
            tool("native.echo").with_toolset("core"),
            tool("native.internal").with_scope(ToolScope::InternalOnly),
        ];
        let resolution =
            resolve_visible_tools(registered.clone(), VisibleToolResolverContext::default());

        let snapshot = build_tool_diagnostics_snapshot(registered, resolution, Vec::new());

        assert_eq!(snapshot.registered_tool_count, 2);
        assert_eq!(snapshot.visible_tool_count, 1);
        assert_eq!(snapshot.conflict_count, 0);
        assert_eq!(snapshot.mcp_runtime, None);
        assert_eq!(snapshot.toolsets, vec!["core"]);
        assert_eq!(snapshot.tools[0].name, "native.echo");
        assert_eq!(snapshot.tools[0].visibility_reason_code, VISIBLE);
        assert!(snapshot.tools[0].model_visible);
        assert_eq!(snapshot.tools[1].name, "native.internal");
        assert_eq!(snapshot.tools[1].visibility_reason_code, FILTERED_SCOPE);
        assert!(!snapshot.tools[1].model_visible);
    }

    #[test]
    fn tool_diagnostics_projects_metadata_and_conflicts() {
        let registered = vec![tool("native.fs.read")
            .with_category(ToolCategory::Filesystem)
            .with_permission_level(ToolPermissionLevel::Read)
            .with_toolset("filesystem")
            .with_required_sandbox_capabilities(vec!["workspace_read".to_owned()])
            .with_requires_approval_hint(false)];
        let resolution = resolve_visible_tools(
            registered.clone(),
            VisibleToolResolverContext {
                sandbox_capabilities: vec!["workspace_read".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );
        let conflicts = vec![ToolRegistryConflict {
            tool_name: "native.echo".to_owned(),
            source_names: vec!["static_native".to_owned(), "legacy".to_owned()],
            reason: "duplicate tool name".to_owned(),
        }];

        let snapshot = build_tool_diagnostics_snapshot(registered, resolution, conflicts);

        assert_eq!(snapshot.conflict_count, 1);
        assert_eq!(snapshot.conflicts[0].tool_name, "native.echo");
        let fs = &snapshot.tools[0];
        assert_eq!(fs.category, "filesystem");
        assert_eq!(fs.permission_level, "read");
        assert_eq!(fs.toolset, "filesystem");
        assert_eq!(fs.required_sandbox_capabilities, vec!["workspace_read"]);
        assert_eq!(fs.source, "static_builtin");
        assert_eq!(fs.availability, "available");
    }

    #[test]
    fn tool_diagnostics_projects_mcp_runtime_summary() {
        let registered = vec![
            tool("mcp.docs.search_docs").with_backend(zen_agent_domain::ToolBackend::McpStdio)
        ];
        let resolution = resolve_visible_tools(
            registered.clone(),
            VisibleToolResolverContext {
                sandbox_capabilities: vec!["mcp_stdio".to_owned()],
                ..VisibleToolResolverContext::default()
            },
        );

        let snapshot = build_tool_diagnostics_snapshot(registered, resolution, Vec::new());

        let mcp = snapshot.mcp_runtime.expect("mcp diagnostics");
        assert_eq!(mcp.configured_server_count, 1);
        assert_eq!(mcp.active_connection_count, 1);
        assert_eq!(mcp.servers[0].server_id, "docs");
        assert_eq!(mcp.servers[0].tool_count, 1);
    }
}
