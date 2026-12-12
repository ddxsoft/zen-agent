//! Authority revocation is durable before physical cancellation is attempted.
use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Context, Result};
use sqlx::{Row, SqlitePool};
use zen_agent_domain::{ActorContext, SessionId, TeamAuditEvent, UserId};
use zen_agent_ports::{TeamGovernanceChange, TeamStopRequest};

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    let sessions: bool = sqlx::query_scalar("SELECT (SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('sessions','tasks','repository_publish_candidates'))=3")
        .fetch_one(pool).await?;
    if !sessions {
        return Ok(());
    }
    for column in ["governance_stop_required", "governance_stop_attempted_at"] {
        super::schema::ensure_column(pool, "sessions", column, "INTEGER NOT NULL DEFAULT 0")
            .await?;
    }
    let approvals: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')")
        .fetch_one(pool).await?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::Executor::execute(&mut *tx, "CREATE INDEX IF NOT EXISTS sessions_governance_stop ON sessions(governance_stop_required,governance_stop_attempted_at,session_id); CREATE TRIGGER IF NOT EXISTS tasks_governance_validate BEFORE INSERT ON tasks WHEN EXISTS(SELECT 1 FROM sessions s WHERE s.session_id=NEW.session_id AND s.governance_stop_required=1) BEGIN SELECT RAISE(ABORT,'team.execution.denied'); END;").await?;
    // These are fixed schema predicates, never request-supplied SQL. Reinstall
    // after authority staging so legacy and fenced databases use the same rule.
    for (name, event, session_filter, approval_filter) in [
        ("user_disabled", "UPDATE OF enabled ON team_users WHEN NEW.enabled=0 AND OLD.enabled!=NEW.enabled",
         "s.owner_id=NEW.user_id",
         "r.owner_id=NEW.user_id OR (r.decision_actor=NEW.user_id AND r.approver_route='project_maintainer')"),
        ("project_disabled", "UPDATE OF enabled ON team_projects WHEN NEW.enabled=0 AND OLD.enabled!=NEW.enabled",
         "s.project_id=NEW.project_id",
         "r.project_id=NEW.project_id OR r.target_project_id=NEW.project_id"),
        ("member_removed", "DELETE ON team_project_members",
         "s.owner_id=OLD.user_id AND s.project_id=OLD.project_id",
         "(r.owner_id=OLD.user_id AND (r.project_id=OLD.project_id OR r.target_project_id=OLD.project_id)) OR (r.decision_actor=OLD.user_id AND r.target_project_id=OLD.project_id AND r.approver_route='project_maintainer')"),
        ("maintainer_demoted", "UPDATE OF project_role ON team_project_members WHEN OLD.project_role='maintainer' AND NEW.project_role!='maintainer'",
         "0",
         "r.decision_actor=OLD.user_id AND r.target_project_id=OLD.project_id AND r.approver_route='project_maintainer'"),
        ("binding_changed", "UPDATE ON repository_bindings WHEN NEW.binding_version!=OLD.binding_version OR (OLD.active=1 AND NEW.active=0)",
         "(s.repository_binding_id=OLD.binding_id AND s.repository_binding_version=OLD.binding_version) OR s.session_id IN (SELECT p.session_id FROM session_repository_preparations p WHERE json_extract(p.binding_json,'$.binding_id')=OLD.binding_id AND json_extract(p.binding_json,'$.binding_version')=OLD.binding_version)",
         "r.session_id IN (SELECT s.session_id FROM sessions s WHERE (s.repository_binding_id=OLD.binding_id AND s.repository_binding_version=OLD.binding_version) OR s.session_id IN (SELECT p.session_id FROM session_repository_preparations p WHERE json_extract(p.binding_json,'$.binding_id')=OLD.binding_id AND json_extract(p.binding_json,'$.binding_version')=OLD.binding_version))"),
        ("credential_changed", "UPDATE ON repository_credentials WHEN NEW.credential_version!=OLD.credential_version OR (OLD.revoked=0 AND NEW.revoked=1)",
         "s.session_id IN (SELECT p.session_id FROM session_repository_preparations p WHERE json_extract(p.binding_json,'$.credential_id')=OLD.credential_id AND p.credential_version=OLD.credential_version)",
         "r.session_id IN (SELECT p.session_id FROM session_repository_preparations p WHERE json_extract(p.binding_json,'$.credential_id')=OLD.credential_id AND p.credential_version=OLD.credential_version)"),
    ] {
        let pending_sessions = if approvals {
            format!(" OR s.session_id IN (SELECT r.session_id FROM scoped_approval_requests_v1 r WHERE ({approval_filter}) AND r.lifecycle_state IN ('PENDING','APPROVED'))")
        } else { String::new() };
        let invalidation = if approvals { invalidate_sql(approval_filter) } else { String::new() };
        let affected = format!("SELECT s.session_id FROM sessions s WHERE ({session_filter}){pending_sessions}");
        let ddl = format!(r#"
DROP TRIGGER IF EXISTS governance_{name};
CREATE TRIGGER governance_{name} AFTER {event} BEGIN
 UPDATE sessions SET governance_stop_required=1,governance_stop_attempted_at=0 WHERE session_id IN ({affected});
 UPDATE tasks SET delegation_stopped_at_us=CAST(unixepoch('now') AS INTEGER)*1000000
 WHERE session_id IN ({affected}) AND subagent_preset IN ('readonly','web_research') AND delegation_stopped_at_us IS NULL;
 UPDATE delegation_roots SET state='CLOSED',close_reason='subagent.governance_revoked',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE session_id IN ({affected}) AND state<>'CLOSED';
 UPDATE delegated_research_credentials SET state='REVOKED',revoked_at_us=CAST(unixepoch('now') AS INTEGER)*1000000,
 revoke_reason='subagent.governance_revoked',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE root_task_id IN (SELECT root_task_id FROM delegation_roots WHERE session_id IN ({affected})) AND state='ACTIVE';
 UPDATE subagent_resume_requests SET state='CANCELED',reason='subagent.governance_revoked',lease_until_us=NULL,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE root_task_id IN (SELECT root_task_id FROM delegation_roots WHERE session_id IN ({affected})) AND state IN ('PENDING','STARTED');
 UPDATE subagent_budget_reservations SET state='RELEASED',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE root_task_id IN (SELECT root_task_id FROM delegation_roots WHERE session_id IN ({affected}) AND state='CLOSED') AND state='RESERVED';
 UPDATE research_run_parts SET state='released' WHERE state='reserved' AND task_id IN
 (SELECT task_id FROM research_runs WHERE root_task_id IN (SELECT root_task_id FROM delegation_roots WHERE session_id IN ({affected}) AND state='CLOSED'));
 UPDATE research_runs SET reserved_units=0,ended_at=COALESCE(ended_at,unixepoch('now'))
 WHERE root_task_id IN (SELECT root_task_id FROM delegation_roots WHERE session_id IN ({affected}) AND state='CLOSED');
 UPDATE repository_publish_candidates SET state=CASE WHEN state='Ready' THEN 'NeedsAttention' ELSE 'Uncertain' END
 WHERE session_id IN ({affected}) AND state IN ('Ready','Preparing','Publishing','InFlight');
 UPDATE session_repository_preparations SET state='Uncertain' WHERE session_id IN ({affected}) AND state='Fetching';
 {invalidation}
END;
"#);
        sqlx::Executor::execute(&mut *tx, ddl.as_str()).await?;
    }
    tx.commit().await?;
    recover_authority(pool, approvals).await?;
    Ok(())
}

