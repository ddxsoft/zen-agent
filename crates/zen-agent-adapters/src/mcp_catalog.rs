use anyhow::{ensure, Result};
use zen_agent_domain::{
    McpServerId, ToolAvailability, ToolBackend, ToolCategory, ToolInputSchema, ToolPermissionLevel,
    ToolRiskClass, ToolScope, ToolSource, ToolSpec,
};
use zen_agent_ports::{McpResourceDescriptor, McpToolDescriptor};

use crate::ToolRegistrySource;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCatalogInput {
    pub server_id: String,
    pub display_name: String,
    pub transport: String,
    pub enabled: bool,
    pub connection_state: String,
    pub trust_state: Option<String>,
    pub credential_refs: Vec<String>,
    pub tools: Vec<McpToolDescriptor>,
    pub resources: Vec<McpResourceDescriptor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedMcpResource {
    pub server_id: String,
    pub raw_uri: String,
    pub normalized_uri: String,
    pub name: String,
    pub content_type: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NormalizedMcpCatalog {
    pub source: ToolRegistrySource,
    pub resources: Vec<NormalizedMcpResource>,
}

pub fn normalize_mcp_catalog(input: McpCatalogInput) -> Result<NormalizedMcpCatalog> {
    let server_id = McpServerId::new(input.server_id.clone())?;
    let available = input.enabled
        && matches!(input.connection_state.as_str(), "ready" | "catalog_visible")
        && input
            .trust_state
            .as_deref()
            .map(|state| state == "trusted")
            .unwrap_or(true);
    let sandbox_capability = mcp_sandbox_capability(&input.transport);
    let tools = input
        .tools
        .into_iter()
        .map(|descriptor| {
            normalize_tool(
                &server_id,
                descriptor,
                available,
                sandbox_capability.clone(),
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let resources = input
        .resources
        .into_iter()
        .map(|resource| {
            Ok(NormalizedMcpResource {
                server_id: server_id.as_str().to_owned(),
                normalized_uri: server_id.normalized_resource_uri(&resource.uri)?,
                raw_uri: resource.uri,
                name: resource.name,
                content_type: resource.content_type,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(NormalizedMcpCatalog {
        source: ToolRegistrySource {
            source_name: server_id.source_name(),
            tools,
        },
        resources,
    })
}

fn normalize_tool(
    server_id: &McpServerId,
    descriptor: McpToolDescriptor,
    server_available: bool,
    sandbox_capability: String,
) -> Result<ToolSpec> {
    ensure!(
        descriptor.input_schema_json.len() <= 16 * 1024,
        "mcp.schema.too_large"
    );
    let read_only_visible = server_available && descriptor.read_only;
    let (risk_class, permission_level) = if sandbox_capability == "mcp_stdio" {
        if descriptor.read_only {
            (ToolRiskClass::ExecuteProcess, ToolPermissionLevel::Read)
        } else {
            (ToolRiskClass::WriteWorkspace, ToolPermissionLevel::Write)
        }
    } else {
        (
            ToolRiskClass::ExternalMutation,
            if descriptor.read_only {
                ToolPermissionLevel::Read
            } else {
                ToolPermissionLevel::Dangerous
            },
        )
    };
    let mut spec = ToolSpec::native(
        server_id.normalized_tool_name(&descriptor.name)?,
        descriptor.description,
        ToolInputSchema::from_json_schema(serde_json::from_str(&descriptor.input_schema_json)?)?,
    )
    .with_backend(
        if sandbox_capability == "mcp_stdio" {
            ToolBackend::McpStdio
        } else {
            ToolBackend::Mcp
        },
    )
    .with_risk_class(risk_class)
    .with_category(ToolCategory::Integration)
    .with_permission_level(permission_level)
    .with_toolset(server_id.source_name())
    .with_required_sandbox_capabilities(vec![sandbox_capability])
    .with_requires_approval_hint(true)
    .with_max_result_bytes(Some(64 * 1024))
    .with_default_compaction_rule("mcp_tool_result_summary")
    .with_concurrency_safe(false);
    spec.source = ToolSource::Mcp;
    if read_only_visible {
        spec = spec.with_scope(ToolScope::ModelVisible);
    } else {
        spec = spec
            .with_scope(ToolScope::InternalOnly)
            .with_availability(ToolAvailability::Disabled);
    }
    Ok(spec)
}

fn mcp_sandbox_capability(transport: &str) -> String {
    match transport {
        "http" => "mcp_http",
        "sse" => "mcp_sse",
        _ => "mcp_stdio",
    }
    .to_owned()
}
