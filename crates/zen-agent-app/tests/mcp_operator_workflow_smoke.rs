use zen_agent_app::build_sqlite_backed_app_service_with_mcp_operator_for_test;

#[tokio::test]
async fn mcp_operator_lists_toggles_and_checks_server_without_eager_startup() -> anyhow::Result<()>
{
    let service = build_sqlite_backed_app_service_with_mcp_operator_for_test(
        std::env::temp_dir().join(format!("zen-agent-mcp-operator-{}", uuid::Uuid::new_v4())),
    )
    .await?;

    let servers = service.list_mcp_servers_for_operator().await?;
    let docs = servers
        .iter()
        .find(|server| server.server_id == "docs")
        .expect("docs server");
    assert!(docs.enabled);
    assert_eq!(docs.runtime_state, "enabled");
    assert_eq!(docs.reason_code, "mcp.operator.config.ready");
    assert_eq!(docs.credential_refs, vec!["DOCS_TOKEN".to_owned()]);
    assert!(docs.latest_check.is_none());
    assert!(servers.iter().any(|server| {
        server.server_id == "broken.json" && server.reason_code == "mcp.operator.config.invalid"
    }));

    let disabled = service
        .disable_mcp_server_for_operator("docs", Some("operator maintenance".to_owned()))
        .await?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.runtime_state, "disabled");
    assert_eq!(disabled.next_action.as_deref(), Some("enable"));

    let enabled = service.enable_mcp_server_for_operator("docs").await?;
    assert!(enabled.enabled);
    assert_eq!(enabled.next_action.as_deref(), Some("check"));

    let evidence = service.check_mcp_server_for_operator("docs").await?;
    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.tool_count, 1);
    assert_eq!(evidence.resource_count, 1);
    assert_eq!(evidence.redaction_marker, "credential_refs_only");
    assert!(evidence.config_digest.starts_with("sha256:"));

    let inspected = service.inspect_mcp_server_for_operator("docs").await?;
    assert_eq!(
        inspected
            .latest_check
            .as_ref()
            .map(|check| check.evidence_id.as_str()),
        Some(evidence.evidence_id.as_str())
    );
    assert_eq!(inspected.runtime_state, "ready");

    Ok(())
}
