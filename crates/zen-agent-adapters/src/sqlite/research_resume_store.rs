use anyhow::{ensure, Context, Result};
use sqlx::{FromRow, SqliteConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, DelegatedResearchScope, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, TaskId,
};
use zen_agent_ports::{ClaimResearchResume, ResearchResumeLease, ResearchRunKey};

use super::{
    delegation_root_store::{close_in_tx, enqueue_ready_resumes, reject_pending},
    research_run_store::resume_binding,
    runtime_event_store::append_runtime_event_on,
    session_store::format_timestamp,
    subagent_plan_store::epoch_us,
    SqliteRuntimeStateStore,
};

pub(super) async fn check(
    store: &SqliteRuntimeStateStore,
    key: &ResearchRunKey,
    policy_digest: &str,
    scope: &DelegatedResearchScope,
    now: OffsetDateTime,
) -> Result<()> {
    let mut tx = store.read_pool.begin().await?;
    let (root, _) = resume_binding(&mut tx, key, Some(epoch_us(now)))
        .await?
        .context("subagent.stale_lease")?;
    let matches: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM delegation_roots
        WHERE root_task_id=? AND policy_digest=? AND web_config_digest=? AND research_digest=?)",
    )
    .bind(root)
    .bind(policy_digest)
    .bind(&scope.web_config_digest)
    .bind(&scope.research_digest)
    .fetch_one(&mut *tx)
    .await?;
    ensure!(matches, "subagent.research_scope_changed");
    Ok(())
}

pub(super) async fn renew(
    store: &SqliteRuntimeStateStore,
    key: &ResearchRunKey,
    now: OffsetDateTime,
    lease_secs: u32,
) -> Result<Option<i64>> {
    ensure!((1..=300).contains(&lease_secs), "subagent.invalid_resume_lease");
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    // The same worker, generation, authority and deadline checks guard dispatch and renewal.
    let Some((root, deadline)) = resume_binding(&mut tx, key, Some(epoch_us(now))).await? else {
        return Ok(None);
    };
    let until = epoch_us(now + Duration::seconds(i64::from(lease_secs))).min(deadline);
    let at = format_timestamp(now)?;
    let task = sqlx::query("UPDATE tasks SET lease_until_us=?,updated_at=? WHERE task_id=?")
        .bind(until).bind(&at).bind(&key.task_id).execute(&mut *tx).await?;
    let request = sqlx::query("UPDATE subagent_resume_requests SET lease_until_us=?,updated_at=?
        WHERE root_task_id=? AND resume_task_id=? AND state='STARTED'")
        .bind(until).bind(&at).bind(root).bind(&key.task_id).execute(&mut *tx).await?;
    ensure!(task.rows_affected() == 1 && request.rows_affected() == 1, "subagent.resume_conflict");
    tx.commit().await?;
    Ok(Some(until))
}

pub(super) async fn publish(
    store: &SqliteRuntimeStateStore,
    key: &ResearchRunKey,
    report: &str,
    now: OffsetDateTime,
) -> Result<i64> {
    let lease = key
        .resume_lease
        .as_ref()
        .context("subagent.resume_unavailable")?;
    ensure!(
        key.child_authority.is_none() && !report.trim().is_empty() && report.len() <= 65_536,
        "subagent.invalid_result"
    );
    let payload_json = serde_json::to_string(&AssistantTurnCompletedPayload {
        task_id: key.task_id.clone(),
        turn_id: key.turn_id.clone(),
        assistant_text: report.to_owned(),
    })?;
    let event_id = Uuid::new_v5(&lease.resume_id, b"assistant-delivery");
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let replay: Option<(i64, String)> = sqlx::query_as(
        "SELECT e.sequence_no, e.payload_json FROM subagent_resume_requests q
         JOIN tasks t ON t.task_id = q.resume_task_id AND t.session_id = q.session_id
         JOIN runtime_events e ON e.event_id = ? AND e.session_id = q.session_id
         WHERE q.resume_id = ? AND q.state = 'COMPLETED' AND q.root_task_id = ?
           AND q.worker_id = ? AND q.lease_generation = ? AND t.lifecycle_state = 'COMPLETED'
           AND t.task_id = ? AND t.turn_id = ? AND t.session_id = ? AND t.owner_id = ? AND t.workspace_id = ?
           AND e.event_kind = 'AssistantTurnCompleted'",
    )
    .bind(event_id.to_string())
    .bind(lease.resume_id.to_string())
    .bind(lease.root_task_id.0.to_string())
    .bind(lease.worker.to_string())
    .bind(lease.generation)
    .bind(&key.task_id)
    .bind(&key.turn_id)
    .bind(&key.session_id)
    .bind(&key.owner_id)
    .bind(&key.workspace_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((sequence, stored_payload)) = replay {
        ensure!(stored_payload == payload_json, "subagent.resume_conflict");
        return Ok(sequence);
    }
    let (root, _) = resume_binding(&mut tx, key, Some(epoch_us(now)))
        .await?
        .context("subagent.stale_lease")?;
    let verified_run: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM research_runs r WHERE r.task_id = ? AND r.root_task_id = ?
           AND r.ended_at IS NOT NULL AND r.model_steps_used > 0)",
    )
    .bind(&key.task_id)
    .bind(&root)
    .fetch_one(&mut *tx)
    .await?;
    ensure!(verified_run, "subagent.resume_report_unverified");

    let event = append_runtime_event_on(
        &mut tx,
        RuntimeEventRecord {
            event_id: RuntimeEventId(event_id),
            session_id: lease.session_id.clone(),
            sequence_no: 0,
            event_kind: RuntimeEventKind::AssistantTurnCompleted,
            payload_json,
            recorded_at: now,
        },
    )
    .await?;
    let at = format_timestamp(now)?;
    sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED',claimed_by=NULL,lease_until_us=NULL,updated_at=? WHERE task_id=?")
        .bind(&at).bind(&key.task_id).execute(&mut *tx).await?;
    sqlx::query("UPDATE subagent_resume_requests SET state='COMPLETED',lease_until_us=NULL,updated_at=? WHERE resume_id=?")
        .bind(&at).bind(lease.resume_id.to_string()).execute(&mut *tx).await?;
    close_in_tx(&mut tx, &root, now, "subagent.merge_completed", &at).await?;
    tx.commit().await?;
    store.notify_runtime_event(super::RuntimeEventNotice::Session(lease.session_id.clone()));
    store.notify_runtime_event(super::RuntimeEventNotice::Task(lease.task_id.clone()));
    Ok(event.sequence_no)
}

