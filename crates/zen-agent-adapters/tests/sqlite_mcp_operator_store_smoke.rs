use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{McpServerCheckEvidence, McpServerEnabledOverride, WorkspaceId};
use zen_agent_ports::McpOperatorStorePort;

#[tokio::test]
async fn sqlite_mcp_operator_store_round_trips_override_and_latest_check() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-operator");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace = WorkspaceId("bootstrap".to_owned());

    assert!(store
        .get_mcp_server_enabled_override(&workspace, "docs")
        .await?
        .is_none());

    store
        .set_mcp_server_enabled_override(McpServerEnabledOverride {
            workspace_id: workspace.0.clone(),
            server_id: "docs".to_owned(),
            enabled: false,
            disabled_reason: Some("operator disabled".to_owned()),
            updated_at: "2026-05-25T00:00:00Z".to_owned(),
        })
        .await?;
    store
        .record_mcp_server_check_evidence(check_evidence("check-1", "2026-05-25T00:00:01Z"))
        .await?;
    store
        .record_mcp_server_check_evidence(check_evidence("check-2", "2026-05-25T00:00:02Z"))
        .await?;

    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let override_record = reopened
        .get_mcp_server_enabled_override(&workspace, "docs")
        .await?
        .expect("override");
    assert!(!override_record.enabled);
    assert_eq!(
        override_record.disabled_reason.as_deref(),
        Some("operator disabled")
    );

    let latest = reopened
        .latest_mcp_server_check_evidence(&workspace, "docs")
        .await?
        .expect("latest check");
    assert_eq!(latest.evidence_id, "check-2");
    assert_eq!(latest.credential_refs, vec!["DOCS_TOKEN"]);
    assert_eq!(latest.transport, "http");
    assert_eq!(
        latest.endpoint_summary.as_deref(),
        Some("https://mcp.example.test")
    );
    assert_eq!(latest.network_egress_posture, "allowed");
    assert_eq!(latest.tls_policy, "required");
    assert_eq!(latest.response_byte_bound, 65536);
    assert_eq!(latest.transport_error_category, None);

    let rendered = serde_json::to_string(&latest)?;
    assert!(rendered.contains("DOCS_TOKEN"));
    assert!(!rendered.contains("DOCS_TOKEN_VALUE"));
    Ok(())
}

fn check_evidence(evidence_id: &str, checked_at: &str) -> McpServerCheckEvidence {
    McpServerCheckEvidence {
        evidence_id: evidence_id.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: "sha256:config".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "check succeeded".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: Some("trusted".to_owned()),
        startup_result: "started".to_owned(),
        timeout_ms: 1000,
        tool_count: 1,
        resource_count: 2,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "http".to_owned(),
        endpoint_summary: Some("https://mcp.example.test".to_owned()),
        network_egress_posture: "allowed".to_owned(),
        tls_policy: "required".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: None,
        redaction_marker: "[redacted:mcp.docs]".to_owned(),
        runtime_resolution: None,
        checked_at: checked_at.to_owned(),
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
