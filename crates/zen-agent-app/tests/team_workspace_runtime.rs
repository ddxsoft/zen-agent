use anyhow::Result;
use std::sync::Arc;
use tempfile::TempDir;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::workspace::WorkspaceService;
use zen_agent_domain::{ActorContext, ExecutionOrigin, OrgRole, TeamUser, UserId};
use zen_agent_ports::{SessionStorePort, TeamIdentityStorePort, WorkspaceStorePort};

async fn fixture() -> Result<(
    TempDir,
    Arc<SqliteRuntimeStateStore>,
    ActorContext,
    ActorContext,
)> {
    let temp = TempDir::new()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect(
            &format!("sqlite://{}", temp.path().join("state.db").display()).replace('\\', "/"),
        )
        .await?,
    );
    let mut actors = Vec::new();
    for name in ["A", "B"] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    Ok((temp, store, actors.remove(0), actors.remove(0)))
}

#[tokio::test]
async fn concurrent_default_and_unbound_session_are_owned_and_persistent() -> Result<()> {
    let (temp, store, a, _) = fixture().await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let (one, two) = tokio::join!(service.ensure_default(&a), service.ensure_default(&a));
    let workspace = one?;
    assert_eq!(workspace.workspace_id, two?.workspace_id);
    assert_eq!(store.list_workspaces_for(&a.user_id()).await?.len(), 1);
    let session = service.create_session(&a, None, None).await?;
    assert_eq!(session.owner_id, a.user_id());
    assert_eq!(session.workspace_id, workspace.workspace_id.0);
    assert!(session.project_id.is_none());
    assert!(session.repository_binding_id.is_none());
    assert_eq!(store.get_session(&session.session_id).await?, Some(session));
    Ok(())
}

#[tokio::test]
async fn other_owner_workspace_and_host_paths_are_rejected() -> Result<()> {
    let (temp, store, a, b) = fixture().await?;
    let service = WorkspaceService::new(store, temp.path().join("users"))?;
    let other = service.ensure_default(&b).await?;
    assert!(service
        .create_session(&a, Some(&other.workspace_id), None)
        .await
        .is_err());
    let b_session = service.create_session(&b, None, None).await?;
    for path in [
        b_session.authorization_root,
        std::path::PathBuf::from("../.."),
    ] {
        assert!(service.create_session(&a, None, Some(&path)).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn session_ownership_cannot_be_reassigned_and_disabled_users_are_rejected() -> Result<()> {
    let (temp, store, a, b) = fixture().await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let session = service.create_session(&a, None, None).await?;
    let mut changed = session.clone();
    changed.owner_id = b.user_id();
    assert!(store.update_session(changed).await.is_err());
    let mut changed = session.clone();
    changed.workspace_id = "different".into();
    assert!(store.update_session(changed).await.is_err());
    assert_eq!(store.get_session(&session.session_id).await?, Some(session));
    store.set_user_enabled(&a.user_id(), false).await?;
    assert!(service.create_session(&a, None, None).await.is_err());
    Ok(())
}

#[tokio::test]
async fn project_workspace_requires_current_membership_and_keeps_project_snapshot() -> Result<()> {
    use zen_agent_domain::{ProjectId, ProjectRole, TeamProject, Workspace, WorkspaceId};
    let (temp, store, a, _) = fixture().await?;
    let project_id = ProjectId(uuid::Uuid::new_v4());
    store
        .create_project(&TeamProject {
            project_id,
            name: "project".into(),
            enabled: true,
        })
        .await?;
    let workspace = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: a.user_id(),
        project_id: Some(project_id),
        name: "project".into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&workspace).await?;
    let service = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    assert!(service
        .create_session(&a, Some(&workspace.workspace_id), None)
        .await
        .is_err());
    store
        .set_project_member(&project_id, &a.user_id(), ProjectRole::Developer)
        .await?;
    let session = service
        .create_session(&a, Some(&workspace.workspace_id), None)
        .await?;
    assert_eq!(session.project_id, Some(project_id));
    let mut changed = session.clone();
    changed.project_id = None;
    assert!(store.update_session(changed).await.is_err());
    store
        .remove_project_member(&project_id, &a.user_id())
        .await?;
    assert!(service
        .create_session(&a, Some(&workspace.workspace_id), None)
        .await
        .is_err());
    assert_eq!(store.get_session(&session.session_id).await?, Some(session));
    Ok(())
}

#[tokio::test]
async fn legacy_unowned_sessions_require_migration_instead_of_default_owner() -> Result<()> {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;
    let temp = TempDir::new()?;
    let url = format!("sqlite://{}", temp.path().join("legacy.db").display()).replace('\\', "/");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::from_str(&url)?.create_if_missing(true))
        .await?;
    sqlx::query("CREATE TABLE sessions(session_id TEXT PRIMARY KEY,workspace_id TEXT NOT NULL,lifecycle_state TEXT NOT NULL,created_at TEXT NOT NULL,updated_at TEXT NOT NULL,authorization_root TEXT,working_directory TEXT)").execute(&pool).await?;
    sqlx::query("INSERT INTO sessions VALUES(?, 'legacy', 'IDLE', '2026-11-12T00:00:00Z', '2026-11-12T00:00:00Z', '/workspace', '/workspace')").bind(uuid::Uuid::new_v4().to_string()).execute(&pool).await?;
    pool.close().await;
    let error = SqliteRuntimeStateStore::connect(&url).await.unwrap_err();
    assert!(
        error.to_string().contains("team.migration_required"),
        "{error:#}"
    );
    Ok(())
}