/// Upgrade/startup reconciliation precedes Runtime task/container recovery.
/// Only persisted identities participate; no daemon discovery or new authority.
async fn recover_authority(pool: &SqlitePool, approvals: bool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let queued = sqlx::query(r#"UPDATE sessions SET governance_stop_required=1,governance_stop_attempted_at=0
WHERE governance_stop_required=0 AND owner_id!='00000000-0000-0000-0000-000000000000'
 AND (EXISTS(SELECT 1 FROM session_containers c WHERE c.session_id=sessions.session_id AND c.slot_reserved=1)
 OR EXISTS(SELECT 1 FROM tasks t WHERE t.session_id=sessions.session_id AND t.lifecycle_state NOT IN ('SUCCEEDED','COMPLETED','FAILED','CANCELED'))
 OR EXISTS(SELECT 1 FROM session_repository_preparations p WHERE p.session_id=sessions.session_id AND p.state IN ('Fetching','Uncertain'))
 OR EXISTS(SELECT 1 FROM repository_publish_candidates c WHERE c.session_id=sessions.session_id AND c.state IN ('Preparing','Publishing','InFlight','Uncertain')))
 AND (NOT EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=sessions.owner_id AND u.enabled=1)
 OR (project_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=sessions.project_id AND p.enabled=1 AND m.user_id=sessions.owner_id))
 OR EXISTS(SELECT 1 FROM session_repository_preparations p WHERE p.session_id=sessions.session_id AND p.binding_json IS NOT NULL
 AND (NOT EXISTS(SELECT 1 FROM repository_bindings b WHERE b.active=1 AND b.owner_id=sessions.owner_id AND b.binding_id=json_extract(p.binding_json,'$.binding_id') AND b.binding_version=json_extract(p.binding_json,'$.binding_version'))
 OR NOT EXISTS(SELECT 1 FROM repository_credentials c WHERE c.credential_id=json_extract(p.binding_json,'$.credential_id') AND c.credential_version=p.credential_version AND c.revoked=0))))"#)
        .execute(&mut *tx).await?.rows_affected();
    let mut changed = queued > 0;
    if approvals {
        let filter = r#"r.owner_id IS NOT NULL AND r.owner_id!='00000000-0000-0000-0000-000000000000' AND (
 NOT EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=r.owner_id AND u.enabled=1)
 OR (r.project_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=r.project_id AND p.enabled=1 AND m.user_id=r.owner_id))
 OR (r.target_project_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=r.target_project_id AND p.enabled=1 AND m.user_id=r.owner_id))
 OR (r.approver_route='project_maintainer' AND r.decision_actor IS NOT NULL AND NOT EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id JOIN team_users u ON u.user_id=m.user_id WHERE p.project_id=r.target_project_id AND p.enabled=1 AND m.user_id=r.decision_actor AND m.project_role='maintainer' AND u.enabled=1 AND m.user_id!=r.owner_id))
 OR EXISTS(SELECT 1 FROM sessions s WHERE s.session_id=r.session_id AND s.governance_stop_required=1))"#;
        let affected: bool = sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM scoped_approval_requests_v1 r WHERE ({filter}) AND (r.lifecycle_state IN ('PENDING','APPROVED') OR EXISTS(SELECT 1 FROM approval_grants_v1 g WHERE g.source_request_id=r.request_id AND g.grant_state='ACTIVE')))")).fetch_one(&mut *tx).await?;
        changed |= affected;
        sqlx::query(&format!("UPDATE sessions SET governance_stop_required=1,governance_stop_attempted_at=0 WHERE governance_stop_required=0 AND session_id IN (SELECT r.session_id FROM scoped_approval_requests_v1 r WHERE ({filter}) AND r.lifecycle_state IN ('PENDING','APPROVED'))"))
            .execute(&mut *tx).await?;
        sqlx::Executor::execute(&mut *tx, invalidate_sql(filter).as_str()).await?;
    }
    sqlx::query("UPDATE repository_publish_candidates SET state=CASE WHEN state='Ready' THEN 'NeedsAttention' ELSE 'Uncertain' END WHERE state IN ('Ready','Preparing','Publishing','InFlight') AND session_id IN (SELECT session_id FROM sessions WHERE governance_stop_required=1)")
        .execute(&mut *tx).await?;
    sqlx::query("UPDATE session_repository_preparations SET state='Uncertain' WHERE state='Fetching' AND session_id IN (SELECT session_id FROM sessions WHERE governance_stop_required=1)")
        .execute(&mut *tx).await?;
    if changed {
        let mut event = TeamAuditEvent::new(None, "team.authority.recovered")?;
        event.execution_status = Some("quarantined".into());
        super::append_team_audit_in_tx(&mut tx, &event).await?;
    }
    tx.commit().await?;
    Ok(())
}

