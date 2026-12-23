use anyhow::Result;
use sqlx::Row;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    McpCatalogSanitizedResourceDescriptor, McpCatalogSanitizedToolDescriptor, McpCatalogSnapshot,
    McpCatalogSnapshotQuery, McpServerCheckEvidence, McpServerEnabledOverride, WorkspaceId,
};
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

#[tokio::test]
async fn catalog_snapshot_round_trips_for_exact_key() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-catalog-snapshot");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-a"))
        .await?
        .is_none());

    let snapshot = sample_catalog_snapshot("sha256:config-a", "sha256:policy-a");
    store.replace_catalog_snapshot(snapshot.clone()).await?;

    let current = store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-a"))
        .await?
        .expect("current snapshot");
    assert_eq!(current, snapshot);
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_returns_none_for_changed_config_or_policy_key() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-catalog-stale");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-a",
            "sha256:policy-a",
        ))
        .await?;

    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-b", "sha256:policy-a"))
        .await?
        .is_none());
    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-b"))
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_replacement_supersedes_older_workspace_server_rows() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-catalog-replace");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-a",
            "sha256:policy-a",
        ))
        .await?;
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-b",
            "sha256:policy-b",
        ))
        .await?;

    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-a"))
        .await?
        .is_none());
    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-b", "sha256:policy-b"))
        .await?
        .is_some());
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_serialized_rows_do_not_contain_secret_values() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-catalog-secret");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-a",
            "sha256:policy-a",
        ))
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let row = sqlx::query(
        "SELECT tools_json, resources_json FROM mcp_catalog_snapshots WHERE workspace_id = ?1 AND server_id = ?2",
    )
    .bind("bootstrap")
    .bind("docs")
    .fetch_one(&pool)
    .await?;
    let tools_json: String = row.get("tools_json");
    let resources_json: String = row.get("resources_json");
    let combined = format!("{tools_json}{resources_json}");
    assert!(combined.contains("search_docs"));
    assert!(!combined.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_store_rejects_secret_bearing_descriptors() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-catalog-secret-rejected");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut snapshot = sample_catalog_snapshot("sha256:config-a", "sha256:policy-a");
    snapshot.tools[0].description = "token sk-live-secret-must-not-persist".to_owned();

    let error = store
        .replace_catalog_snapshot(snapshot)
        .await
        .expect_err("secret-bearing catalog descriptor must be rejected");

    assert!(error.to_string().contains("secret-like"));
    Ok(())
}

#[tokio::test]
async fn existing_sqlite_database_preserves_data_when_snapshot_schema_is_applied() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-catalog-schema-upgrade");
    let legacy_pool = sqlx::SqlitePool::connect(&format!("{db_url}?mode=rwc")).await?;
    sqlx::query("CREATE TABLE legacy_marker (value TEXT NOT NULL)")
        .execute(&legacy_pool)
        .await?;
    sqlx::query("INSERT INTO legacy_marker (value) VALUES ('preserved')")
        .execute(&legacy_pool)
        .await?;
    legacy_pool.close().await;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-a",
            "sha256:policy-a",
        ))
        .await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let marker: String = sqlx::query("SELECT value FROM legacy_marker")
        .fetch_one(&pool)
        .await?
        .get("value");
    assert_eq!(marker, "preserved");
    let snapshots: i64 = sqlx::query("SELECT COUNT(*) AS count FROM mcp_catalog_snapshots")
        .fetch_one(&pool)
        .await?
        .get("count");
    assert_eq!(snapshots, 1);
    Ok(())
}

fn catalog_query(config_digest: &str, policy_revision: &str) -> McpCatalogSnapshotQuery {
    McpCatalogSnapshotQuery {
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: config_digest.to_owned(),
        policy_revision: policy_revision.to_owned(),
    }
}

fn sample_catalog_snapshot(config_digest: &str, policy_revision: &str) -> McpCatalogSnapshot {
    McpCatalogSnapshot {
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: config_digest.to_owned(),
        policy_revision: policy_revision.to_owned(),
        tools: vec![McpCatalogSanitizedToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: r#"{"type":"object","required":["query"]}"#.to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: vec![McpCatalogSanitizedResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        }],
        tool_count: 1,
        resource_count: 1,
        degraded_tool_count: 0,
        degraded_resource_count: 0,
        captured_at: "2026-06-23T00:00:00Z".to_owned(),
    }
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
        ..Default::default()
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
