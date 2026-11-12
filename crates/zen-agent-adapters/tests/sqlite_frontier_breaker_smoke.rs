use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    FrontierStoreAttemptId, FrontierStoreBreakerRecord, FrontierStoreBreakerState,
    FrontierStoreFailureEvidence, FrontierStoreFailureKind, FrontierStoreOperation,
    LlmCompactionBreakerRecord, SessionContextProjectionId, SessionId, SessionLifecycleState,
    SessionRecord,
};
use zen_agent_ports::{ContextProjectionStorePort, SessionStorePort};

#[tokio::test]
async fn frontier_breaker_and_sanitized_failures_persist_without_touching_llm_breaker() -> Result<()>
{
    let db_url = temp_sqlite_database_url("frontier-breaker");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store.create_session(fixed_session()).await?;
    let llm = LlmCompactionBreakerRecord::new(fixed_session_id(), true, fixed_time(1));
    store.upsert_llm_compaction_breaker(llm.clone()).await?;
    let frontier = FrontierStoreBreakerRecord {
        session_id: fixed_session_id(),
        state: FrontierStoreBreakerState::Open,
        reason: Some(FrontierStoreFailureKind::TransactionFailed),
        consecutive_failures: 3,
        opened_at: Some(fixed_time(2)),
        half_open_probe_started_at: None,
        updated_at: fixed_time(2),
    };
    assert_eq!(
        store
            .upsert_frontier_store_breaker(frontier.clone())
            .await?,
        frontier
    );
    let failure = FrontierStoreFailureEvidence {
        attempt_id: FrontierStoreAttemptId(Uuid::from_u128(20)),
        session_id: fixed_session_id(),
        projection_id: Some(SessionContextProjectionId(Uuid::from_u128(21))),
        operation: FrontierStoreOperation::CompareAndAdvance,
        failure_kind: FrontierStoreFailureKind::CommitFailed,
        expected_frontier: Some(4),
        candidate_frontier: Some(8),
        created_at: fixed_time(3),
    };
    assert_eq!(
        store.insert_frontier_store_failure(failure.clone()).await?,
        failure
    );
    assert!(store.insert_frontier_store_failure(failure).await.is_err());
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_frontier_store_breaker(&fixed_session_id())
            .await?,
        Some(frontier)
    );
    assert_eq!(
        reopened
            .get_llm_compaction_breaker(&fixed_session_id())
            .await?,
        Some(llm)
    );
    Ok(())
}

fn fixed_session() -> SessionRecord {
    SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: fixed_session_id(),
        workspace_id: "workspace-m3".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: fixed_time(0),
        updated_at: fixed_time(0),
    }
}
fn fixed_session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
fn fixed_time(value: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(value)
}
fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
