use anyhow::Result;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    OrgRole, ProjectId, ProjectRole, TeamProject, TeamUser, UserId, Workspace, WorkspaceId,
};
use zen_agent_ports::{TeamIdentityStorePort, WorkspaceStorePort};

#[tokio::test]
async fn external_identity_mapping_is_unique_and_resolvable() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("team-identity")).await?;
    let a = team_user("A");
    let b = team_user("B");
    store.create_user(&a).await?;
    store.create_user(&b).await?;

    store.link_identity(&a.user_id, "feishu", "ou_same").await?;
    let resolved = store.find_user_by_identity("feishu", "ou_same").await?;
    assert_eq!(resolved.map(|user| user.user_id), Some(a.user_id));

    assert!(
        store.link_identity(&b.user_id, "feishu", "ou_same").await.is_err(),
        "同一外部身份不能映射到第二个用户"
    );
    Ok(())
}

#[tokio::test]
async fn default_workspace_is_unique_per_owner() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("team-workspace")).await?;
    let owner = team_user("A");
    store.create_user(&owner).await?;

    let first = default_workspace(&owner.user_id);
    store.create_workspace(&first).await?;
    assert_eq!(
        store
            .default_workspace_for(&owner.user_id)
            .await?
            .map(|workspace| workspace.workspace_id),
        Some(first.workspace_id.clone())
    );

    let second = default_workspace(&owner.user_id);
    assert!(
        store.create_workspace(&second).await.is_err(),
        "同一 owner 不能有第二个默认 Workspace"
    );
    Ok(())
}

#[tokio::test]
async fn project_membership_round_trips_by_target_project() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("team-project")).await?;
    let owner = team_user("A");
    store.create_user(&owner).await?;
    let project = TeamProject {
        project_id: ProjectId(Uuid::new_v4()),
        name: "project-a".to_owned(),
        enabled: true,
    };
    store.create_project(&project).await?;

    assert_eq!(
        store.project_role(&project.project_id, &owner.user_id).await?,
        None
    );
    store
        .set_project_member(&project.project_id, &owner.user_id, ProjectRole::Maintainer)
        .await?;
    assert_eq!(
        store.project_role(&project.project_id, &owner.user_id).await?,
        Some(ProjectRole::Maintainer)
    );
    store
        .remove_project_member(&project.project_id, &owner.user_id)
        .await?;
    assert_eq!(
        store.project_role(&project.project_id, &owner.user_id).await?,
        None
    );
    Ok(())
}

#[tokio::test]
async fn team_schema_startup_is_reentrant_and_keeps_data() -> Result<()> {
    let url = temp_sqlite_database_url("team-reentrant");
    let user = team_user("A");
    {
        let first = SqliteRuntimeStateStore::connect(&url).await?;
        first.create_user(&user).await?;
    }
    let second = SqliteRuntimeStateStore::connect(&url).await?;
    assert_eq!(
        second.get_user(&user.user_id).await?.map(|stored| stored.display_name),
        Some("A".to_owned())
    );
    Ok(())
}

fn team_user(display_name: &str) -> TeamUser {
    TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: display_name.to_owned(),
        org_role: OrgRole::Member,
        enabled: true,
    }
}

fn default_workspace(owner: &UserId) -> Workspace {
    Workspace {
        workspace_id: WorkspaceId(Uuid::new_v4().to_string()),
        owner_id: *owner,
        project_id: None,
        name: "默认工作区".to_owned(),
        container_image: String::new(),
        is_default: true,
        archived: false,
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
