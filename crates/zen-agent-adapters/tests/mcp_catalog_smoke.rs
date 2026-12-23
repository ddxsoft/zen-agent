use anyhow::Result;
use zen_agent_adapters::{normalize_mcp_catalog, McpCatalogInput};
use zen_agent_ports::{McpResourceDescriptor, McpToolDescriptor};

#[test]
fn mcp_catalog_preserves_complete_json_schema_and_rejects_invalid_schema() -> Result<()> {
    let schema = serde_json::json!({
        "type":"object", "required":["limit", "filters"],
        "properties": {
            "limit":{"type":"integer","minimum":1},
            "filters":{"type":"object","properties":{"tags":{"type":"array","items":{"enum":["a","b"]}}}},
            "verbose":{"type":"boolean","default":false}
        }, "additionalProperties":true
    });
    let input = |schema_json: String| McpCatalogInput {
        server_id: "docs".into(),
        display_name: "Docs".into(),
        transport: "http".into(),
        enabled: true,
        connection_state: "ready".into(),
        trust_state: Some("trusted".into()),
        credential_refs: vec![],
        resources: vec![],
        tools: vec![McpToolDescriptor {
            name: "search".into(),
            description: "Search".into(),
            input_schema_json: schema_json,
            read_only: true,
            read_only_hint: None,
        }],
    };
    let catalog = normalize_mcp_catalog(input(schema.to_string()))?;
    assert_eq!(
        serde_json::to_value(&catalog.source.tools[0].input_schema)?["raw_json_schema"],
        schema
    );
    assert!(normalize_mcp_catalog(input("invalid".into())).is_err());
    assert_eq!(
        normalize_mcp_catalog(input("invalid".repeat(4096)))
            .unwrap_err()
            .to_string(),
        "mcp.schema.too_large"
    );
    assert!(normalize_mcp_catalog(input(
        serde_json::json!({"type":"object","description":"x".repeat(16*1024)}).to_string()
    ))
    .is_err());
    Ok(())
}

fn read_only_tool(name: &str) -> McpToolDescriptor {
    McpToolDescriptor {
        name: name.to_owned(),
        description: "Search docs".to_owned(),
        input_schema_json: serde_json::json!({
            "type": "object",
            "required": ["query"]
        })
        .to_string(),
        read_only: true,
        read_only_hint: None,
    }
}

#[test]
fn mcp_catalog_normalizer_maps_read_only_tools_to_tool_specs() -> Result<()> {
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: None,
        credential_refs: Vec::new(),
        tools: vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({
                "type": "object",
                "required": ["query"]
            })
            .to_string(),
            read_only: true,
            read_only_hint: None,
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
fn mcp_catalog_normalizer_preserves_http_transport_metadata() -> Result<()> {
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs_http".to_owned(),
        display_name: "Docs HTTP".to_owned(),
        transport: "http".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: Some("trusted".to_owned()),
        credential_refs: vec!["env:DOCS_TOKEN".to_owned()],
        tools: vec![read_only_tool("search_docs")],
        resources: Vec::new(),
    })?;

    let tool = &source.source.tools[0];
    assert_eq!(tool.name, "mcp.docs_http.search_docs");
    assert_eq!(tool.backend.as_str(), "mcp");
    assert_eq!(tool.required_sandbox_capabilities, vec!["mcp_http"]);
    assert_eq!(tool.scope.as_str(), "model_visible");
    assert_eq!(tool.availability.as_str(), "available");
    Ok(())
}

#[test]
fn mcp_catalog_normalizer_hides_trust_blocked_http_tools() -> Result<()> {
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs_http".to_owned(),
        display_name: "Docs HTTP".to_owned(),
        transport: "http".to_owned(),
        enabled: true,
        connection_state: "trust_blocked".to_owned(),
        trust_state: Some("blocked".to_owned()),
        credential_refs: Vec::new(),
        tools: vec![read_only_tool("search_docs")],
        resources: Vec::new(),
    })?;

    assert_eq!(source.source.tools[0].availability.as_str(), "disabled");
    assert_eq!(source.source.tools[0].scope.as_str(), "internal_only");
    Ok(())
}

#[test]
fn mcp_catalog_normalizer_hides_non_read_only_tools() -> Result<()> {
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "docs".to_owned(),
        display_name: "Docs".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: None,
        credential_refs: Vec::new(),
        tools: vec![McpToolDescriptor {
            name: "write_docs".to_owned(),
            description: "Write docs".to_owned(),
            input_schema_json: "{}".to_owned(),
            read_only: false,
            read_only_hint: None,
        }],
        resources: Vec::new(),
    })?;

    assert_eq!(source.source.tools[0].availability.as_str(), "disabled");
    assert_eq!(source.source.tools[0].scope.as_str(), "internal_only");
    assert_eq!(
        source.source.tools[0].permission_level.as_str(),
        "write"
    );
    assert_eq!(
        source.source.tools[0].risk_class,
        Some(zen_agent_domain::ToolRiskClass::WriteWorkspace)
    );
    assert!(source.source.tools[0].requires_approval_hint);
    assert!(!source.source.tools[0].concurrency_safe);
    Ok(())
}
