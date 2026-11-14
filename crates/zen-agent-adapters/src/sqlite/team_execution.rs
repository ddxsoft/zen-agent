//! Execution identity snapshots live beside the existing ledger rows. Decisions
//! and effects validate current authority inside their existing write transaction.
use anyhow::{ensure, Result};
use sqlx::{Row, SqliteConnection, SqlitePool};
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, OrgRole, ScopedApprovalRequestId, TaskId, TaskRecord, TeamUser,
    UserId,
};
pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    install_approval_routes(pool).await?;
    // Authority-only migration staging may run before the runtime schema exists.
    // Both installers call this, so identity is installed once both parents exist.
    let has_tasks: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='tasks')",
    )
    .fetch_one(pool)
    .await?;
    if !has_tasks {
        return Ok(());
    }
    let has_approvals:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')").fetch_one(pool).await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    for table in ["tasks", "background_jobs", "scoped_approval_requests_v1"] {
        if table == "scoped_approval_requests_v1" && !has_approvals {
            continue;
        }
        let columns = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&mut *tx)
            .await?;
        for column in ["owner_id", "project_id"] {
            if !columns.iter().any(|r| r.get::<&str, _>("name") == column) {
                sqlx::query(&format!("ALTER TABLE {table} ADD COLUMN {column} TEXT"))
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    // Task/background ownership follows immutable, already-owned parents. Approvals never receive this backfill.
    sqlx::query("UPDATE tasks SET owner_id=(SELECT owner_id FROM sessions s WHERE s.session_id=tasks.session_id),project_id=(SELECT project_id FROM sessions s WHERE s.session_id=tasks.session_id) WHERE owner_id IS NULL").execute(&mut *tx).await?;
    sqlx::query("UPDATE background_jobs SET owner_id=(SELECT owner_id FROM tasks t WHERE t.task_id=background_jobs.task_id AND t.session_id=background_jobs.session_id),project_id=(SELECT project_id FROM tasks t WHERE t.task_id=background_jobs.task_id AND t.session_id=background_jobs.session_id) WHERE owner_id IS NULL").execute(&mut *tx).await?;
    // Use the existing STALE state and audit stream; do not revive old decisions by assigning an owner.
    if has_approvals {
        sqlx::query("INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at) SELECT lower(hex(randomblob(16))),r.request_id,COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),'STALE','{}',r.updated_at FROM scoped_approval_requests_v1 r WHERE r.owner_id IS NULL AND r.lifecycle_state IN ('PENDING','APPROVED')").execute(&mut *tx).await?;
        sqlx::query("UPDATE scoped_approval_requests_v1 SET lifecycle_state='STALE' WHERE owner_id IS NULL AND lifecycle_state IN ('PENDING','APPROVED')").execute(&mut *tx).await?;
    }
    // Use the Executor Send future for multi-statement DDL in spawned startup tasks.
    sqlx::Executor::execute(&mut *tx, r#"
 CREATE INDEX IF NOT EXISTS tasks_execution_owner ON tasks(owner_id,project_id,task_id);
 CREATE TRIGGER IF NOT EXISTS tasks_execution_validate BEFORE INSERT ON tasks WHEN EXISTS(SELECT 1 FROM sessions s WHERE s.session_id=NEW.session_id AND s.owner_id!='00000000-0000-0000-0000-000000000000' AND (s.workspace_id!=NEW.workspace_id OR NOT EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1) OR (s.project_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)))) BEGIN SELECT RAISE(ABORT,'team.execution.denied'); END;
 CREATE TRIGGER IF NOT EXISTS tasks_execution_insert AFTER INSERT ON tasks BEGIN
 UPDATE tasks SET owner_id=(SELECT owner_id FROM sessions WHERE session_id=NEW.session_id),project_id=(SELECT project_id FROM sessions WHERE session_id=NEW.session_id) WHERE task_id=NEW.task_id; END;
 CREATE TRIGGER IF NOT EXISTS tasks_execution_immutable BEFORE UPDATE ON tasks WHEN OLD.owner_id IS NOT NULL AND (NEW.owner_id IS NOT OLD.owner_id OR NEW.project_id IS NOT OLD.project_id OR NEW.session_id IS NOT OLD.session_id OR NEW.workspace_id IS NOT OLD.workspace_id OR NEW.turn_id IS NOT OLD.turn_id) BEGIN SELECT RAISE(ABORT,'team.execution.immutable'); END;
 CREATE TRIGGER IF NOT EXISTS background_execution_insert AFTER INSERT ON background_jobs BEGIN
 UPDATE background_jobs SET owner_id=(SELECT owner_id FROM tasks WHERE task_id=NEW.task_id AND session_id=NEW.session_id),project_id=(SELECT project_id FROM tasks WHERE task_id=NEW.task_id AND session_id=NEW.session_id) WHERE background_job_id=NEW.background_job_id; END;
 CREATE TRIGGER IF NOT EXISTS background_execution_immutable BEFORE UPDATE ON background_jobs WHEN OLD.owner_id IS NOT NULL AND (NEW.owner_id IS NOT OLD.owner_id OR NEW.project_id IS NOT OLD.project_id OR NEW.task_id IS NOT OLD.task_id OR NEW.session_id IS NOT OLD.session_id) BEGIN SELECT RAISE(ABORT,'team.execution.immutable'); END;
 "#).await?;
    tx.commit().await?;
    Ok(())
}
async fn install_approval_routes(pool: &SqlitePool) -> Result<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')")
        .fetch_one(pool).await?;
    if !exists { return Ok(()) }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let columns = sqlx::query("PRAGMA table_info(scoped_approval_requests_v1)")
        .fetch_all(&mut *tx).await?;
    for (name, definition) in [
        ("approver_route", "TEXT NOT NULL DEFAULT 'self'"),
        ("target_project_id", "TEXT"),
    ] {
        if !columns.iter().any(|row| row.get::<&str, _>("name") == name) {
            sqlx::query(&format!("ALTER TABLE scoped_approval_requests_v1 ADD COLUMN {name} {definition}"))
                .execute(&mut *tx).await?;
        }
    }
    sqlx::query("CREATE TRIGGER IF NOT EXISTS scoped_approval_route_immutable BEFORE UPDATE ON scoped_approval_requests_v1 WHEN NEW.approver_route IS NOT OLD.approver_route OR NEW.target_project_id IS NOT OLD.target_project_id BEGIN SELECT RAISE(ABORT,'approval.route_immutable'); END")
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn authorize_task(
    conn: &mut SqliteConnection,
    task: &TaskRecord,
    actor: Option<&ActorContext>,
) -> Result<()> {
    let owner = actor
        .map(ActorContext::user_id)
        .unwrap_or_else(UserId::local_single_user);
    ensure!(
        actor.is_none_or(
            |a| a.user_id() != UserId::local_single_user() && a.on_behalf_of().is_none()
        ),
        "team.execution.denied"
    );
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tasks t JOIN sessions s ON s.session_id=t.session_id WHERE t.task_id=?1 AND t.session_id=?2 AND t.workspace_id=?3 AND t.turn_id=?4 AND s.workspace_id=t.workspace_id AND s.governance_stop_required=0 AND t.owner_id=?5 AND s.owner_id=t.owner_id AND t.project_id IS s.project_id AND (t.owner_id='00000000-0000-0000-0000-000000000000' OR EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=t.owner_id AND u.enabled=1)) AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id)))").bind(task.task_id.0.to_string()).bind(task.session_id.0.to_string()).bind(&task.workspace_id).bind(&task.turn_id).bind(owner.0.to_string()).fetch_one(conn).await?;
    ensure!(allowed, "team.execution.denied");
    Ok(())
}
pub(super) async fn restore_actor(pool: &SqlitePool, id: &TaskId) -> Result<Option<ActorContext>> {
    let row=sqlx::query("SELECT t.owner_id,u.display_name,u.org_role,u.enabled FROM tasks t LEFT JOIN team_users u ON u.user_id=t.owner_id WHERE t.task_id=?").bind(id.0.to_string()).fetch_optional(pool).await?.ok_or_else(||anyhow::anyhow!("team.execution.denied"))?;
    let owner: Option<String> = row.get("owner_id");
    let owner = owner.ok_or_else(|| anyhow::anyhow!("team.execution.denied"))?;
    let id = UserId(uuid::Uuid::parse_str(&owner)?);
    if id == UserId::local_single_user() {
        return Ok(None);
    }
    ensure!(
        row.try_get::<bool, _>("enabled").unwrap_or(false),
        "team.execution.denied"
    );
    let user = TeamUser {
        user_id: id,
        display_name: row.try_get("display_name")?,
        org_role: OrgRole::from_persistence(row.try_get("org_role")?)?,
        enabled: true,
    };
    Ok(Some(ActorContext::from_verified(
        &user,
        ExecutionOrigin::Scheduler,
    )))
}
async fn authorize_approval_owner(
    conn: &mut SqliteConnection,
    id: &ScopedApprovalRequestId,
    actor: Option<&ActorContext>,
) -> Result<()> {
    let row=sqlx::query("SELECT owner_id,project_id,task_id,session_id,turn_id FROM scoped_approval_requests_v1 WHERE request_id=?").bind(id.to_string()).fetch_optional(&mut *conn).await?;
    let Some(row) = row else {
        ensure!(actor.is_none(), "team.approval.denied");
        return Ok(());
    };
    let owner: Option<String> = row.get("owner_id");
    let owner = owner.ok_or_else(|| anyhow::anyhow!("team.approval.identity_missing"))?;
    if owner == UserId::local_single_user().0.to_string() {
        ensure!(actor.is_none(), "team.approval.denied");
        return Ok(());
    }
    let actor = actor.ok_or_else(|| anyhow::anyhow!("team.approval.actor_required"))?;
    ensure!(
        actor.user_id().0.to_string() == owner && actor.on_behalf_of().is_none(),
        "team.approval.denied"
    );
    let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM scoped_approval_requests_v1 r JOIN tasks t ON t.task_id=r.task_id JOIN sessions s ON s.session_id=t.session_id JOIN team_users u ON u.user_id=t.owner_id WHERE r.request_id=? AND r.owner_id=t.owner_id AND r.project_id IS t.project_id AND r.session_id=t.session_id AND r.turn_id=t.turn_id AND t.owner_id=s.owner_id AND t.project_id IS s.project_id AND t.workspace_id=s.workspace_id AND u.enabled=1 AND s.governance_stop_required=0 AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id)))").bind(id.to_string()).fetch_one(conn).await?;
    ensure!(allowed, "team.approval.denied");
    Ok(())
}

