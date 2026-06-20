use anyhow::Result;

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let path = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

#[tokio::test]
async fn mcp_resource_read_returns_bounded_audit_snapshot() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-resource-read")?)
        .build_fake_mcp_runtime_compat()
        .await?;

    let snapshot = service
        .read_mcp_resource_for_test(zen_agent_app::ReadMcpResourceRequest {
            server_id: "docs".to_owned(),
            resource_uri: "mcp://docs/file:///README.md".to_owned(),
            allowed_uri_prefixes: vec!["mcp://docs/file:///".to_owned()],
            max_result_bytes: 64,
        })
        .await?;

    assert_eq!(snapshot.server_id, "docs");
    assert_eq!(
        snapshot.normalized_resource_uri,
        "mcp://docs/file:///README.md"
    );
    assert_eq!(snapshot.outcome, "SUCCEEDED");
    assert!(snapshot.returned_bytes <= 64 || snapshot.truncated);
    assert_eq!(snapshot.reason_code, "mcp.resource.read_succeeded");
    assert_eq!(
        snapshot.truncation_reason_code.as_deref(),
        if snapshot.truncated {
            Some("mcp.output.truncated")
        } else {
            None
        }
    );
    assert!(snapshot
        .audit_json
        .contains("\"contract_kind\":\"mcp_resource_read\""));
    assert!(snapshot
        .audit_json
        .contains("\"reason_code\":\"mcp.resource.read_succeeded\""));
    assert!(!snapshot.audit_json.contains("DOCS_TOKEN_VALUE"));
    Ok(())
}

#[tokio::test]
async fn mcp_resource_read_rejects_disallowed_prefix_without_calling_client() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-resource-prefix")?)
        .build_fake_mcp_runtime_compat()
        .await?;

    let err = service
        .read_mcp_resource_for_test(zen_agent_app::ReadMcpResourceRequest {
            server_id: "docs".to_owned(),
            resource_uri: "mcp://docs/file:///secret.env".to_owned(),
            allowed_uri_prefixes: vec!["mcp://docs/file:///public/".to_owned()],
            max_result_bytes: 64,
        })
        .await
        .expect_err("prefix should be rejected");

    assert!(err
        .to_string()
        .contains("MCP resource URI is outside allowed prefixes"));
    assert!(err.to_string().contains("mcp.resource.prefix_blocked"));
    Ok(())
}
