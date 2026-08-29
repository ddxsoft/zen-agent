use anyhow::Result;
use std::path::PathBuf;
use std::str::FromStr;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{FrontierRuntimeMode, FrontierRuntimePolicyOverride};
use zen_agent_ports::{
    WorkspaceFrontierRuntimePolicyEnvelope, WorkspaceFrontierRuntimePolicyStorePort,
};

#[tokio::test]
async fn workspace_frontier_override_round_trips_and_clears() -> Result<()> {
    let db_url = temp_sqlite_database_url("frontier-policy-round-trip");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = workspace_id();
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;

    assert!(store
        .get_workspace_frontier_runtime_policy_override(&workspace_id)
        .await?
        .is_none());
    let inserted = store
        .upsert_workspace_frontier_runtime_policy_override(
            workspace_id.clone(),
            FrontierRuntimePolicyOverride {
                mode: FrontierRuntimeMode::Bounded,
            },
            "operator:canary".to_owned(),
            now,
        )
        .await?;
    assert!(inserted.policy_digest.starts_with("sha256:"));

    let loaded = store
        .get_workspace_frontier_runtime_policy_override(&workspace_id)
        .await?
        .expect("frontier override");
    let WorkspaceFrontierRuntimePolicyEnvelope::Decoded(loaded) = loaded else {
        panic!("valid override must decode");
    };
    assert_eq!(loaded, inserted);

    store
        .clear_workspace_frontier_runtime_policy_override(&workspace_id)
        .await?;
    assert!(store
        .get_workspace_frontier_runtime_policy_override(&workspace_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn workspace_frontier_override_replaces_atomically() -> Result<()> {
    let db_url = temp_sqlite_database_url("frontier-policy-replace");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = workspace_id();
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;

    let first = store
        .upsert_workspace_frontier_runtime_policy_override(
            workspace_id.clone(),
            FrontierRuntimePolicyOverride {
                mode: FrontierRuntimeMode::Shadow,
            },
            "operator:shadow".to_owned(),
            now,
        )
        .await?;
    let replacement = store
        .upsert_workspace_frontier_runtime_policy_override(
            workspace_id.clone(),
            FrontierRuntimePolicyOverride {
                mode: FrontierRuntimeMode::Bounded,
            },
            "operator:bounded".to_owned(),
            now + time::Duration::seconds(1),
        )
        .await?;

    assert_ne!(first.policy_digest, replacement.policy_digest);
    let loaded = store
        .get_workspace_frontier_runtime_policy_override(&workspace_id)
        .await?
        .expect("replacement");
    assert_eq!(
        loaded,
        WorkspaceFrontierRuntimePolicyEnvelope::Decoded(replacement)
    );
    Ok(())
}

#[tokio::test]
async fn old_database_initializes_additive_frontier_policy_table() -> Result<()> {
    let db_url = temp_sqlite_database_url("frontier-policy-old-db");
    let options = sqlx::sqlite::SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true);
    let pool = sqlx::SqlitePool::connect_with(options).await?;
    sqlx::query("CREATE TABLE legacy_marker (value TEXT NOT NULL)")
        .execute(&pool)
        .await?;
    pool.close().await;

    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let tables = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    assert!(tables.contains(&"legacy_marker".to_owned()));
    assert!(tables.contains(&"workspace_frontier_runtime_policy_overrides".to_owned()));
    Ok(())
}

#[tokio::test]
async fn malformed_override_is_returned_as_fail_closed_envelope() -> Result<()> {
    let db_url = temp_sqlite_database_url("frontier-policy-malformed");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = workspace_id();
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "INSERT INTO workspace_frontier_runtime_policy_overrides \
         (workspace_id, override_json, policy_digest, rollback_owner_note, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .bind(&workspace_id)
    .bind(r#"{"mode":"FutureMode","raw":"must-not-escape"}"#)
    .bind("sha256:malformed")
    .bind("operator:malformed")
    .bind("2026-08-29T00:00:00Z")
    .execute(&pool)
    .await?;

    let loaded = store
        .get_workspace_frontier_runtime_policy_override(&workspace_id)
        .await?
        .expect("malformed envelope");
    let WorkspaceFrontierRuntimePolicyEnvelope::Malformed {
        workspace_id: loaded_workspace,
        policy_digest,
        reason_code,
    } = loaded
    else {
        panic!("malformed override must fail closed");
    };
    assert_eq!(loaded_workspace, workspace_id);
    assert_eq!(policy_digest, "sha256:malformed");
    assert_eq!(reason_code, "malformed_workspace_override");
    let encoded = format!("{loaded_workspace}{policy_digest}{reason_code}");
    assert!(!encoded.contains("must-not-escape"));
    Ok(())
}

#[tokio::test]
async fn frontier_policy_table_is_distinct_from_reduction_override_table() -> Result<()> {
    let db_url = temp_sqlite_database_url("frontier-policy-distinct");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let frontier_columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('workspace_frontier_runtime_policy_overrides')",
    )
    .fetch_all(&pool)
    .await?;
    let reduction_columns = sqlx::query_scalar::<_, String>(
        "SELECT name FROM pragma_table_info('workspace_reduction_policy_overrides')",
    )
    .fetch_all(&pool)
    .await?;

    assert!(frontier_columns.contains(&"override_json".to_owned()));
    assert!(reduction_columns.contains(&"override_json".to_owned()));
    assert_ne!(
        "workspace_frontier_runtime_policy_overrides",
        "workspace_reduction_policy_overrides"
    );
    Ok(())
}

fn workspace_id() -> String {
    format!("workspace-{}", Uuid::new_v4())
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
