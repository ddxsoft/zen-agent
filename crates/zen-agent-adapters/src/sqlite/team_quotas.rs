//! Current-authority quota reads and atomic configuration/audit writes.
use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};
use zen_agent_domain::{
    ActorContext, ProjectId, TeamAuditEvent, TeamProjectQuotaPatch, TeamProjectQuotas,
    TeamUserQuotaPatch, TeamUserQuotas, UserId,
};

async fn current_admin(conn: &mut SqliteConnection, actor: &ActorContext) -> Result<bool> {
    ensure!(
        !actor.user_id().0.is_nil() && actor.on_behalf_of().is_none(),
        "team.quota.forbidden"
    );
    let role: Option<String> =
        sqlx::query_scalar("SELECT org_role FROM team_users WHERE user_id=? AND enabled=1")
            .bind(actor.user_id().0.to_string())
            .fetch_optional(conn)
            .await?;
    Ok(role.context("team.quota.forbidden")? == "admin")
}
fn number(value: u64) -> Result<i64> {
    i64::try_from(value).context("team.quota.invalid_value")
}
async fn audit(
    conn: &mut SqliteConnection,
    actor: &ActorContext,
    user: Option<&UserId>,
    project: Option<&ProjectId>,
    digest: String,
) -> Result<()> {
    let mut event = TeamAuditEvent::new(
        Some(actor),
        if user.is_some() {
            "team.quota.user_updated"
        } else {
            "team.quota.project_updated"
        },
    )?;
    event.on_behalf_of_user_id = user.map(|u| u.0.to_string());
    event.project_id = project.map(|p| p.0.to_string());
    event.call_digest = Some(digest);
    event.execution_status = Some("updated".into());
    super::append_team_audit_in_tx(conn, &event).await
}

pub(super) async fn user(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    user: &UserId,
    patch: Option<&TeamUserQuotaPatch>,
    platform_limit: u64,
) -> Result<TeamUserQuotas> {
    let mut tx = store
        .pool
        .begin_with(if patch.is_some() {
            "BEGIN IMMEDIATE"
        } else {
            "BEGIN"
        })
        .await?;
    let admin = current_admin(&mut tx, actor).await?;
    ensure!(
        admin || (patch.is_none() && actor.user_id() == *user),
        "team.quota.forbidden"
    );
    let uid = user.0.to_string();
    if let Some(patch) = patch {
        ensure!(
            patch.daily_token_quota.is_some()
                || patch.max_concurrent_sessions.is_some()
                || patch.max_storage_bytes.is_some(),
            "team.quota.invalid_empty_patch"
        );
        let changed = sqlx::query("UPDATE team_users SET daily_token_quota=COALESCE(?,daily_token_quota),max_concurrent_sessions=COALESCE(?,max_concurrent_sessions),max_storage_bytes=COALESCE(?,max_storage_bytes),updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?")
            .bind(patch.daily_token_quota.map(number).transpose()?)
            .bind(patch.max_concurrent_sessions.map(number).transpose()?)
            .bind(patch.max_storage_bytes.map(number).transpose()?)
            .bind(&uid).execute(&mut *tx).await?;
        ensure!(changed.rows_affected() == 1, "team.quota.not_found");
        audit(
            &mut tx,
            actor,
            Some(user),
            None,
            format!("{:x}", Sha256::digest(serde_json::to_vec(patch)?)),
        )
        .await?;
    }
    let day = time::OffsetDateTime::now_utc().date().to_string();
    let row = sqlx::query("SELECT u.daily_token_quota,u.max_storage_bytes,u.max_concurrent_sessions,COALESCE(d.reserved_tokens,0) AS reserved_tokens,COALESCE(d.settled_tokens,0) AS settled_tokens FROM team_users u LEFT JOIN team_user_daily_tokens d ON d.user_id=u.user_id AND d.date_utc=? WHERE u.user_id=?")
        .bind(&day).bind(&uid).fetch_optional(&mut *tx).await?.context("team.quota.not_found")?;
    let max_storage_bytes = u64::try_from(row.try_get::<i64, _>("max_storage_bytes")?)?;
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM session_containers WHERE owner_id=? AND slot_reserved=1",
    )
    .bind(&uid)
    .fetch_one(&mut *tx)
    .await?;
    let view = TeamUserQuotas {
        user_id: *user,
        daily_token_quota: u64::try_from(row.try_get::<i64, _>("daily_token_quota")?)?,
        max_concurrent_sessions: u64::try_from(row.try_get::<i64, _>("max_concurrent_sessions")?)?,
        max_storage_bytes,
        effective_max_storage_bytes: max_storage_bytes.min(platform_limit),
        storage_bytes: super::team_storage::owner_storage_bytes(&mut tx, user).await?,
        storage_needs_review: super::team_storage::unknown_storage(&mut tx, user).await?,
        active_sessions: u64::try_from(active)?,
        token_date_utc: day,
        reserved_tokens: u64::try_from(row.try_get::<i64, _>("reserved_tokens")?)?,
        settled_tokens: u64::try_from(row.try_get::<i64, _>("settled_tokens")?)?,
    };
    tx.commit().await?;
    Ok(view)
}

pub(super) async fn project(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    project: &ProjectId,
    patch: Option<&TeamProjectQuotaPatch>,
    platform_limit: u64,
) -> Result<TeamProjectQuotas> {
    let mut tx = store
        .pool
        .begin_with(if patch.is_some() {
            "BEGIN IMMEDIATE"
        } else {
            "BEGIN"
        })
        .await?;
    let admin = current_admin(&mut tx, actor).await?;
    let pid = project.0.to_string();
    if !admin {
        ensure!(patch.is_none(), "team.quota.forbidden");
        let member: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=? AND m.user_id=? AND p.enabled=1)")
            .bind(&pid).bind(actor.user_id().0.to_string()).fetch_one(&mut *tx).await?;
        ensure!(member, "team.quota.forbidden");
    }
    if let Some(patch) = patch {
        let changed =
            sqlx::query("UPDATE team_projects SET max_storage_bytes=? WHERE project_id=?")
                .bind(number(patch.max_storage_bytes)?)
                .bind(&pid)
                .execute(&mut *tx)
                .await?;
        ensure!(changed.rows_affected() == 1, "team.quota.not_found");
        audit(
            &mut tx,
            actor,
            None,
            Some(project),
            format!("{:x}", Sha256::digest(serde_json::to_vec(patch)?)),
        )
        .await?;
    }
    let quota: i64 =
        sqlx::query_scalar("SELECT max_storage_bytes FROM team_projects WHERE project_id=?")
            .bind(&pid)
            .fetch_optional(&mut *tx)
            .await?
            .context("team.quota.not_found")?;
    let used: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(v.size),0) FROM project_document_versions v JOIN project_documents d ON d.document_id=v.document_id WHERE d.project_id=?")
        .bind(&pid).fetch_one(&mut *tx).await?;
    let quota = u64::try_from(quota)?;
    tx.commit().await?;
    Ok(TeamProjectQuotas {
        project_id: *project,
        max_storage_bytes: quota,
        effective_max_storage_bytes: quota.min(platform_limit),
        storage_bytes: u64::try_from(used)?,
    })
}
