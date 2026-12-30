use anyhow::{ensure, Result};
use sqlx::{Row, SqliteConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{ResearchBudget, TaskId};
use zen_agent_ports::{DelegationParent, NewResearchRoot};

use super::{
    session_store::format_timestamp,
    subagent_plan_store::{decide, epoch_us, notify_parent},
    SqliteRuntimeStateStore,
};

pub(super) async fn open(store: &SqliteRuntimeStateStore, request: NewResearchRoot) -> Result<()> {
    let root = request.parent.task_id.0.to_string();
    let session = request.parent.session_id.0.to_string();
    let owner = request.parent.owner_id.to_string();
    let now = epoch_us(request.now);
    let at = format_timestamp(request.now)?;
    ensure!(
        request.deadline_us > now && request.deadline_us <= epoch_us(request.now + Duration::minutes(30))
            && request.parent_limit.model_steps == ResearchBudget::PARENT.model_steps
            && request.parent_limit.input_tokens > 0 && request.parent_limit.output_tokens > 0
            && [&request.policy_digest, &request.web_config_digest, &request.research_digest]
                .into_iter().all(|digest| !digest.trim().is_empty() && digest.len() <= 256),
        "subagent.invalid_research_root"
    );
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let permitted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM tasks t JOIN sessions s ON s.session_id=t.session_id
          WHERE t.task_id=?1 AND t.session_id=?2 AND t.turn_id=?3
            AND t.owner_id=?4 AND s.owner_id=?4 AND t.workspace_id=?5 AND s.workspace_id=?5
            AND t.project_id IS ?6 AND s.project_id IS ?6
            AND t.subagent_preset='web_research' AND t.resumed_from_task_id IS NULL
            AND t.delegation_stopped_at_us IS NULL
            AND t.lifecycle_state IN ('QUEUED','PLANNED','EXECUTING','WAITING_TOOL')
            AND s.session_kind='user' AND s.lifecycle_state='IDLE' AND s.governance_stop_required=0
            AND (?4='00000000-0000-0000-0000-000000000000' OR (
               EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=?4 AND u.enabled=1)
               AND (?6 IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m USING(project_id)
                    WHERE p.project_id=?6 AND m.user_id=?4 AND p.enabled=1)))))"
    ).bind(&root).bind(&session).bind(request.parent.turn_id.to_string()).bind(&owner)
        .bind(&request.workspace_id).bind(&request.project_id).fetch_one(&mut *tx).await?;
    ensure!(permitted, "subagent.not_found_or_forbidden");
    sqlx::query(
        "INSERT INTO delegation_roots (root_task_id,session_id,owner_id,project_id,workspace_id,state,
          policy_digest,web_config_digest,research_digest,model_profile_id,deadline_us,created_at,updated_at)
         VALUES (?,?,?,?,?,'OPEN',?,?,?,?,?,?,?) ON CONFLICT(root_task_id) DO NOTHING"
    ).bind(&root).bind(&session).bind(&owner).bind(&request.project_id).bind(&request.workspace_id)
        .bind(&request.policy_digest).bind(&request.web_config_digest).bind(&request.research_digest)
        .bind(&request.model_profile_id)
        .bind(request.deadline_us).bind(&at).bind(&at).execute(&mut *tx).await?;
    let row = sqlx::query("SELECT * FROM delegation_roots WHERE root_task_id=?")
        .bind(&root).fetch_one(&mut *tx).await?;
    ensure!(
        row.get::<&str, _>("state") == "OPEN"
            && row.get::<&str, _>("session_id") == session
            && row.get::<&str, _>("owner_id") == owner
            && row.get::<Option<String>, _>("project_id") == request.project_id
            && row.get::<&str, _>("workspace_id") == request.workspace_id
            && row.get::<&str, _>("policy_digest") == request.policy_digest
            && row.get::<&str, _>("web_config_digest") == request.web_config_digest
            && row.get::<&str, _>("research_digest") == request.research_digest
            && row.get::<Option<String>, _>("model_profile_id") == request.model_profile_id
            && row.get::<i64, _>("deadline_us") == request.deadline_us,
        "subagent.research_root_conflict"
    );
    // Parent allocation exists before W2 and never replenishes on replay.
    for (dimension, value) in ResearchBudget::PARENT.dimensions().map(|(name, n)| (name, u64::from(n)))
        .into_iter().chain([
            ("input_tokens", request.parent_limit.input_tokens),
            ("output_tokens", request.parent_limit.output_tokens),
        ])
    {
        let value = i64::try_from(value)?;
        sqlx::query("INSERT INTO subagent_budget_reservations
            (reservation_id,root_task_id,child_task_id,dimension,reserved,state,created_at,updated_at)
            VALUES (?, ?, NULL, ?, ?, 'RESERVED', ?, ?)
            ON CONFLICT(root_task_id,dimension) WHERE child_task_id IS NULL DO NOTHING")
            .bind(Uuid::new_v4().to_string()).bind(&root).bind(dimension).bind(value).bind(&at).bind(&at)
            .execute(&mut *tx).await?;
        let reserved: i64 = sqlx::query_scalar("SELECT reserved FROM subagent_budget_reservations
            WHERE root_task_id=? AND child_task_id IS NULL AND dimension=? AND state='RESERVED'")
            .bind(&root).bind(dimension).fetch_one(&mut *tx).await?;
        ensure!(reserved == value, "subagent.research_root_conflict");
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn reject_pending(
    db: &mut SqliteConnection, root: &str, reason: &str, at: &str,
) -> Result<()> {
    let rows = sqlx::query("SELECT plan_id,expires_at_us FROM delegated_task_plans
        WHERE parent_task_id=? AND request_key IS NOT NULL AND state='drafted'")
        .bind(root).fetch_all(&mut *db).await?;
    for row in rows {
        decide(db, Uuid::parse_str(row.get("plan_id"))?, root, None, reason, reason,
            row.get("expires_at_us"), at).await?;
    }
    Ok(())
}

pub(super) async fn seal(store: &SqliteRuntimeStateStore, root: &TaskId, now: OffsetDateTime) -> Result<()> {
    let id = root.0.to_string();
    let at = format_timestamp(now)?;
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let state: String = sqlx::query_scalar("SELECT state FROM delegation_roots WHERE root_task_id=?")
        .bind(&id).fetch_one(&mut *tx).await?;
    if state == "MERGING" {
        tx.commit().await?;
        return Ok(());
    }
    ensure!(state == "OPEN" || state == "SEALED", "subagent.research_root_conflict");
    sqlx::query("UPDATE delegation_roots SET state='SEALED',updated_at=? WHERE root_task_id=? AND state='OPEN'")
        .bind(&at).bind(&id).execute(&mut *tx).await?;
    reject_pending(&mut tx, &id, "subagent.root_sealed", &at).await?;
    tx.commit().await?;
    notify_parent(store, root.clone()).await;
    Ok(())
}

pub(super) async fn claim_foreground_merge(
    store: &SqliteRuntimeStateStore,
    parent: &DelegationParent,
    now: OffsetDateTime,
) -> Result<bool> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let root = parent.task_id.0.to_string();
    let authorized: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM authorized_research_roots r JOIN tasks t ON t.task_id = r.root_task_id
         WHERE r.root_task_id = ? AND r.session_id = ? AND r.owner_id = ? AND t.turn_id = ?
           AND t.resumed_from_task_id IS NULL AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL')
           AND r.deadline_us > ?)",
    )
    .bind(&root)
    .bind(parent.session_id.0.to_string())
    .bind(parent.owner_id.to_string())
    .bind(parent.turn_id.to_string())
    .bind(epoch_us(now))
    .fetch_one(&mut *tx)
    .await?;
    if !authorized {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE delegation_roots SET state = 'MERGING', merge_task_id = root_task_id, updated_at = ?
         WHERE root_task_id = ? AND root_task_id IN (SELECT root_task_id FROM ready_research_merges)
           AND NOT EXISTS (SELECT 1 FROM subagent_resume_requests WHERE root_task_id = ?)",
    )
    .bind(format_timestamp(now)?)
    .bind(&root)
    .bind(&root)
    .execute(&mut *tx)
    .await?;
    let claimed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM delegation_roots WHERE root_task_id = ?
                       AND state = 'MERGING' AND merge_task_id = root_task_id)",
    )
    .bind(&root)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(claimed)
}

