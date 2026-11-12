use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    GatewaySessionBindingRecord, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{GatewayBindingStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_gateway_binding_persists_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("gateway-binding");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = persist_session(&first).await?;
    first
        .upsert_binding(GatewaySessionBindingRecord::test_binding(
            "gateway.loopback",
            "thread-1",
            session.session_id.0.to_string(),
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let binding = reopened
        .get_binding("gateway.loopback", "thread-1")
        .await?
        .expect("binding should exist");

    assert_eq!(binding.session_id, session.session_id.0.to_string());
    Ok(())
}

async fn persist_session(store: &SqliteRuntimeStateStore) -> Result<SessionRecord> {
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
