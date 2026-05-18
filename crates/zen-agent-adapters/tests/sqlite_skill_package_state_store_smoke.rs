use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{SkillPackageRuntimeState, SkillPackageStateRecord, WorkspaceId};
use zen_agent_ports::SkillPackageStateStorePort;

#[tokio::test]
async fn sqlite_skill_package_state_store_round_trips_disabled_state() -> Result<()> {
    let db_url = temp_sqlite_database_url("skill-package-state");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace = WorkspaceId("workspace-a".to_owned());

    assert!(store
        .get_skill_package_state(&workspace, "skill-a")
        .await?
        .is_none());

    store
        .upsert_skill_package_state(SkillPackageStateRecord {
            workspace_id: workspace.clone(),
            skill_name: "skill-b".to_owned(),
            runtime_state: SkillPackageRuntimeState::Enabled,
            disabled_reason: None,
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .upsert_skill_package_state(SkillPackageStateRecord {
            workspace_id: workspace.clone(),
            skill_name: "skill-a".to_owned(),
            runtime_state: SkillPackageRuntimeState::Disabled,
            disabled_reason: Some("operator disabled".to_owned()),
            updated_at: OffsetDateTime::now_utc(),
        })
        .await?;

    let state = store
        .get_skill_package_state(&workspace, "skill-a")
        .await?
        .expect("disabled state");
    assert_eq!(state.runtime_state, SkillPackageRuntimeState::Disabled);
    assert_eq!(state.disabled_reason.as_deref(), Some("operator disabled"));
    assert_eq!(
        store.list_disabled_skill_names(&workspace).await?,
        vec!["skill-a".to_owned()]
    );

    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened.list_disabled_skill_names(&workspace).await?,
        vec!["skill-a".to_owned()]
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
