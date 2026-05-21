use anyhow::Result;
use zen_agent_adapters::{normalize_mcp_catalog, McpCatalogInput};
use zen_agent_ports::{McpResourceDescriptor, McpToolDescriptor};

#[test]
fn mcp_catalog_normalizer_maps_read_only_tools_to_tool_specs() -> Result<()> {
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        tools: vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({
                "type": "object",
                "required": ["query"]
            })
            .to_string(),
            read_only: true,
        }],
        resources: vec![McpResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        }],
    })?;

    assert_eq!(source.source.source_name, "mcp:docs");
    assert_eq!(source.source.tools.len(), 1);
    let tool = &source.source.tools[0];
    assert_eq!(tool.name, "mcp.docs.search_docs");
    assert_eq!(tool.source.as_str(), "mcp");
    assert_eq!(tool.backend.as_str(), "mcp_stdio");
    assert_eq!(tool.category.as_str(), "integration");
    assert_eq!(tool.permission_level.as_str(), "read");
    assert_eq!(tool.toolset, "mcp:docs");
    assert_eq!(tool.required_sandbox_capabilities, vec!["mcp_stdio"]);
    assert_eq!(tool.max_result_bytes, Some(64 * 1024));
    assert_eq!(tool.default_compaction_rule, "mcp_tool_result_summary");
    assert_eq!(
        source.resources[0].normalized_uri,
        "mcp://docs/file:///README.md"
    );
    Ok(())
}

#[test]
fn mcp_catalog_normalizer_hides_non_read_only_tools() -> Result<()> {
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        tools: vec![McpToolDescriptor {
            name: "write_docs".to_owned(),
            description: "Write docs".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: false,
        }],
        resources: Vec::new(),
    })?;

    assert_eq!(source.source.tools[0].availability.as_str(), "disabled");
    assert_eq!(source.source.tools[0].scope.as_str(), "internal_only");
    assert_eq!(source.source.tools[0].permission_level.as_str(), "dangerous");
    Ok(())
}
