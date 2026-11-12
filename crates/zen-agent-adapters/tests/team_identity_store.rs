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

#[tokio::test]
async fn local_legacy_ownership_preserves_workspace_scope() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("legacy-scope.db");
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await?;
    sqlx::query("CREATE TABLE sessions(session_id TEXT PRIMARY KEY,workspace_id TEXT,lifecycle_state TEXT,created_at TEXT,updated_at TEXT,authorization_root TEXT,working_directory TEXT)")
        .execute(&pool)
        .await?;
    let kept = Uuid::new_v4();
    let blank = Uuid::new_v4();
    for (id, workspace) in [(kept, "old-workspace"), (blank, "")] {
        sqlx::query("INSERT INTO sessions VALUES(?,?,'IDLE','2026-11-12T00:00:00Z','2026-11-12T00:00:00Z',?,?)")
            .bind(id.to_string()).bind(workspace)
            .bind(temp.path().to_string_lossy().as_ref())
            .bind(temp.path().to_string_lossy().as_ref())
            .execute(&pool).await?;
    }
    assert_eq!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, true).await?,
        2
    );
    let nil = Uuid::nil().to_string();
    // Existing scope must survive: projections and channel bindings are keyed by the old id.
    let preserved: String =
        sqlx::query_scalar("SELECT workspace_id FROM sessions WHERE session_id=?")
            .bind(kept.to_string())
            .fetch_one(&pool)
            .await?;
    assert_eq!(preserved, "old-workspace");
    let filled: String = sqlx::query_scalar("SELECT workspace_id FROM sessions WHERE session_id=?")
        .bind(blank.to_string())
        .fetch_one(&pool)
        .await?;
    assert_eq!(filled, nil);
    let scoped_owner: String =
        sqlx::query_scalar("SELECT owner_id FROM team_workspaces WHERE workspace_id=?")
            .bind("old-workspace")
            .fetch_one(&pool)
            .await?;
    assert_eq!(scoped_owner, nil);
    let defaults: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM team_workspaces WHERE owner_id=? AND is_default=1")
            .bind(&nil)
            .fetch_one(&pool)
            .await?;
    assert_eq!(defaults, 1);
    assert_eq!(
        SqliteRuntimeStateStore::prepare_session_ownership(&path, true).await?,
        0
    );
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn token_last_used_refresh_is_throttled() -> Result<()> {
    use zen_agent_ports::TeamLoginStorePort;
    let url = temp_sqlite_database_url("token-throttle");
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let user = team_user("A");
    store.create_user(&user).await?;
    let hash = "a".repeat(64);
    sqlx::query("INSERT INTO team_api_tokens(token_hash,user_id,label,device_kind,expires_at) VALUES(?,?,'l','cli',?)")
        .bind(&hash).bind(user.user_id.0.to_string()).bind(100_000i64).execute(&pool).await?;
    let stamp = |pool: sqlx::SqlitePool, hash: String| async move {
        sqlx::query_scalar::<_, i64>("SELECT last_used_at FROM team_api_tokens WHERE token_hash=?")
            .bind(hash)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(store.token_user(&hash, 1_000).await?, Some(user.user_id));
    assert_eq!(stamp(pool.clone(), hash.clone()).await, 1_000);
    // Steady traffic inside the refresh window must not write on every request.
    assert_eq!(store.token_user(&hash, 1_010).await?, Some(user.user_id));
    assert_eq!(stamp(pool.clone(), hash.clone()).await, 1_000);
    assert_eq!(store.token_user(&hash, 1_060).await?, Some(user.user_id));
    assert_eq!(stamp(pool.clone(), hash.clone()).await, 1_060);
    // Throttling must never delay revocation.
    store.revoke_token(&hash, 1_061).await?;
    assert_eq!(store.token_user(&hash, 1_062).await?, None);
    pool.close().await;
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
