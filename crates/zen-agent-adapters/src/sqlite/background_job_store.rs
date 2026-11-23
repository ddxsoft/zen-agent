use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::{Row, Sqlite, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    classify_scheduler_fence_miss, evaluate_expired_lease_recovery,
    validate_scheduler_claim_bounds, AssistantTurnCompletedPayload, BackgroundJobCompletedPayload,
    BackgroundJobExecutionRecord, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, ExpiredLeaseRecoveryDecision, ExpiredLeaseRecoveryInput, RuntimeEventId,
    RuntimeEventKind, RuntimeEventRecord, SchedulerClaim, SchedulerEffectIdempotency,
    SchedulerExecutionState, SchedulerFailureClass, SchedulerMutationOutcome,
    SchedulerRetryDisposition, SchedulerWorkKind, SessionId, TaskEventKind, TaskId,
    TaskLifecycleState, TaskStateChangedPayload, TaskTransitionedPayload,
};
use zen_agent_ports::{
    BackgroundJobClaimRequest, BackgroundJobCompletionRequest, BackgroundJobFailureRequest,
    BackgroundJobLeaseRenewRequest, BackgroundJobPublication, BackgroundJobRecoveryRequest,
    BackgroundJobRecoverySummary, BackgroundJobStorePort, ClaimedBackgroundJob,
};