pub(super) async fn enqueue_ready_resumes(
    db: &mut SqliteConnection,
    now: OffsetDateTime,
    at: &str,
) -> Result<()> {
    let roots: Vec<(String, String)> = sqlx::query_as(
        "SELECT r.root_task_id, r.session_id FROM ready_research_merges r
         JOIN tasks t ON t.task_id = r.root_task_id
         WHERE r.deadline_us > ? AND t.lifecycle_state IN ('COMPLETED','FAILED')
           AND NOT EXISTS (SELECT 1 FROM subagent_resume_requests q WHERE q.root_task_id = r.root_task_id)",
    )
    .bind(epoch_us(now))
    .fetch_all(&mut *db)
    .await?;
    for (root, session) in roots {
        let resume_id = Uuid::new_v5(&Uuid::parse_str(&root)?, b"subagent-research-resume");
        sqlx::query(
            "INSERT INTO subagent_resume_requests
                (resume_id, root_task_id, session_id, state, next_attempt_us, created_at, updated_at)
             VALUES (?,?,?,'PENDING',?,?,?) ON CONFLICT(root_task_id) DO NOTHING",
        )
        .bind(resume_id.to_string())
        .bind(root)
        .bind(session)
        .bind(epoch_us(now))
        .bind(at)
        .bind(at)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

pub(super) async fn close_in_tx(
    db: &mut SqliteConnection,
    root: &str,
    now: OffsetDateTime,
    reason: &str,
    at: &str,
) -> Result<()> {
    sqlx::query("UPDATE delegation_roots SET state='CLOSED',close_reason=?,updated_at=?
        WHERE root_task_id=? AND state<>'CLOSED'")
        .bind(reason).bind(at).bind(root).execute(&mut *db).await?;
    sqlx::query("UPDATE delegated_research_credentials SET state='REVOKED',revoked_at_us=?,revoke_reason=?,updated_at=?
        WHERE root_task_id=? AND state='ACTIVE'")
        .bind(epoch_us(now)).bind(reason).bind(at).bind(root).execute(&mut *db).await?;
    sqlx::query("UPDATE tasks SET lifecycle_state='CANCELED',claimed_by=NULL,lease_until_us=NULL,
          delegation_stopped_at_us=COALESCE(delegation_stopped_at_us,?),updated_at=?
        WHERE task_id IN (SELECT resume_task_id FROM subagent_resume_requests
          WHERE root_task_id=? AND state IN ('PENDING','STARTED'))
          AND lifecycle_state NOT IN ('COMPLETED','FAILED','CANCELED')")
        .bind(epoch_us(now)).bind(at).bind(root).execute(&mut *db).await?;
    sqlx::query("UPDATE subagent_resume_requests SET state='CANCELED',reason=?,updated_at=?,lease_until_us=NULL,worker_id=NULL
        WHERE root_task_id=? AND state IN ('PENDING','STARTED')")
        .bind(reason).bind(at).bind(root).execute(&mut *db).await?;
    sqlx::query("UPDATE subagent_budget_reservations SET state='RELEASED',updated_at=?
        WHERE root_task_id=? AND state='RESERVED'")
        .bind(at).bind(root).execute(&mut *db).await?;
    // Release only unissued holds and retain consumed units for ambiguous sends.
    sqlx::query("UPDATE research_run_parts SET state='released' WHERE state='reserved'
        AND task_id IN (SELECT task_id FROM research_runs WHERE root_task_id=?)")
        .bind(root).execute(&mut *db).await?;
    sqlx::query("UPDATE research_runs SET reserved_units=0,ended_at=COALESCE(ended_at,?) WHERE root_task_id=?")
        .bind(now.unix_timestamp()).bind(root).execute(&mut *db).await?;
    Ok(())
}
