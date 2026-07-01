use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::ContextReductionPolicyOverride;
use zen_agent_ports::WorkspaceReductionPolicyStorePort;

#[tokio::test]
async fn workspace_override_round_trip_replace_and_clear() -> Result<()> {
    let db_url = temp_sqlite_database_url("workspace-reduction-policy");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = format!("workspace-{}", Uuid::new_v4());
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;

    assert!(store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .is_none());

    let first = ContextReductionPolicyOverride {
        new_reduction_stages_enabled: Some(true),
        microcompact_enabled: Some(true),
        deterministic_autocompact_enabled: Some(false),
        compaction_trigger_percent: Some(60),
        hard_limit_percent: Some(90),
        max_consecutive_compaction_failures: Some(3),
        ..Default::default()
    };
    store
        .upsert_workspace_reduction_policy_override(
            workspace_id.clone(),
            first.clone(),
            "operator:test".to_owned(),
            now,
        )
        .await?;

    let loaded = store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .expect("override");
    assert_eq!(loaded.override_policy, first);
    assert_eq!(loaded.workspace_id, workspace_id);
    assert_eq!(loaded.rollback_owner_note, "operator:test");
    assert!(loaded.policy_digest.starts_with("sha256:"));

    let replacement = ContextReductionPolicyOverride {
        deterministic_autocompact_enabled: Some(true),
        ..first
    };
    store
        .upsert_workspace_reduction_policy_override(
            workspace_id.clone(),
            replacement.clone(),
            "operator:replace".to_owned(),
            now + time::Duration::seconds(1),
        )
        .await?;
    let replaced = store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .expect("replacement");
    assert_eq!(replaced.override_policy, replacement);
    assert_eq!(replaced.rollback_owner_note, "operator:replace");
    assert_ne!(loaded.policy_digest, replaced.policy_digest);

    store
        .clear_workspace_reduction_policy_override(&workspace_id)
        .await?;
    assert!(store
        .get_workspace_reduction_policy_override(&workspace_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn workspace_override_schema_excludes_llm_stage_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("workspace-reduction-policy-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('workspace_reduction_policy_overrides')",
    )
    .fetch_all(&pool)
    .await?;

    assert!(columns.contains(&"workspace_id".to_owned()));
    assert!(columns.contains(&"override_json".to_owned()));
    assert!(columns.contains(&"policy_digest".to_owned()));
    assert!(!columns
        .iter()
        .any(|name| name.contains("llm") || name.contains("summarizer") || name.contains("model")));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