use super::session_store::{format_lease_timestamp, format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl BackgroundJobStorePort for SqliteRuntimeStateStore {
    async fn create_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        let (execution_state, recovery_note, dead_lettered_at) =
            scheduler_defaults_for_lifecycle(&job.lifecycle_state, job.finished_at);
        sqlx::query(
            r#"
            INSERT INTO background_jobs (
                background_job_id,
                task_id,
                session_id,
                job_type,
                payload_json,
                due_at,
                lifecycle_state,
                output_json,
                last_error,
                created_at,
                updated_at,
                started_at,
                finished_at,
                execution_state,
                attempt_count,
                max_attempts,
                fencing_token,
                dead_lettered_at,
                recovery_note
            )
            VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, 0, 3, 0, ?15, ?16
            )
            "#,
        )
        .bind(job.background_job_id.0.to_string())
        .bind(job.task_id.0.to_string())
        .bind(job.session_id.0.to_string())
        .bind(job.job_type.clone())
        .bind(job.payload_json.clone())
        .bind(format_timestamp(job.due_at)?)
        .bind(job.lifecycle_state.as_str())
        .bind(job.output_json.clone())
        .bind(job.last_error.clone())
        .bind(format_timestamp(job.created_at)?)
        .bind(format_timestamp(job.updated_at)?)
        .bind(job.started_at.map(format_timestamp).transpose()?)
        .bind(job.finished_at.map(format_timestamp).transpose()?)
        .bind(execution_state.as_str())
        .bind(dead_lettered_at.map(format_timestamp).transpose()?)
        .bind(recovery_note)
        .execute(&self.pool)
        .await?;

        Ok(job)
    }

    async fn get_background_job(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobRecord>> {
        let row = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE background_job_id = ?1
            "#,
        )
        .bind(background_job_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_background_job_row).transpose()
    }

    async fn get_background_job_execution(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobExecutionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT background_job_id, execution_state, attempt_count, max_attempts,
                   next_attempt_at, claimed_by, lease_expires_at, last_heartbeat_at,
                   fencing_token, execution_timeout_at, last_error_code, failure_class,
                   dead_lettered_at, recovery_note
            FROM background_jobs
            WHERE background_job_id = ?1
            "#,
        )
        .bind(background_job_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_background_job_execution_row).transpose()
    }

    async fn claim_due_background_jobs(
        &self,
        request: BackgroundJobClaimRequest,
    ) -> Result<Vec<ClaimedBackgroundJob>> {
        validate_scheduler_claim_bounds(
            &request.holder_id,
            request.limit,
            request.max_attempts,
            request.lease_ttl,
            request.execution_timeout,
        )?;
        let lease_expires_at = request.now + request.lease_ttl;
        let execution_timeout_at = request.now + request.execution_timeout;
        let now = format_timestamp(request.now)?;
        let due_before = format_timestamp(request.due_before.min(request.now))?;
        let rows = sqlx::query(
            r#"
            UPDATE background_jobs
            SET lifecycle_state = 'RUNNING',
                execution_state = 'CLAIMED',
                max_attempts = CASE WHEN attempt_count = 0 THEN ?5 ELSE max_attempts END,
                attempt_count = attempt_count + 1,
                next_attempt_at = NULL,
                claimed_by = ?1,
                lease_expires_at = ?3,
                last_heartbeat_at = ?2,
                fencing_token = fencing_token + 1,
                execution_timeout_at = ?4,
                updated_at = ?2
            WHERE background_job_id IN (
                SELECT background_job_id
                FROM background_jobs
                WHERE execution_state IN ('READY', 'RETRY_SCHEDULED')
                  AND attempt_count < max_attempts
                  AND COALESCE(next_attempt_at, due_at) <= ?7
                ORDER BY COALESCE(next_attempt_at, due_at) ASC, background_job_id ASC
                LIMIT ?6
            )
              AND execution_state IN ('READY', 'RETRY_SCHEDULED')
            RETURNING background_job_id, task_id, session_id, job_type, payload_json, due_at,
                      lifecycle_state, output_json, last_error, created_at, updated_at,
                      started_at, finished_at, execution_state, attempt_count, max_attempts,
                      next_attempt_at, claimed_by, lease_expires_at, last_heartbeat_at,
                      fencing_token, execution_timeout_at, last_error_code, failure_class,
                      dead_lettered_at, recovery_note
            "#,
        )
        .bind(&request.holder_id)
        .bind(&now)
        .bind(format_lease_timestamp(lease_expires_at)?)
        .bind(format_lease_timestamp(execution_timeout_at)?)
        .bind(i64::from(request.max_attempts))
        .bind(i64::try_from(request.limit)?)
        .bind(due_before)
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(map_claimed_background_job_row).collect()
    }

    async fn begin_background_job_execution(
        &self,
        claim: SchedulerClaim,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome> {
        if claim.work_kind != SchedulerWorkKind::BackgroundJob {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        let lease_now = format_lease_timestamp(now)?;
        let now = format_timestamp(now)?;
        let result = sqlx::query(
            r#"
            UPDATE background_jobs
            SET execution_state = 'EXECUTING',
                started_at = COALESCE(started_at, ?4),
                updated_at = ?4
            WHERE background_job_id = ?1
              AND EXISTS(SELECT 1 FROM tasks t JOIN sessions s ON s.session_id=t.session_id WHERE t.task_id=background_jobs.task_id AND t.session_id=background_jobs.session_id AND t.owner_id=background_jobs.owner_id AND t.project_id IS background_jobs.project_id AND t.owner_id=s.owner_id AND t.project_id IS s.project_id AND t.workspace_id=s.workspace_id AND s.governance_stop_required=0 AND (t.owner_id='00000000-0000-0000-0000-000000000000' OR EXISTS(SELECT 1 FROM team_users u WHERE u.user_id=t.owner_id AND u.enabled=1)) AND (t.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=t.project_id AND p.enabled=1 AND m.user_id=t.owner_id)))
              AND execution_state = 'CLAIMED'
              AND claimed_by = ?2
              AND fencing_token = ?3
              AND lease_expires_at > ?5
              AND execution_timeout_at > ?5
            "#,
        )
        .bind(&claim.work_id)
        .bind(&claim.holder_id)
        .bind(i64::try_from(claim.fencing_token)?)
        .bind(now)
        .bind(lease_now)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 1 {
            Ok(SchedulerMutationOutcome::Applied)
        } else {
            classify_scheduler_mutation_miss(&self.pool, &claim).await
        }
    }

    async fn renew_background_job_lease(
        &self,
        request: BackgroundJobLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome> {
        if request.claim.work_kind != SchedulerWorkKind::BackgroundJob {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        if request.renewed_until <= request.now {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        let now = format_timestamp(request.now)?;
        let renewed_until = format_lease_timestamp(request.renewed_until)?;
        let result = sqlx::query(
            r#"
            UPDATE background_jobs
            SET lease_expires_at = ?4,
                last_heartbeat_at = ?5,
                updated_at = ?5
            WHERE background_job_id = ?1
              AND execution_state IN ('CLAIMED', 'EXECUTING')
              AND claimed_by = ?2
              AND fencing_token = ?3
              AND lease_expires_at > ?6
              AND execution_timeout_at > ?6
              AND ?4 <= execution_timeout_at
            "#,
        )
        .bind(&request.claim.work_id)
        .bind(&request.claim.holder_id)
        .bind(i64::try_from(request.claim.fencing_token)?)
        .bind(renewed_until)
        .bind(now)
        .bind(format_lease_timestamp(request.now)?)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 1 {
            Ok(SchedulerMutationOutcome::Applied)
        } else {
            classify_scheduler_mutation_miss(&self.pool, &request.claim).await
        }
    }

    async fn complete_background_job(
        &self,
        request: BackgroundJobCompletionRequest,
    ) -> Result<SchedulerMutationOutcome> {
        self.complete_background_job_in_transaction(request, None)
            .await
    }

    async fn complete_background_job_with_publication(
        &self,
        request: BackgroundJobCompletionRequest,
        publication: BackgroundJobPublication,
    ) -> Result<SchedulerMutationOutcome> {
        self.complete_background_job_in_transaction(request, Some(publication))
            .await
    }

    async fn fail_background_job(
        &self,
        request: BackgroundJobFailureRequest,
    ) -> Result<SchedulerMutationOutcome> {
        self.fail_background_job_in_transaction(request, None).await
    }

    async fn fail_background_job_with_publication(
        &self,
        request: BackgroundJobFailureRequest,
        publication: BackgroundJobPublication,
    ) -> Result<SchedulerMutationOutcome> {
        anyhow::ensure!(
            matches!(
                request.retry_disposition,
                SchedulerRetryDisposition::DeadLettered | SchedulerRetryDisposition::NoRetry
            ),
            "terminal publication requires a terminal failure"
        );
        self.fail_background_job_in_transaction(request, Some(publication))
            .await
    }

    async fn recover_expired_background_jobs(
        &self,
        request: BackgroundJobRecoveryRequest,
    ) -> Result<BackgroundJobRecoverySummary> {
        anyhow::ensure!(
            (1..=100).contains(&request.limit),
            "recovery limit must be between 1 and 100"
        );
        let now = format_lease_timestamp(request.now)?;
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, execution_state, attempt_count, max_attempts
            FROM background_jobs
            WHERE execution_state IN ('CLAIMED', 'EXECUTING')
              AND (lease_expires_at <= ?1 OR execution_timeout_at <= ?1)
            ORDER BY CASE
                WHEN lease_expires_at IS NULL THEN execution_timeout_at
                WHEN execution_timeout_at IS NULL THEN lease_expires_at
                WHEN lease_expires_at <= execution_timeout_at THEN lease_expires_at
                ELSE execution_timeout_at
            END ASC,
            background_job_id ASC
            LIMIT ?2
            "#,
        )
        .bind(&now)
        .bind(i64::try_from(request.limit)?)
        .fetch_all(&mut *transaction)
        .await?;

        let mut summary = BackgroundJobRecoverySummary::default();
        for row in rows {
            let background_job_id = row.get::<String, _>("background_job_id");
            let execution_state =
                SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?;
            let attempt_count = u32::try_from(row.get::<i64, _>("attempt_count"))?;
            let max_attempts = u32::try_from(row.get::<i64, _>("max_attempts"))?;
            let decision = evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
                execution_state,
                attempt_count,
                max_attempts,
                effect_idempotency: SchedulerEffectIdempotency::UnknownOrNonIdempotent,
            });
            if apply_expired_background_job_recovery(
                &mut transaction,
                &background_job_id,
                execution_state,
                decision,
                request.now,
            )
            .await?
            {
                match decision {
                    ExpiredLeaseRecoveryDecision::RetryScheduled { .. } => {
                        summary.retry_scheduled_count += 1;
                    }
                    ExpiredLeaseRecoveryDecision::DeadLettered { .. } => {
                        summary.dead_lettered_count += 1;
                    }
                    ExpiredLeaseRecoveryDecision::RecoveryRequired { .. } => {
                        summary.recovery_required_count += 1;
                    }
                    ExpiredLeaseRecoveryDecision::NotRecoverable => {}
                }
            }
        }
        transaction.commit().await?;
        Ok(summary)
    }
    async fn update_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        sqlx::query(
            r#"
            UPDATE background_jobs
            SET task_id = ?2,
                session_id = ?3,
                job_type = ?4,
                payload_json = ?5,
                due_at = ?6,
                lifecycle_state = ?7,
                output_json = ?8,
                last_error = ?9,
                updated_at = ?10,
                started_at = ?11,
                finished_at = ?12,
                execution_state = CASE ?7
                    WHEN 'RUNNING' THEN 'RECOVERY_REQUIRED'
                    WHEN 'SUCCEEDED' THEN 'SUCCEEDED'
                    WHEN 'FAILED' THEN 'DEAD_LETTERED'
                    WHEN 'CANCELED' THEN 'CANCELED'
                    ELSE execution_state
                END,
                recovery_note = CASE
                    WHEN ?7 = 'RUNNING' THEN 'scheduler.recovery.legacy_running_without_lease'
                    ELSE recovery_note
                END,
                dead_lettered_at = CASE
                    WHEN ?7 = 'FAILED' THEN COALESCE(dead_lettered_at, ?12)
                    ELSE dead_lettered_at
                END
            WHERE background_job_id = ?1
            "#,
        )
        .bind(job.background_job_id.0.to_string())
        .bind(job.task_id.0.to_string())
        .bind(job.session_id.0.to_string())
        .bind(job.job_type.clone())
        .bind(job.payload_json.clone())
        .bind(format_timestamp(job.due_at)?)
        .bind(job.lifecycle_state.as_str())
        .bind(job.output_json.clone())
        .bind(job.last_error.clone())
        .bind(format_timestamp(job.updated_at)?)
        .bind(job.started_at.map(format_timestamp).transpose()?)
        .bind(job.finished_at.map(format_timestamp).transpose()?)
        .execute(&self.pool)
        .await?;

        Ok(job)
    }

    async fn list_task_background_jobs(
        &self,
        task_id: &TaskId,
    ) -> Result<Vec<BackgroundJobRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE task_id = ?1
            ORDER BY created_at ASC, background_job_id ASC
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_background_job_row).collect()
    }

    async fn list_runnable_background_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE lifecycle_state = 'PENDING' AND due_at <= ?1
            ORDER BY due_at ASC, background_job_id ASC
            LIMIT ?2
            "#,
        )
        .bind(format_timestamp(now)?)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_background_job_row).collect()
    }

    async fn list_active_background_jobs_for_session_by_type(
        &self,
        session_id: &SessionId,
        job_type: &str,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE session_id = ?1
              AND job_type = ?2
              AND lifecycle_state IN ('PENDING', 'RUNNING')
            ORDER BY created_at ASC, background_job_id ASC
            LIMIT ?3
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(job_type)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_background_job_row).collect()
    }

    async fn get_latest_background_job_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<BackgroundJobRecord>> {
        let row = sqlx::query(
            r#"
            SELECT background_job_id, task_id, session_id, job_type, payload_json, due_at,
                   lifecycle_state, output_json, last_error, created_at, updated_at, started_at,
                   finished_at
            FROM background_jobs
            WHERE session_id = ?1
            ORDER BY created_at DESC, background_job_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_background_job_row).transpose()
    }
}

