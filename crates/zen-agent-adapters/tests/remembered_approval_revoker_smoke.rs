use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_adapters::{SqliteLegacyApprovalHistory, SqliteRuntimeStateStore};
use zen_agent_domain::RememberedApprovalDecision;
use zen_agent_ports::{ApprovalRequestStorePort, LegacyApprovalHistoryReader, RememberedApprovalRevokerPort};

fn decision(id: &str) -> RememberedApprovalDecision {
    RememberedApprovalDecision {
        remembered_approval_id: id.to_owned(),
        profile_id: "local".to_owned(),
        pattern_key: "native.shell.run:git_read".to_owned(),
        decision: "APPROVED".to_owned(),
        note: "fixture".to_owned(),
        created_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[tokio::test]
async fn legacy_history_revoker_is_epoch_aware_and_row_scoped() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    let url = format!("sqlite://{}", path.display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store.remember_approval_decision(decision("remembered-1")).await?;
    let history = SqliteLegacyApprovalHistory::from_store(&store);
    assert!(
        history
            .revoke_remembered_approval_decision("local", "remembered-1")
            .await?
    );
    assert!(history
        .list_remembered_approval_decisions("local")
        .await?
        .is_empty());

    store.remember_approval_decision(decision("remembered-2")).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TABLE approval_authority_metadata_v1(singleton INTEGER PRIMARY KEY)")
        .execute(&pool)
        .await?;
    let history = SqliteLegacyApprovalHistory::from_store(&store);
    assert!(
        !history
            .revoke_remembered_approval_decision("local", "remembered-2")
            .await?
    );
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM remembered_approval_decisions WHERE profile_id='local' AND remembered_approval_id='remembered-2'")
            .fetch_one(&pool)
            .await?;
    assert_eq!(rows, 1);
    Ok(())
}