async fn target_maintainer(
    conn: &mut SqliteConnection,
    owner: &str,
    project: Option<&str>,
    reviewer: &str,
) -> Result<()> {
    ensure!(owner != reviewer, "team.approval.self_forbidden");
    let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id JOIN team_users u ON u.user_id=m.user_id WHERE p.project_id=? AND p.enabled=1 AND m.user_id=? AND m.project_role='maintainer' AND u.enabled=1 AND EXISTS(SELECT 1 FROM team_project_members om JOIN team_users ou ON ou.user_id=om.user_id WHERE om.project_id=p.project_id AND om.user_id=? AND ou.enabled=1))")
        .bind(project).bind(reviewer).bind(owner).fetch_one(&mut *conn).await?;
    ensure!(allowed, "team.approval.maintainer_required");
    Ok(())
}

pub(super) async fn authorize_approval_decision(
    conn: &mut SqliteConnection,
    id: &ScopedApprovalRequestId,
    actor: Option<&ActorContext>,
    decision: zen_agent_ports::ApprovalDecision,
) -> Result<()> {
    let row = sqlx::query("SELECT owner_id,target_project_id,approver_route FROM scoped_approval_requests_v1 WHERE request_id=?")
        .bind(id.to_string()).fetch_optional(&mut *conn).await?;
    let Some(row) = row else { return authorize_approval_owner(conn, id, actor).await };
    let route = zen_agent_domain::ApproverRoute::from_persistence(row.try_get("approver_route")?)?;
    if route == zen_agent_domain::ApproverRoute::SelfApproval {
        return authorize_approval_owner(conn, id, actor).await;
    }
    let owner: String = row.try_get::<Option<String>, _>("owner_id")?
        .ok_or_else(|| anyhow::anyhow!("team.approval.identity_missing"))?;
    let actor = actor.ok_or_else(|| anyhow::anyhow!("team.approval.actor_required"))?;
    ensure!(actor.on_behalf_of().is_none(), "team.approval.denied");
    if decision == zen_agent_ports::ApprovalDecision::Deny && actor.user_id().0.to_string() == owner {
        return authorize_approval_owner(conn, id, Some(actor)).await;
    }
    target_maintainer(conn, &owner, row.try_get::<Option<&str>, _>("target_project_id")?,
        &actor.user_id().0.to_string()).await?;
    // Decide against current owner authority too, without lending the reviewer
    // access to that owner's Task/Session or using client on_behalf_of.
    let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM scoped_approval_requests_v1 r JOIN tasks t ON t.task_id=r.task_id JOIN sessions s ON s.session_id=t.session_id JOIN team_users u ON u.user_id=t.owner_id WHERE r.request_id=? AND r.owner_id=t.owner_id AND r.project_id IS t.project_id AND r.session_id=t.session_id AND r.turn_id=t.turn_id AND t.owner_id=s.owner_id AND t.project_id IS s.project_id AND t.workspace_id=s.workspace_id AND u.enabled=1 AND s.governance_stop_required=0 AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id)))")
        .bind(id.to_string()).fetch_one(&mut *conn).await?;
    ensure!(allowed, "team.approval.denied");
    Ok(())
}

pub(super) async fn authorize_approval(
    conn: &mut SqliteConnection,
    id: &ScopedApprovalRequestId,
    actor: Option<&ActorContext>,
) -> Result<()> {
    authorize_approval_owner(conn, id, actor).await?;
    let row = sqlx::query("SELECT owner_id,target_project_id,approver_route,decision_actor FROM scoped_approval_requests_v1 WHERE request_id=?")
        .bind(id.to_string()).fetch_optional(&mut *conn).await?;
    if let Some(row) = row {
        if zen_agent_domain::ApproverRoute::from_persistence(row.try_get("approver_route")?)?
            == zen_agent_domain::ApproverRoute::ProjectMaintainer {
            let reviewer: String = row.try_get::<Option<String>, _>("decision_actor")?
                .ok_or_else(|| anyhow::anyhow!("team.approval.maintainer_required"))?;
            target_maintainer(conn, row.try_get("owner_id")?,
                row.try_get::<Option<&str>, _>("target_project_id")?, &reviewer).await?;
        }
    }
    Ok(())
}