impl SqliteRuntimeStateStore {
    async fn complete_background_job_in_transaction(
        &self,
        request: BackgroundJobCompletionRequest,
        publication: Option<BackgroundJobPublication>,
    ) -> Result<SchedulerMutationOutcome> {
        if request.claim.work_kind != SchedulerWorkKind::BackgroundJob {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        let completed_at = format_timestamp(request.completed_at)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let result = sqlx::query(
            r#"
            UPDATE background_jobs
            SET lifecycle_state = 'SUCCEEDED',
                execution_state = 'SUCCEEDED',
                output_json = ?4,
                last_error = NULL,
                updated_at = ?5,
                finished_at = ?5,
                next_attempt_at = NULL,
                claimed_by = NULL,
                lease_expires_at = NULL,
                last_heartbeat_at = NULL,
                execution_timeout_at = NULL,
                last_error_code = NULL,
                failure_class = NULL,
                dead_lettered_at = NULL,
                recovery_note = NULL
            WHERE background_job_id = ?1
              AND execution_state = 'EXECUTING'
              AND claimed_by = ?2
              AND fencing_token = ?3
              AND lease_expires_at > ?6
              AND execution_timeout_at > ?6
            "#,
        )
        .bind(&request.claim.work_id)
        .bind(&request.claim.holder_id)
        .bind(i64::try_from(request.claim.fencing_token)?)
        .bind(request.output_json)
        .bind(completed_at)
        .bind(format_lease_timestamp(request.completed_at)?)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() != 1 {
            return classify_scheduler_mutation_miss(&mut *tx, &request.claim).await;
        }
        if let Some(publication) = publication {
            publish_terminal_background_job(
                &mut tx,
                &request.claim,
                BackgroundJobLifecycleState::Succeeded,
                request.completed_at,
                publication,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(SchedulerMutationOutcome::Applied)
    }

    async fn fail_background_job_in_transaction(
        &self,
        request: BackgroundJobFailureRequest,
        publication: Option<BackgroundJobPublication>,
    ) -> Result<SchedulerMutationOutcome> {
        if request.claim.work_kind != SchedulerWorkKind::BackgroundJob {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        anyhow::ensure!(
            request.sanitized_error.len() <= 256,
            "sanitized scheduler error exceeds 256 bytes"
        );
        let failed_at = format_timestamp(request.failed_at)?;
        let fence = i64::try_from(request.claim.fencing_token)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let result = match request.retry_disposition {
            SchedulerRetryDisposition::RetryScheduled => {
                let Some(next_attempt_at) = request.next_attempt_at else {
                    return Ok(SchedulerMutationOutcome::InvalidState);
                };
                if next_attempt_at <= request.failed_at {
                    return Ok(SchedulerMutationOutcome::InvalidState);
                }
                sqlx::query(
                    r#"
                    UPDATE background_jobs
                    SET execution_state = 'RETRY_SCHEDULED',
                        next_attempt_at = ?7,
                        last_error = ?4,
                        last_error_code = ?5,
                        failure_class = ?6,
                        recovery_note = ?8,
                        updated_at = ?9,
                        claimed_by = NULL,
                        lease_expires_at = NULL,
                        last_heartbeat_at = NULL,
                        execution_timeout_at = NULL
                    WHERE background_job_id = ?1
                      AND execution_state IN ('CLAIMED', 'EXECUTING')
                      AND claimed_by = ?2
                      AND fencing_token = ?3
                      AND lease_expires_at > ?10
                      AND execution_timeout_at > ?10
                      AND attempt_count < max_attempts
                    "#,
                )
                .bind(&request.claim.work_id)
                .bind(&request.claim.holder_id)
                .bind(fence)
                .bind(&request.sanitized_error)
                .bind(&request.error_code)
                .bind(request.failure_class.as_str())
                .bind(format_timestamp(next_attempt_at)?)
                .bind(request.recovery_note.as_deref())
                .bind(&failed_at)
                .bind(format_lease_timestamp(request.failed_at)?)
                .execute(&mut *tx)
                .await?
            }
            SchedulerRetryDisposition::DeadLettered | SchedulerRetryDisposition::NoRetry => {
                sqlx::query(
                    r#"
                    UPDATE background_jobs
                    SET lifecycle_state = 'FAILED',
                        execution_state = 'DEAD_LETTERED',
                        next_attempt_at = NULL,
                        last_error = ?4,
                        last_error_code = ?5,
                        failure_class = ?6,
                        recovery_note = ?7,
                        updated_at = ?8,
                        finished_at = ?8,
                        dead_lettered_at = ?8,
                        claimed_by = NULL,
                        lease_expires_at = NULL,
                        last_heartbeat_at = NULL,
                        execution_timeout_at = NULL
                    WHERE background_job_id = ?1
                      AND execution_state IN ('CLAIMED', 'EXECUTING')
                      AND claimed_by = ?2
                      AND fencing_token = ?3
                      AND lease_expires_at > ?9
                      AND execution_timeout_at > ?9
                    "#,
                )
                .bind(&request.claim.work_id)
                .bind(&request.claim.holder_id)
                .bind(fence)
                .bind(&request.sanitized_error)
                .bind(&request.error_code)
                .bind(request.failure_class.as_str())
                .bind(request.recovery_note.as_deref())
                .bind(&failed_at)
                .bind(format_lease_timestamp(request.failed_at)?)
                .execute(&mut *tx)
                .await?
            }
            SchedulerRetryDisposition::RecoveryRequired => {
                sqlx::query(
                    r#"
                    UPDATE background_jobs
                    SET execution_state = 'RECOVERY_REQUIRED',
                        next_attempt_at = NULL,
                        last_error = ?4,
                        last_error_code = ?5,
                        failure_class = ?6,
                        recovery_note = ?7,
                        updated_at = ?8,
                        claimed_by = NULL,
                        lease_expires_at = NULL,
                        last_heartbeat_at = NULL,
                        execution_timeout_at = NULL
                    WHERE background_job_id = ?1
                      AND execution_state IN ('CLAIMED', 'EXECUTING')
                      AND claimed_by = ?2
                      AND fencing_token = ?3
                      AND lease_expires_at > ?9
                      AND execution_timeout_at > ?9
                    "#,
                )
                .bind(&request.claim.work_id)
                .bind(&request.claim.holder_id)
                .bind(fence)
                .bind(&request.sanitized_error)
                .bind(&request.error_code)
                .bind(request.failure_class.as_str())
                .bind(request.recovery_note.as_deref())
                .bind(&failed_at)
                .bind(format_lease_timestamp(request.failed_at)?)
                .execute(&mut *tx)
                .await?
            }
        };
        if result.rows_affected() != 1 {
            return classify_scheduler_mutation_miss(&mut *tx, &request.claim).await;
        }
        if let Some(publication) = publication {
            publish_terminal_background_job(
                &mut tx,
                &request.claim,
                BackgroundJobLifecycleState::Failed,
                request.failed_at,
                publication,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(SchedulerMutationOutcome::Applied)
    }
}

async fn publish_terminal_background_job(
    connection: &mut SqliteConnection,
    claim: &SchedulerClaim,
    outcome: BackgroundJobLifecycleState,
    now: OffsetDateTime,
    publication: BackgroundJobPublication,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT b.task_id, b.session_id, t.lifecycle_state
         FROM background_jobs b JOIN tasks t ON t.task_id=b.task_id AND t.session_id=b.session_id
         WHERE b.background_job_id=?",
    )
    .bind(&claim.work_id)
    .fetch_one(&mut *connection)
    .await?;
    let task_id: String = row.get("task_id");
    let session_id = SessionId(Uuid::parse_str(row.get("session_id"))?);
    if let Some(next) = publication.task_state {
        let previous: &str = row.get("lifecycle_state");
        let reason = match (&next, previous) {
            (TaskLifecycleState::Completed, "EXECUTING") => "background job completed",
            (TaskLifecycleState::Failed, "PLANNED" | "EXECUTING") => "background job failed",
            _ => anyhow::bail!("background job task state changed before terminal publication"),
        };
        if let Some(assistant_text) = publication.assistant_text {
            publish_background_event(
                connection,
                &session_id,
                RuntimeEventKind::AssistantTurnCompleted,
                now,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: task_id.clone(),
                    turn_id: String::new(),
                    assistant_text,
                })?,
            )
            .await?;
        }
        let updated_at = format_timestamp(now)?;
        let updated = sqlx::query(
            "UPDATE tasks SET lifecycle_state=?2,updated_at=?3 WHERE task_id=?1 AND lifecycle_state=?4",
        )
        .bind(&task_id)
        .bind(next.as_str())
        .bind(&updated_at)
        .bind(previous)
        .execute(&mut *connection)
        .await?;
        anyhow::ensure!(
            updated.rows_affected() == 1,
            "background job task state changed before terminal publication"
        );
        sqlx::query(
            "INSERT INTO task_events(event_id,task_id,sequence_no,event_kind,payload_json,recorded_at)
             SELECT ?1,?2,COALESCE(MAX(sequence_no),0)+1,?3,?4,?5 FROM task_events WHERE task_id=?2",
        )
        .bind(Uuid::new_v4().to_string()).bind(&task_id).bind(TaskEventKind::TaskTransitioned.as_str())
        .bind(serde_json::to_string(&TaskTransitionedPayload {
            from_state: previous.to_owned(), to_state: next.as_str().to_owned(), reason: reason.to_owned(),
        })?).bind(updated_at).execute(&mut *connection).await?;
        publish_background_event(
            connection,
            &session_id,
            RuntimeEventKind::TaskStateChanged,
            now,
            serde_json::to_string(&TaskStateChangedPayload {
                task_id,
                from_state: previous.to_owned(),
                to_state: next.as_str().to_owned(),
                reason: reason.to_owned(),
            })?,
        )
        .await?;
    }
    publish_background_event(
        connection,
        &session_id,
        RuntimeEventKind::BackgroundJobCompleted,
        now,
        serde_json::to_string(&BackgroundJobCompletedPayload {
            background_job_id: claim.work_id.clone(),
            outcome: outcome.as_str().to_owned(),
            output_json: publication.audit_output_json,
        })?,
    )
    .await
}

async fn publish_background_event(
    connection: &mut SqliteConnection,
    session_id: &SessionId,
    event_kind: RuntimeEventKind,
    recorded_at: OffsetDateTime,
    payload_json: String,
) -> Result<()> {
    super::runtime_event_store::append_runtime_event_on(
        connection,
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 0,
            event_kind,
            recorded_at,
            payload_json,
        },
    )
    .await?;
    Ok(())
}

async fn classify_scheduler_mutation_miss<'e>(
    executor: impl sqlx::Executor<'e, Database = Sqlite>,
    claim: &SchedulerClaim,
) -> Result<SchedulerMutationOutcome> {
    let row = sqlx::query(
        r#"
        SELECT execution_state, claimed_by, fencing_token
        FROM background_jobs
        WHERE background_job_id = ?1
        "#,
    )
    .bind(&claim.work_id)
    .fetch_optional(executor)
    .await?;
    let Some(row) = row else {
        return Ok(SchedulerMutationOutcome::NotFound);
    };
    let claimed_by = row.get::<Option<String>, _>("claimed_by");
    let fencing_token = u64::try_from(row.get::<i64, _>("fencing_token"))?;
    Ok(classify_scheduler_fence_miss(
        claimed_by.as_deref(),
        fencing_token,
        &claim.holder_id,
        claim.fencing_token,
    ))
}

fn map_claimed_background_job_row(row: &sqlx::sqlite::SqliteRow) -> Result<ClaimedBackgroundJob> {
    let background_job_id =
        BackgroundJobId(Uuid::parse_str(row.get::<&str, _>("background_job_id"))?);
    let attempt_no = u32::try_from(row.get::<i64, _>("attempt_count"))?;
    let fencing_token = u64::try_from(row.get::<i64, _>("fencing_token"))?;
    let holder_id = row
        .get::<Option<String>, _>("claimed_by")
        .ok_or_else(|| anyhow!("claimed background job is missing holder"))?;
    let lease_expires_at = row
        .get::<Option<String>, _>("lease_expires_at")
        .as_deref()
        .map(parse_timestamp)
        .transpose()?
        .ok_or_else(|| anyhow!("claimed background job is missing lease expiry"))?;
    let execution = BackgroundJobExecutionRecord {
        background_job_id: background_job_id.clone(),
        execution_state: SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?,
        attempt_count: attempt_no,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        next_attempt_at: parse_optional_timestamp(row, "next_attempt_at")?,
        claimed_by: Some(holder_id.clone()),
        lease_expires_at: Some(lease_expires_at),
        last_heartbeat_at: parse_optional_timestamp(row, "last_heartbeat_at")?,
        fencing_token,
        execution_timeout_at: parse_optional_timestamp(row, "execution_timeout_at")?,
        last_error_code: row.get("last_error_code"),
        failure_class: row
            .get::<Option<String>, _>("failure_class")
            .as_deref()
            .map(SchedulerFailureClass::parse)
            .transpose()?,
        dead_lettered_at: parse_optional_timestamp(row, "dead_lettered_at")?,
        recovery_note: row.get("recovery_note"),
    };
    Ok(ClaimedBackgroundJob {
        job: BackgroundJobRecord {
            background_job_id: background_job_id.clone(),
            task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
            session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
            job_type: row.get("job_type"),
            payload_json: row.get("payload_json"),
            due_at: parse_timestamp(row.get::<&str, _>("due_at"))?,
            lifecycle_state: parse_background_job_lifecycle_state(
                row.get::<&str, _>("lifecycle_state"),
            )?,
            output_json: row.get("output_json"),
            last_error: row.get("last_error"),
            created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
            updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
            started_at: parse_optional_timestamp(row, "started_at")?,
            finished_at: parse_optional_timestamp(row, "finished_at")?,
        },
        claim: SchedulerClaim {
            work_kind: SchedulerWorkKind::BackgroundJob,
            work_id: background_job_id.0.to_string(),
            holder_id,
            attempt_no,
            lease_expires_at,
            fencing_token,
        },
        execution,
    })
}

fn scheduler_defaults_for_lifecycle(
    lifecycle_state: &BackgroundJobLifecycleState,
    finished_at: Option<OffsetDateTime>,
) -> (
    SchedulerExecutionState,
    Option<&'static str>,
    Option<OffsetDateTime>,
) {
    match lifecycle_state {
        BackgroundJobLifecycleState::Pending => (SchedulerExecutionState::Ready, None, None),
        BackgroundJobLifecycleState::Running => (
            SchedulerExecutionState::RecoveryRequired,
            Some("scheduler.recovery.legacy_running_without_lease"),
            None,
        ),
        BackgroundJobLifecycleState::Succeeded => (SchedulerExecutionState::Succeeded, None, None),
        BackgroundJobLifecycleState::Failed => {
            (SchedulerExecutionState::DeadLettered, None, finished_at)
        }
        BackgroundJobLifecycleState::Canceled => (SchedulerExecutionState::Canceled, None, None),
    }
}

fn map_background_job_execution_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<BackgroundJobExecutionRecord> {
    Ok(BackgroundJobExecutionRecord {
        background_job_id: BackgroundJobId(Uuid::parse_str(
            row.get::<&str, _>("background_job_id"),
        )?),
        execution_state: SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?,
        attempt_count: u32::try_from(row.get::<i64, _>("attempt_count"))?,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        next_attempt_at: parse_optional_timestamp(&row, "next_attempt_at")?,
        claimed_by: row.get("claimed_by"),
        lease_expires_at: parse_optional_timestamp(&row, "lease_expires_at")?,
        last_heartbeat_at: parse_optional_timestamp(&row, "last_heartbeat_at")?,
        fencing_token: u64::try_from(row.get::<i64, _>("fencing_token"))?,
        execution_timeout_at: parse_optional_timestamp(&row, "execution_timeout_at")?,
        last_error_code: row.get("last_error_code"),
        failure_class: row
            .get::<Option<String>, _>("failure_class")
            .as_deref()
            .map(SchedulerFailureClass::parse)
            .transpose()?,
        dead_lettered_at: parse_optional_timestamp(&row, "dead_lettered_at")?,
        recovery_note: row.get("recovery_note"),
    })
}

fn parse_optional_timestamp(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Result<Option<OffsetDateTime>> {
    row.get::<Option<String>, _>(column)
        .as_deref()
        .map(parse_timestamp)
        .transpose()
}

fn map_background_job_row(row: sqlx::sqlite::SqliteRow) -> Result<BackgroundJobRecord> {
    Ok(BackgroundJobRecord {
        background_job_id: BackgroundJobId(Uuid::parse_str(
            row.get::<&str, _>("background_job_id"),
        )?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        job_type: row.get("job_type"),
        payload_json: row.get("payload_json"),
        due_at: parse_timestamp(row.get::<&str, _>("due_at"))?,
        lifecycle_state: parse_background_job_lifecycle_state(
            row.get::<&str, _>("lifecycle_state"),
        )?,
        output_json: row.get("output_json"),
        last_error: row.get("last_error"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
        started_at: row
            .get::<Option<String>, _>("started_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
        finished_at: row
            .get::<Option<String>, _>("finished_at")
            .as_deref()
            .map(parse_timestamp)
            .transpose()?,
    })
}

pub(crate) fn parse_background_job_lifecycle_state(
    value: &str,
) -> Result<BackgroundJobLifecycleState> {
    match value {
        "PENDING" => Ok(BackgroundJobLifecycleState::Pending),
        "RUNNING" => Ok(BackgroundJobLifecycleState::Running),
        "SUCCEEDED" => Ok(BackgroundJobLifecycleState::Succeeded),
        "FAILED" => Ok(BackgroundJobLifecycleState::Failed),
        "CANCELED" => Ok(BackgroundJobLifecycleState::Canceled),
        _ => Err(anyhow!("unknown background job lifecycle_state: {value}")),
    }
}

pub(super) async fn apply_expired_background_job_recovery(
    connection: &mut sqlx::SqliteConnection,
    id: &str,
    expected_state: SchedulerExecutionState,
    decision: zen_agent_domain::ExpiredLeaseRecoveryDecision,
    now: OffsetDateTime,
) -> Result<bool> {
    let lease_now = format_lease_timestamp(now)?;
    let now = format_timestamp(now)?;
    let result = match decision {
        ExpiredLeaseRecoveryDecision::RetryScheduled { reason } => {
            sqlx::query(
                r#"
            UPDATE background_jobs
            SET execution_state = 'RETRY_SCHEDULED',
                next_attempt_at = ?2,
                last_error_code = 'scheduler.lease.expired',
                failure_class = 'LEASE_LOST',
                recovery_note = ?3,
                updated_at = ?2,
                claimed_by = NULL,
                lease_expires_at = NULL,
                last_heartbeat_at = NULL,
                execution_timeout_at = NULL
            WHERE background_job_id = ?1
              AND execution_state = ?4
              AND (lease_expires_at <= ?5 OR execution_timeout_at <= ?5)
            "#,
            )
            .bind(id)
            .bind(&now)
            .bind(reason.as_str())
            .bind(expected_state.as_str())
            .bind(&lease_now)
            .execute(&mut *connection)
            .await?
        }
        ExpiredLeaseRecoveryDecision::DeadLettered { reason } => {
            sqlx::query(
                r#"
            UPDATE background_jobs
            SET lifecycle_state = 'FAILED',
                execution_state = 'DEAD_LETTERED',
                next_attempt_at = NULL,
                last_error = 'background job lease expired before effect',
                last_error_code = 'scheduler.lease.expired',
                failure_class = 'LEASE_LOST',
                recovery_note = ?3,
                updated_at = ?2,
                finished_at = ?2,
                dead_lettered_at = ?2,
                claimed_by = NULL,
                lease_expires_at = NULL,
                last_heartbeat_at = NULL,
                execution_timeout_at = NULL
            WHERE background_job_id = ?1
              AND execution_state = ?4
              AND (lease_expires_at <= ?5 OR execution_timeout_at <= ?5)
            "#,
            )
            .bind(id)
            .bind(&now)
            .bind(reason.as_str())
            .bind(expected_state.as_str())
            .bind(&lease_now)
            .execute(&mut *connection)
            .await?
        }
        ExpiredLeaseRecoveryDecision::RecoveryRequired { reason } => {
            sqlx::query(
                r#"
            UPDATE background_jobs
            SET execution_state = 'RECOVERY_REQUIRED',
                next_attempt_at = NULL,
                last_error = 'background job outcome is unknown after lease expiry',
                last_error_code = 'scheduler.execution.outcome_unknown',
                failure_class = 'OUTCOME_UNKNOWN',
                recovery_note = ?3,
                updated_at = ?2,
                claimed_by = NULL,
                lease_expires_at = NULL,
                last_heartbeat_at = NULL,
                execution_timeout_at = NULL
            WHERE background_job_id = ?1
              AND execution_state = ?4
              AND (lease_expires_at <= ?5 OR execution_timeout_at <= ?5)
            "#,
            )
            .bind(id)
            .bind(&now)
            .bind(reason.as_str())
            .bind(expected_state.as_str())
            .bind(&lease_now)
            .execute(&mut *connection)
            .await?
        }
        ExpiredLeaseRecoveryDecision::NotRecoverable => return Ok(false),
    };
    Ok(result.rows_affected() == 1)
}