#[derive(FromRow)]
struct PendingResume {
    model_profile_id: Option<String>,
    resume_id: String,
    root_task_id: String,
    resume_task_id: Option<String>,
    session_id: String,
    owner_id: String,
    deadline_us: i64,
    attempts: i64,
    lease_generation: i64,
}

pub(super) async fn claim(
    store: &SqliteRuntimeStateStore,
    claim: ClaimResearchResume,
) -> Result<Option<ResearchResumeLease>> {
    ensure!(
        (1..=300).contains(&claim.lease_secs),
        "subagent.invalid_resume_lease"
    );
    let at = format_timestamp(claim.now)?;
    let now = epoch_us(claim.now);
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let pending: Option<PendingResume> = sqlx::query_as(
        "SELECT q.resume_id, q.root_task_id, q.resume_task_id, q.session_id,
                r.owner_id, r.model_profile_id, r.deadline_us, q.attempts, q.lease_generation
         FROM subagent_resume_requests q JOIN authorized_research_roots r
           ON r.root_task_id = q.root_task_id AND r.session_id = q.session_id
         WHERE q.state = 'PENDING' AND q.next_attempt_us <= ? AND q.attempts < 3 AND r.deadline_us > ?
           AND ((q.resume_task_id IS NULL AND EXISTS (
                    SELECT 1 FROM ready_research_merges ready WHERE ready.root_task_id = q.root_task_id))
                OR (r.state = 'MERGING' AND r.merge_task_id = q.resume_task_id))
           AND NOT EXISTS (SELECT 1 FROM interaction_session_reservations reservation WHERE reservation.session_id = q.session_id)
           AND NOT EXISTS (SELECT 1 FROM tasks busy WHERE busy.session_id = q.session_id
             AND busy.task_id IS NOT q.resume_task_id AND busy.lifecycle_state IN
               ('QUEUED','PLANNED','EXECUTING','WAITING_TOOL','WAITING_INTERACTION','WAITING_APPROVAL'))
         ORDER BY r.deadline_us, q.next_attempt_us, q.resume_id LIMIT 1",
    )
    .bind(now)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(pending) = pending else {
        return Ok(None);
    };
    let resume_id = Uuid::parse_str(&pending.resume_id)?;
    let task_id = Uuid::new_v5(&resume_id, b"task");
    let turn_id = Uuid::new_v5(&resume_id, b"turn");
    let task = task_id.to_string();
    if let Some(existing) = &pending.resume_task_id {
        ensure!(existing == &task, "subagent.resume_conflict");
    } else {
        let inserted = sqlx::query(
            "INSERT INTO tasks (task_id,session_id,turn_id,workspace_id,input_text,lifecycle_state,
                                created_at,updated_at,resumed_from_task_id)
             SELECT ?,session_id,?,workspace_id,input_text,'QUEUED',?,?,task_id FROM tasks WHERE task_id = ?",
        )
        .bind(&task)
        .bind(turn_id.to_string())
        .bind(&at)
        .bind(&at)
        .bind(&pending.root_task_id)
        .execute(&mut *tx)
        .await?;
        ensure!(inserted.rows_affected() == 1, "subagent.resume_conflict");
        let assigned = sqlx::query(
            "UPDATE delegation_roots SET state = 'MERGING', merge_task_id = ?, updated_at = ?
             WHERE root_task_id = ? AND state = 'SEALED' AND merge_task_id IS NULL",
        )
        .bind(&task)
        .bind(&at)
        .bind(&pending.root_task_id)
        .execute(&mut *tx)
        .await?;
        ensure!(assigned.rows_affected() == 1, "subagent.resume_conflict");
    }
    let generation = pending.lease_generation + 1;
    let lease_until = epoch_us(claim.now + Duration::seconds(i64::from(claim.lease_secs)))
        .min(pending.deadline_us);
    let worker = claim.worker.to_string();
    let claimed_task = sqlx::query(
        "UPDATE tasks SET claimed_by = ?, lease_generation = ?, lease_until_us = ?, attempt_count = ?, updated_at = ?
         WHERE task_id = ? AND session_id = ? AND turn_id = ? AND owner_id = ? AND resumed_from_task_id = ?
           AND lifecycle_state = 'QUEUED' AND lease_generation = ? AND delegation_stopped_at_us IS NULL",
    )
    .bind(&worker)
    .bind(generation)
    .bind(lease_until)
    .bind(pending.attempts + 1)
    .bind(&at)
    .bind(&task)
    .bind(&pending.session_id)
    .bind(turn_id.to_string())
    .bind(&pending.owner_id)
    .bind(&pending.root_task_id)
    .bind(pending.lease_generation)
    .execute(&mut *tx)
    .await?;
    ensure!(
        claimed_task.rows_affected() == 1,
        "subagent.resume_conflict"
    );
    let claimed_resume = sqlx::query(
        "UPDATE subagent_resume_requests SET state = 'STARTED', resume_task_id = ?, worker_id = ?,
             lease_generation = ?, lease_until_us = ?, attempts = attempts+1, reason = NULL, updated_at = ?
         WHERE resume_id = ? AND state = 'PENDING' AND lease_generation = ?",
    )
    .bind(&task)
    .bind(&worker)
    .bind(generation)
    .bind(lease_until)
    .bind(&at)
    .bind(&pending.resume_id)
    .bind(pending.lease_generation)
    .execute(&mut *tx)
    .await?;
    ensure!(
        claimed_resume.rows_affected() == 1,
        "subagent.resume_conflict"
    );
    let lease = ResearchResumeLease {
        model_profile_id: pending.model_profile_id,
        resume_id,
        root_task_id: TaskId(Uuid::parse_str(&pending.root_task_id)?),
        task_id: TaskId(task_id),
        session_id: SessionId(Uuid::parse_str(&pending.session_id)?),
        turn_id,
        owner_id: Uuid::parse_str(&pending.owner_id)?,
        worker: claim.worker,
        generation,
        lease_until_us: lease_until,
    };
    tx.commit().await?;
    Ok(Some(lease))
}

