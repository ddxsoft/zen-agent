use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{ExecutableSourceLifecycleEvidence, WorkspaceId};
use zen_agent_ports::{ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort};

#[tokio::test]
async fn sqlite_executable_lifecycle_store_round_trips_latest_and_bounded_list() -> Result<()> {
    let db_url = temp_sqlite_database_url("executable-lifecycle");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace = WorkspaceId("bootstrap".to_owned());

    store
        .record_executable_source_lifecycle_evidence(evidence(
            "ev-1",
            "disable",
            "2026-05-25T00:00:01Z",
        ))
        .await?;
    store
        .record_executable_source_lifecycle_evidence(evidence(
            "ev-2",
            "recover",
            "2026-05-25T00:00:02Z",
        ))
        .await?;

    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let latest = reopened
        .latest_executable_source_lifecycle_evidence(
            &workspace,
            "plugin.local",
            "plugin.local.echo",
        )
        .await?
        .expect("latest lifecycle evidence");
    assert_eq!(latest.evidence_id, "ev-2");
    assert_eq!(latest.credential_refs, vec!["ECHO_TOKEN"]);

    let listed = reopened
        .list_executable_source_lifecycle_evidence(ExecutableSourceLifecycleQuery {
            workspace_id: workspace,
            source_kind: Some("plugin.local".to_owned()),
            source_id: Some("plugin.local.echo".to_owned()),
            limit: 1,
        })
        .await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].evidence_id, "ev-2");

    let rendered = serde_json::to_string(&listed)?;
    assert!(rendered.contains("ECHO_TOKEN"));
    assert!(!rendered.contains("ECHO_TOKEN_VALUE"));
    Ok(())
}

fn evidence(
    evidence_id: &str,
    action: &str,
    recorded_at: &str,
) -> ExecutableSourceLifecycleEvidence {
    ExecutableSourceLifecycleEvidence {
        evidence_id: evidence_id.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        source_kind: "plugin.local".to_owned(),
        source_id: "plugin.local.echo".to_owned(),
        tool_names: vec!["plugin.echo.run".to_owned()],
        action: action.to_owned(),
        previous_state: "disabled".to_owned(),
        next_state: "catalog_visible".to_owned(),
        reason_code: "executable_source.lifecycle.operator_enabled".to_owned(),
        reason: "operator changed lifecycle state".to_owned(),
        operator_intent_id: Some(format!("intent-{evidence_id}")),
        trust_state: Some("trusted".to_owned()),
        credential_refs: vec!["ECHO_TOKEN".to_owned()],
        manifest_digest: "sha256:manifest".to_owned(),
        tool_metadata_digest: "sha256:tool".to_owned(),
        rollback_posture: "evidence_only".to_owned(),
        next_action: None,
        recorded_at: recorded_at.to_owned(),
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
