//! Bounded, currently authorized management reads and owned workspace writes.
use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};
use zen_agent_domain::*;

pub(super) fn valid_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.chars().count() <= 128,
        "team.management.invalid_name"
    );
    Ok(())
}

fn bounds(after: Option<&str>, limit: usize) -> Result<(String, i64)> {
    ensure!((1..=100).contains(&limit), "team.management.invalid_limit");
    let cursor = match after {
        Some(value) => {
            // WorkspaceId also supports retained legacy IDs; bind, never interpolate.
            ensure!(
                !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control),
                "team.management.invalid_cursor"
            );
            value.to_owned()
        }
        None => String::new(),
    };
    Ok((cursor, (limit + 1) as i64))
}

fn page<T>(mut items: Vec<T>, limit: usize, id: impl Fn(&T) -> String) -> TeamPage<T> {
    let has_more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = if has_more { items.last().map(id) } else { None };
    TeamPage { items, next_cursor }
}

pub(super) async fn current_role(
    conn: &mut SqliteConnection,
    actor: &ActorContext,
) -> Result<OrgRole> {
    ensure!(
        actor.user_id() != UserId::local_single_user() && actor.on_behalf_of().is_none(),
        "team.management.forbidden"
    );
    let role: Option<String> =
        sqlx::query_scalar("SELECT org_role FROM team_users WHERE user_id=? AND enabled=1")
            .bind(actor.user_id().0.to_string())
            .fetch_optional(conn)
            .await?;
    OrgRole::from_persistence(&role.ok_or_else(|| anyhow::anyhow!("team.management.forbidden"))?)
}