pub(super) async fn coordinate(
    db: &mut SqliteConnection,
    now: OffsetDateTime,
    at: &str,
    startup: bool,
) -> Result<()> {
    if startup {
        sqlx::query(
            "UPDATE tasks SET lifecycle_state='FAILED',updated_at=?
             WHERE lifecycle_state IN ('EXECUTING','WAITING_TOOL','WAITING_APPROVAL')
               AND lease_until_us IS NULL
               AND task_id IN (SELECT root_task_id FROM authorized_research_roots)",
        )
        .bind(at)
        .execute(&mut *db)
        .await?;
    }
    let departed: Vec<String> = sqlx::query_scalar(
        "UPDATE delegation_roots SET state = 'SEALED', updated_at = ?
         WHERE state = 'OPEN' AND root_task_id IN (
           SELECT r.root_task_id FROM authorized_research_roots r JOIN tasks t ON t.task_id = r.root_task_id
           WHERE t.lifecycle_state IN ('COMPLETED','FAILED') AND r.deadline_us > ?)
         RETURNING root_task_id",
    )
    .bind(at)
    .bind(epoch_us(now))
    .fetch_all(&mut *db)
    .await?;
    for root in departed {
        reject_pending(db, &root, "subagent.root_sealed", at).await?;
    }
    close_delivered_foreground_merges(db, now, at, startup).await?;
    if startup {
        // Startup owns no original foreground turn. A delivered merge has already been closed.
        sqlx::query(
            "UPDATE delegation_roots SET state='SEALED',merge_task_id=NULL,updated_at=?
             WHERE root_task_id IN (
                 SELECT r.root_task_id FROM authorized_research_roots r
                 JOIN tasks t ON t.task_id=r.root_task_id
                 WHERE r.state='MERGING' AND r.merge_task_id=r.root_task_id
                   AND t.lifecycle_state IN ('COMPLETED','FAILED') AND r.deadline_us>?
             )",
        )
        .bind(at)
        .bind(epoch_us(now))
        .execute(&mut *db)
        .await?;
    }
    recover_expired(db, now, at).await?;
    enqueue_ready_resumes(db, now, at).await
}