fn invalidate_sql(filter: &str) -> String {
    let update_filter = filter.replace("r.", "scoped_approval_requests_v1.");
    format!(
        r#"
 INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at)
 SELECT lower(hex(randomblob(16))),r.request_id,COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),'GRANT_REVOKED','{{}}',strftime('%Y-%m-%dT%H:%M:%fZ','now')
 FROM scoped_approval_requests_v1 r JOIN approval_grants_v1 g ON g.source_request_id=r.request_id WHERE ({filter}) AND g.grant_state='ACTIVE';
 UPDATE approval_grants_v1 SET grant_state='REVOKED',revoked_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),revocation_actor='team.governance',revocation_note='authority_changed',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE grant_state='ACTIVE' AND source_request_id IN (SELECT r.request_id FROM scoped_approval_requests_v1 r WHERE {filter});
 INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at)
 SELECT lower(hex(randomblob(16))),r.request_id,COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),'STALE','{{}}',strftime('%Y-%m-%dT%H:%M:%fZ','now')
 FROM scoped_approval_requests_v1 r WHERE ({filter}) AND r.lifecycle_state IN ('PENDING','APPROVED');
 UPDATE scoped_approval_requests_v1 SET lifecycle_state='STALE',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE ({update_filter}) AND lifecycle_state IN ('PENDING','APPROVED');
