use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{ContextGuardState, SessionId, SessionLifecycleState, SessionRecord};
use zen_agent_ports::{ContextGuardStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_context_guard_store_persists_state_and_bridge_fields() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("context-guard-store")).await?;
    let session_id = SessionId(Uuid::from_u128(0x301));
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "workspace-guard-store".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let state = ContextGuardState {
        session_id: session_id.clone(),
        compaction_disabled: true,
        consecutive_compaction_failures: 3,
        last_utilization_pct: Some(94),
        last_failure_reason: Some("consecutive_failures".to_owned()),
        updated_at: now,
    };

    store.upsert_context_guard_state(state.clone()).await?;
    let loaded = store
        .get_context_guard_state(&session_id)
        .await?
        .expect("guard state");

    assert_eq!(loaded, state);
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
