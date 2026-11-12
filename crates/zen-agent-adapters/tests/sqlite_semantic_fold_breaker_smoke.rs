use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    LlmCompactionBreakerRecord, SemanticFoldBreakerReason, SemanticFoldBreakerRecord,
    SemanticFoldBreakerState, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{ContextProjectionStorePort, SessionStorePort};

#[tokio::test]
async fn semantic_breaker_round_trips_without_mutating_llm_breaker() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url()).await?;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id(),
            workspace_id: "workspace-a".into(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: time(0),
            updated_at: time(0),
        })
        .await?;
    let llm = LlmCompactionBreakerRecord::new(session_id(), true, time(0));
    store.upsert_llm_compaction_breaker(llm.clone()).await?;
    let semantic = SemanticFoldBreakerRecord {
        workspace_id: "workspace-a".into(),
        route_id: "primary".into(),
        provider_id: "provider-a".into(),
        model_id: "model-a".into(),
        data_processing_policy_id: "policy-a".into(),
        data_processing_policy_revision: 1,
        state: SemanticFoldBreakerState::Open,
        reason: Some(SemanticFoldBreakerReason::Timeout),
        consecutive_failures: 3,
        opened_at: Some(time(3)),
        half_open_probe_started_at: None,
        updated_at: time(3),
    };
    store.upsert_semantic_fold_breaker(semantic.clone()).await?;
    assert_eq!(
        store
            .get_semantic_fold_breaker(
                "workspace-a",
                "primary",
                "provider-a",
                "model-a",
                "policy-a",
                1
            )
            .await?,
        Some(semantic)
    );
    assert!(store
        .get_semantic_fold_breaker(
            "workspace-a",
            "primary",
            "provider-a",
            "model-a",
            "policy-a",
            2
        )
        .await?
        .is_none());
    assert_eq!(
        store.get_llm_compaction_breaker(&session_id()).await?,
        Some(llm)
    );
    Ok(())
}

fn session_id() -> SessionId {
    SessionId(Uuid::from_u128(1))
}
fn time(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + Duration::seconds(seconds)
}
fn temp_sqlite_database_url() -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-semantic-breaker-{}.sqlite3",
        Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