"#
    )
}

pub(super) async fn apply(
    store: &SqliteRuntimeStateStore,
    actor: &ActorContext,
    change: &TeamGovernanceChange,
) -> Result<()> {
    ensure!(
        !actor.user_id().0.is_nil() && actor.on_behalf_of().is_none(),
        "team.governance.forbidden"
    );
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let admin: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND enabled=1 AND org_role='admin')")
        .bind(actor.user_id().0.to_string()).fetch_one(&mut *tx).await?;
    ensure!(admin, "team.governance.forbidden");
    let (user, project, reason) = match change {
        TeamGovernanceChange::CreateUser {
            user_id,
            display_name,
        } => {
            super::team_management::valid_name(display_name)?;
            ensure!(!user_id.0.is_nil(), "team.management.invalid_user");
            sqlx::query("INSERT INTO team_users(user_id,display_name,org_role,enabled,created_at,updated_at) VALUES(?,?,'member',1,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
                .bind(user_id.0.to_string()).bind(display_name.trim()).execute(&mut *tx).await?;
            (*user_id, None, "team.user.created")
        }
        TeamGovernanceChange::CreateProject { project_id, name } => {
            super::team_management::valid_name(name)?;
            ensure!(!project_id.0.is_nil(), "team.management.invalid_project");
            sqlx::query("INSERT INTO team_projects(project_id,name,enabled,created_at) VALUES(?,?,1,strftime('%Y-%m-%dT%H:%M:%fZ','now'))")
                .bind(project_id.0.to_string()).bind(name.trim()).execute(&mut *tx).await?;
            (actor.user_id(), Some(*project_id), "team.project.created")
        }
        TeamGovernanceChange::UserEnabled { user_id, enabled } => {
            let result = sqlx::query("UPDATE team_users SET enabled=?,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?")
                .bind(enabled).bind(user_id.0.to_string()).execute(&mut *tx).await
                .map_err(super::team_schema::account_update_error)?;
            ensure!(result.rows_affected() == 1, "team.governance.not_found");
            (
                *user_id,
                None,
                if *enabled {
                    "team.user.enabled"
                } else {
                    "team.user.disabled"
                },
            )
        }
        TeamGovernanceChange::UserOrgRole { user_id, org_role } => {
            if *org_role != zen_agent_domain::OrgRole::Admin {
                let remaining_admins: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM team_users WHERE enabled=1 AND org_role='admin' AND user_id!=? AND user_id!='00000000-0000-0000-0000-000000000000'",
                )
                .bind(user_id.0.to_string())
                .fetch_one(&mut *tx)
                .await?;
                ensure!(remaining_admins > 0, "team.governance.last_enabled_admin");
            }
            let result = sqlx::query("UPDATE team_users SET org_role=?,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?")
                .bind(org_role.as_str()).bind(user_id.0.to_string()).execute(&mut *tx).await
                .map_err(super::team_schema::account_update_error)?;
            ensure!(result.rows_affected() == 1, "team.governance.not_found");
            (*user_id, None, "team.user.role_updated")
        }
        TeamGovernanceChange::ProjectEnabled {
            project_id,
            enabled,
        } => {
            let result = sqlx::query("UPDATE team_projects SET enabled=? WHERE project_id=?")
                .bind(enabled)
                .bind(project_id.0.to_string())
                .execute(&mut *tx)
                .await?;
            ensure!(result.rows_affected() == 1, "team.governance.not_found");
            (
                actor.user_id(),
                Some(*project_id),
                if *enabled {
                    "team.project.enabled"
                } else {
                    "team.project.disabled"
                },
            )
        }
        TeamGovernanceChange::ProjectMember {
            project_id,
            user_id,
            role,
        } => {
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_projects p,team_users u WHERE p.project_id=? AND u.user_id=?)")
                .bind(project_id.0.to_string()).bind(user_id.0.to_string()).fetch_one(&mut *tx).await?;
            ensure!(exists, "team.governance.not_found");
            if let Some(role) = role {
                sqlx::query("INSERT INTO team_project_members(project_id,user_id,project_role,created_at) VALUES(?,?,?,strftime('%Y-%m-%dT%H:%M:%fZ','now')) ON CONFLICT(project_id,user_id) DO UPDATE SET project_role=excluded.project_role")
                    .bind(project_id.0.to_string()).bind(user_id.0.to_string()).bind(role.as_str()).execute(&mut *tx).await?;
            } else {
                sqlx::query("DELETE FROM team_project_members WHERE project_id=? AND user_id=?")
                    .bind(project_id.0.to_string())
                    .bind(user_id.0.to_string())
                    .execute(&mut *tx)
                    .await?;
            }
            (
                *user_id,
                Some(*project_id),
                if role.is_some() {
                    "team.member.set"
                } else {
                    "team.member.removed"
                },
            )
        }
    };
    let mut audit = TeamAuditEvent::new(Some(actor), reason)?;
    audit.on_behalf_of_user_id = Some(user.0.to_string());
    audit.project_id = project.map(|p| p.0.to_string());
    audit.execution_status = Some("updated".into());
    super::append_team_audit_in_tx(&mut tx, &audit).await?;
    tx.commit().await?;
    match change {
        TeamGovernanceChange::UserEnabled {
            user_id,
            enabled: false,
        } => {
            store.notify_revocation(super::RevocationNotice::User { user_id: *user_id });
        }
        TeamGovernanceChange::ProjectMember { .. }
        | TeamGovernanceChange::ProjectEnabled { enabled: false, .. } => {
            store.notify_revocation(super::RevocationNotice::Governance);
        }
        _ => {}
    }
    Ok(())
}