async fn close_delivered_foreground_merges(
    db: &mut SqliteConnection,
    now: OffsetDateTime,
    at: &str,
    startup: bool,
) -> Result<()> {
    let delivered: Vec<String> = sqlx::query_scalar(
        "SELECT r.root_task_id FROM authorized_research_roots r
         JOIN tasks t ON t.task_id = r.root_task_id
         WHERE r.state = 'MERGING' AND r.merge_task_id = r.root_task_id
           AND t.lifecycle_state IN ('COMPLETED','FAILED')
           AND EXISTS (
               SELECT 1 FROM runtime_events e WHERE e.session_id = r.session_id
                 AND e.event_kind = 'AssistantTurnCompleted'
                 AND CASE WHEN json_valid(e.payload_json) THEN
                     json_extract(e.payload_json, '$.task_id') = r.root_task_id
                     AND json_extract(e.payload_json, '$.turn_id') = t.turn_id
                 END
           )",
    )
    .fetch_all(&mut *db)
    .await?;
    for root in delivered {
        if startup {
            sqlx::query("UPDATE tasks SET lifecycle_state='COMPLETED',updated_at=? WHERE task_id=? AND lifecycle_state='FAILED'")
                .bind(at).bind(&root).execute(&mut *db).await?;
        }
        close_in_tx(db, &root, now, "subagent.merge_completed", at).await?;
    }
    Ok(())
}

#[derive(FromRow)]
struct ExpiredResume {
    resume_id: String,
    root_task_id: String,
    resume_task_id: String,
    lease_generation: i64,
    attempts: i64,
    may_have_dispatched: bool,
}

async fn recover_expired(db: &mut SqliteConnection, now: OffsetDateTime, at: &str) -> Result<()> {
    let expired: Vec<ExpiredResume> = sqlx::query_as(
        "SELECT q.resume_id, q.root_task_id, q.resume_task_id, q.lease_generation, q.attempts,
                (t.lifecycle_state = 'COMPLETED' OR EXISTS (
                    SELECT 1 FROM task_events e WHERE e.task_id = t.task_id
                       AND e.event_kind = 'subagent.dispatch.committed')) AS may_have_dispatched
         FROM subagent_resume_requests q JOIN authorized_research_roots r ON r.root_task_id = q.root_task_id
         JOIN tasks t ON t.task_id = q.resume_task_id AND t.lease_generation = q.lease_generation
         WHERE q.state = 'STARTED' AND q.lease_until_us <= ? AND r.state = 'MERGING'
           AND r.merge_task_id = q.resume_task_id AND r.deadline_us > ?",
    )
    .bind(epoch_us(now))
    .bind(epoch_us(now))
    .fetch_all(&mut *db)
    .await?;
    for resume in expired {
        let reason = if resume.may_have_dispatched {
            Some("subagent.resume_dispatch_unknown")
        } else if resume.attempts >= 3 {
            Some("subagent.resume_retry_exhausted")
        } else {
            None
        };
        sqlx::query(
            "UPDATE subagent_resume_requests SET state = ?, reason = ?, lease_until_us = NULL,
                 worker_id = NULL, next_attempt_us = ?, updated_at = ? WHERE resume_id = ? AND state = 'STARTED'",
        )
        .bind(if reason.is_some() { "FAILED" } else { "PENDING" })
        .bind(reason)
        .bind(epoch_us(now))
        .bind(at)
        .bind(&resume.resume_id)
        .execute(&mut *db)
        .await?;
        sqlx::query(
            "UPDATE tasks SET lifecycle_state = CASE WHEN lifecycle_state = 'COMPLETED' THEN lifecycle_state ELSE ? END,
                 claimed_by = NULL, lease_until_us = NULL, updated_at = ?
             WHERE task_id = ? AND lease_generation = ?",
        )
        .bind(if reason.is_some() { "FAILED" } else { "QUEUED" })
        .bind(at)
        .bind(&resume.resume_task_id)
        .bind(resume.lease_generation)
        .execute(&mut *db)
        .await?;
        if let Some(reason) = reason {
            close_in_tx(db, &resume.root_task_id, now, reason, at).await?;
        }
    }
    Ok(())
}