pub(super) async fn users(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    after: Option<&str>,
    limit: usize,
) -> Result<TeamPage<TeamUserSummary>> {
    let (after, count) = bounds(after, limit)?;
    let mut tx = store.read_pool.begin().await?;
    ensure!(
        current_role(&mut tx, actor).await? == OrgRole::Admin,
        "team.management.forbidden"
    );
    let rows = sqlx::query("SELECT user_id,display_name,org_role,enabled FROM team_users WHERE user_id>? AND user_id!='00000000-0000-0000-0000-000000000000' ORDER BY user_id LIMIT ?")
        .bind(after).bind(count).fetch_all(&mut *tx).await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(TeamUserSummary {
                user_id: UserId(uuid::Uuid::parse_str(r.try_get("user_id")?)?),
                display_name: r.try_get("display_name")?,
                org_role: OrgRole::from_persistence(r.try_get("org_role")?)?,
                enabled: r.try_get::<i64, _>("enabled")? == 1,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    tx.commit().await?;
    Ok(page(items, limit, |u| u.user_id.0.to_string()))
}

pub(super) async fn projects(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    after: Option<&str>,
    limit: usize,
) -> Result<TeamPage<TeamProjectSummary>> {
    let (after, count) = bounds(after, limit)?;
    let mut tx = store.read_pool.begin().await?;
    let admin = current_role(&mut tx, actor).await? == OrgRole::Admin;
    let rows = sqlx::query("SELECT p.project_id,p.name,p.enabled FROM team_projects p WHERE p.project_id>? AND (?=1 OR (p.enabled=1 AND EXISTS(SELECT 1 FROM team_project_members m WHERE m.project_id=p.project_id AND m.user_id=?))) ORDER BY p.project_id LIMIT ?")
        .bind(after).bind(admin).bind(actor.user_id().0.to_string()).bind(count).fetch_all(&mut *tx).await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(TeamProjectSummary {
                project_id: ProjectId(uuid::Uuid::parse_str(r.try_get("project_id")?)?),
                name: r.try_get("name")?,
                enabled: r.try_get::<i64, _>("enabled")? == 1,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    tx.commit().await?;
    Ok(page(items, limit, |p| p.project_id.0.to_string()))
}

pub(super) async fn members(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    project: &ProjectId,
    after: Option<&str>,
    limit: usize,
) -> Result<TeamPage<TeamMemberSummary>> {
    let (after, count) = bounds(after, limit)?;
    let mut tx = store.read_pool.begin().await?;
    let admin = current_role(&mut tx, actor).await? == OrgRole::Admin;
    let visible: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_projects p WHERE p.project_id=? AND (?=1 OR (p.enabled=1 AND EXISTS(SELECT 1 FROM team_project_members m WHERE m.project_id=p.project_id AND m.user_id=?))))")
        .bind(project.0.to_string()).bind(admin).bind(actor.user_id().0.to_string()).fetch_one(&mut *tx).await?;
    ensure!(visible, "team.management.not_found");
    let rows = sqlx::query("SELECT u.user_id,u.display_name,u.enabled,m.project_role FROM team_project_members m JOIN team_users u ON u.user_id=m.user_id WHERE m.project_id=? AND u.user_id>? ORDER BY u.user_id LIMIT ?")
        .bind(project.0.to_string()).bind(after).bind(count).fetch_all(&mut *tx).await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(TeamMemberSummary {
                user_id: UserId(uuid::Uuid::parse_str(r.try_get("user_id")?)?),
                display_name: r.try_get("display_name")?,
                role: ProjectRole::from_persistence(r.try_get("project_role")?)?,
                enabled: r.try_get::<i64, _>("enabled")? == 1,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    tx.commit().await?;
    Ok(page(items, limit, |m| m.user_id.0.to_string()))
}

fn workspace(row: &SqliteRow) -> Result<Workspace> {
    Ok(Workspace {
        workspace_id: WorkspaceId(row.try_get("workspace_id")?),
        owner_id: UserId(uuid::Uuid::parse_str(row.try_get("owner_id")?)?),
        project_id: row
            .try_get::<Option<String>, _>("project_id")?
            .map(|s| uuid::Uuid::parse_str(&s).map(ProjectId))
            .transpose()?,
        name: row.try_get("name")?,
        container_image: row.try_get("container_image")?,
        is_default: row.try_get::<i64, _>("is_default")? == 1,
        archived: row.try_get::<i64, _>("archived")? == 1,
    })
}

async fn workspace_audit(
    conn: &mut SqliteConnection,
    actor: &ActorContext,
    id: &WorkspaceId,
    project: Option<&ProjectId>,
) -> Result<()> {
    let mut event = TeamAuditEvent::new(Some(actor), "workspace.created")?;
    event.workspace_id = Some(id.0.clone());
    event.project_id = project.map(|p| p.0.to_string());
    event.execution_status = Some("created".into());
    super::append_team_audit_in_tx(conn, &event).await
}

pub(super) async fn owned_workspaces(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    after: Option<&str>,
    limit: usize,
) -> Result<OwnedWorkspacePage> {
    let (after, count) = bounds(after, limit)?;
    let owner_id = actor.user_id().0.to_string();

    // Fast path: read-only WAL pool avoids acquiring the global SQLite write lock on
    // every `GET /api/v1/workspaces` once the user's default workspace exists.
    let role: Option<String> = sqlx::query_scalar(
        "SELECT org_role FROM team_users WHERE user_id=? AND enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000'",
    )
    .bind(&owner_id)
    .fetch_optional(&store.read_pool)
    .await?;
    ensure!(role.is_some(), "team.management.forbidden");

    let existing_default: Option<String> = sqlx::query_scalar(
        "SELECT workspace_id FROM team_workspaces WHERE owner_id=? AND is_default=1 AND archived=0 AND project_id IS NULL",
    )
    .bind(&owner_id)
    .fetch_optional(&store.read_pool)
    .await?;

    let default_workspace_id = if let Some(default_id) = existing_default {
        WorkspaceId(default_id)
    } else {
        // Cold path (first-ever workspace list for this user): acquire write lock once
        // to idempotently create and audit the default workspace.
        let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
        current_role(&mut tx, actor).await?;
        let id = WorkspaceId(uuid::Uuid::new_v4().to_string());
        let created = sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,name,is_default,created_at,updated_at) VALUES(?,?,'Default',1,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now')) ON CONFLICT(owner_id) WHERE is_default=1 DO NOTHING")
            .bind(&id.0).bind(&owner_id).execute(&mut *tx).await?.rows_affected() == 1;
        if created {
            workspace_audit(&mut tx, actor, &id, None).await?;
        }
        let default: Option<String> = sqlx::query_scalar("SELECT workspace_id FROM team_workspaces WHERE owner_id=? AND is_default=1 AND archived=0 AND project_id IS NULL")
            .bind(&owner_id).fetch_optional(&mut *tx).await?;
        tx.commit().await?;
        WorkspaceId(default.ok_or_else(|| anyhow::anyhow!("team.management.default_unavailable"))?)
    };

    let rows = sqlx::query("SELECT w.* FROM team_workspaces w WHERE w.owner_id=? AND w.archived=0 AND w.workspace_id>? AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=w.project_id AND p.enabled=1 AND m.user_id=w.owner_id)) ORDER BY w.workspace_id LIMIT ?")
        .bind(&owner_id).bind(after).bind(count).fetch_all(&store.read_pool).await?;
    let items = rows.iter().map(workspace).collect::<Result<Vec<_>>>()?;
    Ok(OwnedWorkspacePage {
        default_workspace_id,
        page: page(items, limit, |w| w.workspace_id.0.clone()),
    })
}

pub(super) async fn create_workspace(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    name: &str,
    project: Option<&ProjectId>,
) -> Result<Workspace> {
    valid_name(name)?;
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    current_role(&mut tx, actor).await?;
    if let Some(project) = project {
        let member: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=? AND p.enabled=1 AND m.user_id=?)")
            .bind(project.0.to_string()).bind(actor.user_id().0.to_string()).fetch_one(&mut *tx).await?;
        ensure!(member, "team.management.not_found");
    }
    let w = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: actor.user_id(),
        project_id: project.copied(),
        name: name.trim().into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,project_id,name,container_image,is_default,archived,created_at,updated_at) VALUES(?,?,?,?,'',0,0,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
        .bind(&w.workspace_id.0).bind(w.owner_id.0.to_string()).bind(project.map(|p| p.0.to_string())).bind(&w.name).execute(&mut *tx).await?;
    workspace_audit(&mut tx, actor, &w.workspace_id, project).await?;
    tx.commit().await?;
    Ok(w)
}