pub(super) async fn pending(
    store: &SqliteRuntimeStateStore,
    limit: usize,
) -> Result<Vec<TeamStopRequest>> {
    let rows = sqlx::query("SELECT owner_id,session_id FROM sessions WHERE governance_stop_required=1 ORDER BY governance_stop_attempted_at,session_id LIMIT ?")
        .bind(i64::try_from(limit.clamp(1,100))?).fetch_all(&store.pool).await?;
    rows.into_iter()
        .map(|r| {
            Ok(TeamStopRequest {
                owner_id: UserId(uuid::Uuid::parse_str(r.try_get("owner_id")?)?),
                session_id: SessionId(uuid::Uuid::parse_str(r.try_get("session_id")?)?),
            })
        })
        .collect()
}

pub(super) async fn finish(
    store: &SqliteRuntimeStateStore,
    request: &TeamStopRequest,
    stopped: bool,
) -> Result<()> {
    // Retry position is coordination metadata, committed independently so a
    // failed outcome audit cannot starve the rest of the bounded queue.
    sqlx::query("UPDATE sessions SET governance_stop_attempted_at=? WHERE owner_id=? AND session_id=? AND governance_stop_required=1")
        .bind(i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos()/1_000_000)?)
        .bind(request.owner_id.0.to_string()).bind(request.session_id.0.to_string()).execute(&store.pool).await?;
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let changed = sqlx::query("UPDATE sessions SET governance_stop_required=CASE WHEN ? THEN 0 ELSE 1 END,governance_stop_attempted_at=? WHERE owner_id=? AND session_id=? AND governance_stop_required=1")
        .bind(stopped).bind(i64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos()/1_000_000)?)
        .bind(request.owner_id.0.to_string()).bind(request.session_id.0.to_string()).execute(&mut *tx).await?;
    if changed.rows_affected() > 0 {
        if stopped {
            sqlx::query("UPDATE tasks SET lifecycle_state='CANCELED',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE session_id=? AND owner_id=? AND lifecycle_state NOT IN ('SUCCEEDED','FAILED','CANCELED','COMPLETED')")
                .bind(request.session_id.0.to_string()).bind(request.owner_id.0.to_string()).execute(&mut *tx).await?;
            sqlx::query("UPDATE background_jobs SET lifecycle_state='CANCELED',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE session_id=? AND owner_id=? AND lifecycle_state NOT IN ('SUCCEEDED','FAILED','CANCELED','COMPLETED')")
                .bind(request.session_id.0.to_string()).bind(request.owner_id.0.to_string()).execute(&mut *tx).await?;
        }
        let mut audit = TeamAuditEvent::new(
            None,
            if stopped {
                "team.stop.confirmed"
            } else {
                "team.stop.pending"
            },
        )?;
        audit.on_behalf_of_user_id = Some(request.owner_id.0.to_string());
        audit.session_id = Some(request.session_id.0.to_string());
        audit.execution_status = Some(
            if stopped {
                "stopped"
            } else {
                "needs_attention"
            }
            .into(),
        );
        super::append_team_audit_in_tx(&mut tx, &audit).await?;
    }
    tx.commit()
        .await
        .context("team.governance.stop_record_failed")?;
    Ok(())
}
