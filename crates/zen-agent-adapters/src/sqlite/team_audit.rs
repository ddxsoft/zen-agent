//! Transaction-aware append and current-authority SQL pagination.
use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::{Row, SqliteConnection, SqlitePool};
use zen_agent_domain::{ActorContext, TeamAuditEvent, TeamAuditPage, TeamAuditQuery};
use zen_agent_ports::TeamAuditPort;

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::Executor::execute(&mut *tx, include_str!("team_audit.sql")).await?;
    let approvals: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='scoped_approval_requests_v1')").fetch_one(&mut *tx).await?;
    if approvals {
        sqlx::Executor::execute(&mut *tx, include_str!("team_audit_approvals.sql")).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Fenced control-plane startup only, before accepting operations. An intent
/// proves neither success nor failure; append an unknown outcome, never replay.
pub(super) async fn recover_unfinished(pool: &SqlitePool) -> Result<()> {
    let mut after = String::new();
    loop {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query("SELECT event_id, dedup_key FROM team_audit_events i WHERE event_id>? AND execution_status='intent' AND (dedup_key LIKE 'operation:%:intent' OR dedup_key LIKE 'export:%:intent') AND NOT EXISTS(SELECT 1 FROM team_audit_events o WHERE o.dedup_key=substr(i.dedup_key,1,length(i.dedup_key)-7)||':outcome') ORDER BY event_id LIMIT 100")
            .bind(&after).fetch_all(&mut *tx).await?;
        for row in &rows {
            let id: String = row.try_get("event_id")?;
            sqlx::query("INSERT INTO team_audit_events(event_id,occurred_at,actor_user_id,on_behalf_of_user_id,origin,workspace_id,project_id,session_id,task_id,tool_name,risk_class,policy_outcome,approval_request_id,approved_by_user_id,call_digest,candidate_id,head_sha,artifact_id,execution_status,reason_code,dedup_key) SELECT ?,strftime('%Y-%m-%dT%H:%M:%fZ','now'),actor_user_id,on_behalf_of_user_id,origin,workspace_id,project_id,session_id,task_id,tool_name,risk_class,policy_outcome,approval_request_id,approved_by_user_id,call_digest,candidate_id,head_sha,artifact_id,'needs_review','team.audit.outcome_unknown',substr(dedup_key,1,length(dedup_key)-7)||':outcome' FROM team_audit_events WHERE event_id=? ON CONFLICT(dedup_key) DO NOTHING")
                .bind(uuid::Uuid::new_v4().to_string()).bind(&id).execute(&mut *tx).await?;
            after = id;
        }
        tx.commit().await?;
        if rows.len() < 100 {
            return Ok(());
        }
    }
}

/// Call on the original business transaction's connection. Never acquires a
/// second connection, commits a caller's transaction, or swallows audit failures.
pub async fn append_team_audit_in_tx(
    conn: &mut SqliteConnection,
    event: &TeamAuditEvent,
) -> Result<()> {
    event.validate()?;
    sqlx::query("INSERT INTO team_audit_events(event_id,occurred_at,actor_user_id,on_behalf_of_user_id,origin,workspace_id,project_id,session_id,task_id,tool_name,risk_class,policy_outcome,approval_request_id,approved_by_user_id,call_digest,candidate_id,head_sha,artifact_id,execution_status,duration_ms,reason_code,dedup_key) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(dedup_key) DO NOTHING")
        .bind(&event.event_id)
        .bind(&event.occurred_at)
        .bind(&event.actor_user_id)
        .bind(&event.on_behalf_of_user_id)
        .bind(&event.origin)
        .bind(&event.workspace_id)
        .bind(&event.project_id)
        .bind(&event.session_id)
        .bind(&event.task_id)
        .bind(&event.tool_name)
        .bind(&event.risk_class)
        .bind(&event.policy_outcome)
        .bind(&event.approval_request_id)
        .bind(&event.approved_by_user_id)
        .bind(&event.call_digest)
        .bind(&event.candidate_id)
        .bind(&event.head_sha)
        .bind(&event.artifact_id)
        .bind(&event.execution_status)
        .bind(event.duration_ms)
        .bind(&event.reason_code)
        .bind(&event.dedup_key)
        .execute(conn).await?;
    Ok(())
}

pub(super) async fn append_approval_rejection(
    conn: &mut SqliteConnection,
    actor: Option<&ActorContext>,
    request: &zen_agent_domain::ScopedApprovalRequestId,
    reason: &str,
) -> Result<()> {
    let mut event = TeamAuditEvent::new(actor, reason)?;
    event.approval_request_id = Some(request.to_string());
    event.execution_status = Some("rejected".into());
    event.dedup_key = Some(format!(
        "{reason}:{}:{}",
        request,
        actor
            .map(|a| a.user_id().0.to_string())
            .unwrap_or_else(|| "system".into())
    ));
    append_team_audit_in_tx(conn, &event).await
}

/// Rejection is appended only after a successful COMMIT/ROLLBACK. A failed
/// rollback propagates immediately; never write outside an unknown transaction.
pub(super) async fn finish_approval<T>(
    conn: &mut sqlx::pool::PoolConnection<sqlx::Sqlite>,
    result: Result<T>,
    rejected: bool,
    actor: Option<&ActorContext>,
    request: &zen_agent_domain::ScopedApprovalRequestId,
    reason: &str,
) -> Result<T> {
    let result = match result {
        Ok(value) => {
            sqlx::query("COMMIT").execute(&mut **conn).await?;
            Ok(value)
        }
        Err(error) => {
            sqlx::query("ROLLBACK").execute(&mut **conn).await?;
            Err(error)
        }
    };
    if rejected || result.is_err() {
        append_approval_rejection(conn, actor, request, reason).await?;
    }
    result
}

#[async_trait]
impl TeamAuditPort for SqliteRuntimeStateStore {
    async fn append_detached(&self, event: &TeamAuditEvent) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        append_team_audit_in_tx(&mut conn, event).await
    }

    async fn query_events(
        &self,
        actor: &ActorContext,
        query: &TeamAuditQuery,
    ) -> Result<TeamAuditPage> {
        let query = query.clone().bounded()?;
        let limit = i64::from(query.limit.unwrap_or(100));
        let mut tx = self.pool.begin().await?;
        // The authenticated identity selects the current row. Token role snapshots,
        // project membership and client-supplied scope never grant org audit access.
        let role:Option<String>=sqlx::query_scalar("SELECT org_role FROM team_users WHERE user_id=? AND enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000'")
            .bind(actor.user_id().0.to_string()).fetch_optional(&mut *tx).await?;
        ensure!(role.is_some(), "team.audit.forbidden");
        let (after, through) = if let Some(cursor) = &query.cursor {
            let parts: Vec<_> = cursor.split(':').collect();
            ensure!(parts.len() == 2, "team.audit.invalid_cursor");
            let after = parts[0]
                .parse::<i64>()
                .map_err(|_| anyhow::anyhow!("team.audit.invalid_cursor"))?;
            let through = parts[1]
                .parse::<i64>()
                .map_err(|_| anyhow::anyhow!("team.audit.invalid_cursor"))?;
            ensure!(after >= 0 && through >= after, "team.audit.invalid_cursor");
            (after, through)
        } else {
            (
                0,
                sqlx::query_scalar::<_, i64>(
                    "SELECT COALESCE(MAX(rowid),0) FROM team_audit_events",
                )
                .fetch_one(&mut *tx)
                .await?,
            )
        };
        let rows=sqlx::query(
            "SELECT a.rowid AS sequence,a.* FROM team_audit_events a
             WHERE a.rowid>?1 AND a.rowid<=?2
             AND julianday(a.occurred_at)>=julianday(?3) AND julianday(a.occurred_at)<=julianday(?4)
             AND EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=?5 AND u.enabled=1
                 AND (u.org_role='admin' OR a.actor_user_id=u.user_id OR a.on_behalf_of_user_id=u.user_id))
             AND (?6 IS NULL OR a.project_id=?6) AND (?7 IS NULL OR a.session_id=?7)
             ORDER BY a.rowid LIMIT ?8")
            .bind(after).bind(through).bind(query.from).bind(query.to)
            .bind(actor.user_id().0.to_string()).bind(query.project_id).bind(query.session_id)
            .bind(limit+1).fetch_all(&mut *tx).await?;
        let more = rows.len() > limit as usize;
        let page_rows = &rows[..rows.len().min(limit as usize)];
        let next_cursor = if more {
            page_rows
                .last()
                .map(|r| format!("{}:{through}", r.get::<i64, _>("sequence")))
        } else {
            None
        };
        let events = page_rows
            .iter()
            .map(|row| {
                Ok(TeamAuditEvent {
                    event_id: row.try_get("event_id")?,
                    occurred_at: row.try_get("occurred_at")?,
                    actor_user_id: row.try_get("actor_user_id")?,
                    on_behalf_of_user_id: row.try_get("on_behalf_of_user_id")?,
                    origin: row.try_get("origin")?,
                    workspace_id: row.try_get("workspace_id")?,
                    project_id: row.try_get("project_id")?,
                    session_id: row.try_get("session_id")?,
                    task_id: row.try_get("task_id")?,
                    tool_name: row.try_get("tool_name")?,
                    risk_class: row.try_get("risk_class")?,
                    policy_outcome: row.try_get("policy_outcome")?,
                    approval_request_id: row.try_get("approval_request_id")?,
                    approved_by_user_id: row.try_get("approved_by_user_id")?,
                    call_digest: row.try_get("call_digest")?,
                    candidate_id: row.try_get("candidate_id")?,
                    head_sha: row.try_get("head_sha")?,
                    artifact_id: row.try_get("artifact_id")?,
                    execution_status: row.try_get("execution_status")?,
                    duration_ms: row.try_get("duration_ms")?,
                    reason_code: row.try_get("reason_code")?,
                    dedup_key: row.try_get("dedup_key")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(TeamAuditPage {
            events,
            next_cursor,
        })
    }
}
