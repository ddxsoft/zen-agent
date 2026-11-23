use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteRuntimeStateStore};
use zen_agent_domain::*;
use zen_agent_ports::{SessionStorePort, TeamIdentityStorePort, WorkspaceStorePort};

#[tokio::test]
async fn ownership_gate_reports_rows_without_repairing_them() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let configured = temp.path().join("state.db");
    let ttl = ApprovalTtlPolicy::new(600, 28800, 86400)?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl).await?;
    let actual = migrate_approval_authority_v0200(&configured)
        .await?
        .database_path;
    let user = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "A".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let workspace = Workspace {
        workspace_id: WorkspaceId(Uuid::new_v4().to_string()),
        owner_id: user.user_id,
        project_id: None,
        name: "default".into(),
        container_image: String::new(),
        is_default: true,
        archived: false,
    };
    store.create_workspace(&workspace).await?;
    let now = OffsetDateTime::now_utc();
    let session = SessionRecord {
        owner_id: user.user_id,
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: workspace.workspace_id.0.clone(),
        authorization_root: temp.path().to_path_buf(),
        working_directory: temp.path().to_path_buf(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    store.create_session(session.clone()).await?;
    let good = SqliteRuntimeStateStore::inspect_team_open_gate(&configured).await?;
    assert!(good.data_ready());
    good.require_ready()?;
    assert_eq!(good.database_path, actual);
    let raw =
        sqlx::SqlitePool::connect(&format!("sqlite://{}", actual.display()).replace('\\', "/"))
            .await?;
    for owner in [
        Some(Uuid::new_v4().to_string()),
        Some(Uuid::nil().to_string()),
    ] {
        sqlx::query("UPDATE sessions SET owner_id=? WHERE session_id=?")
            .bind(&owner)
            .bind(session.session_id.0.to_string())
            .execute(&raw)
            .await?;
        let report = SqliteRuntimeStateStore::inspect_team_open_gate(&configured).await?;
        assert!(!report.data_ready());
        assert!(report
            .require_ready()
            .unwrap_err()
            .to_string()
            .contains("team.migration_required"));
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.row_id == session.session_id.0.to_string()));
        assert_eq!(
            report.issues,
            SqliteRuntimeStateStore::inspect_team_open_gate(&configured)
                .await?
                .issues
        );
        let persisted: Option<String> =
            sqlx::query_scalar("SELECT owner_id FROM sessions WHERE session_id=?")
                .bind(session.session_id.0.to_string())
                .fetch_one(&raw)
                .await?;
        assert_eq!(persisted, owner);
    }
    sqlx::query("UPDATE sessions SET owner_id=? WHERE session_id=?")
        .bind(user.user_id.0.to_string())
        .bind(session.session_id.0.to_string())
        .execute(&raw)
        .await?;
    store.set_user_enabled(&user.user_id, false).await?;
    let report = SqliteRuntimeStateStore::inspect_team_open_gate(&configured).await?;
    assert!(
        report.data_ready(),
        "disabled owners retain valid ownership: {:?}",
        report.issues
    );
    store.set_user_enabled(&user.user_id, true).await?;
    sqlx::query("DROP INDEX uq_team_default_workspace")
        .execute(&raw)
        .await?;
    let mut duplicate = workspace.clone();
    duplicate.workspace_id = WorkspaceId(Uuid::new_v4().to_string());
    store.create_workspace(&duplicate).await?;
    let report = SqliteRuntimeStateStore::inspect_team_open_gate(&configured).await?;
    assert!(report
        .issues
        .iter()
        .any(|i| i.reason == "workspace.default_not_unique"));
    sqlx::query("DELETE FROM team_workspaces WHERE workspace_id=?")
        .bind(duplicate.workspace_id.0)
        .execute(&raw)
        .await?;
    // A deliberately minimal old ledger proves inspection does not run schema migration
    // or mark legacy active authorizations STALE on the operator's behalf.
    let old = temp.path().join("old.db");
    let old_raw = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&old)
            .create_if_missing(true),
    )
    .await?;
    sqlx::raw_sql("CREATE TABLE sessions(session_id TEXT,workspace_id TEXT,owner_id TEXT); CREATE TABLE team_users(user_id TEXT,enabled INTEGER); CREATE TABLE team_workspaces(workspace_id TEXT,owner_id TEXT,project_id TEXT,is_default INTEGER,archived INTEGER); CREATE TABLE scoped_approval_requests_v1(request_id TEXT,lifecycle_state TEXT); INSERT INTO sessions VALUES('old-unowned','',NULL); INSERT INTO scoped_approval_requests_v1 VALUES('old-pending','PENDING'),('old-approved','APPROVED'),('history','CONSUMED');").execute(&old_raw).await?;
    let report = SqliteRuntimeStateStore::inspect_team_open_gate(&old).await?;
    assert!(report
        .issues
        .iter()
        .any(|i| i.row_id == "old-unowned" && i.reason == "session.owner_missing"));
    assert_eq!(
        report
            .issues
            .iter()
            .filter(|i| i.reason == "approval.identity_missing")
            .count(),
        2
    );
    let states: Vec<String> = sqlx::query_scalar(
        "SELECT lifecycle_state FROM scoped_approval_requests_v1 ORDER BY request_id",
    )
    .fetch_all(&old_raw)
    .await?;
    assert_eq!(states, vec!["CONSUMED", "APPROVED", "PENDING"]);
    sqlx::query("ALTER TABLE sessions DROP COLUMN owner_id")
        .execute(&old_raw)
        .await?;
    let missing_column = SqliteRuntimeStateStore::inspect_team_open_gate(&old).await?;
    assert_eq!(missing_column.issues, report.issues);

    assert!(SqliteRuntimeStateStore::inspect_team_open_gate(&configured)
        .await?
        .data_ready());
    let missing = temp.path().join("missing.db");
    assert!(SqliteRuntimeStateStore::inspect_team_open_gate(&missing)
        .await
        .is_err());
    assert!(!missing.exists());
    Ok(())
}
