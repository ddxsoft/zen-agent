use anyhow::Result;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::{Row, Sqlite, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    evaluate_expired_lease_recovery, ExpiredLeaseRecoveryDecision, ExpiredLeaseRecoveryInput,
    SchedulerEffectIdempotency, SchedulerExecutionState, SchedulerFailureClass,
    SchedulerOperationResultCode, SchedulerOperatorAction, SchedulerRecoveryReasonCode,
    SchedulerRetryDisposition, SchedulerWorkKind, SchedulerWorkRef,
};
use zen_agent_ports::{
    validate_scheduler_operator_reason, validate_scheduler_queue_limit, SchedulerMutationRequest,
    SchedulerMutationResult, SchedulerOperationalRecord, SchedulerOperationsStorePort,
    SchedulerQueueMetricsRecord, SchedulerQueueQuery, SchedulerRecoveryPreviewCandidate,
    SchedulerRecoveryPreviewRequest,
};

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

const OPERATIONAL_SELECT: &str = r#"
SELECT * FROM (
    SELECT 'BACKGROUND_JOB' AS work_kind,
           background_job_id AS work_id,
           execution_state,
           lifecycle_state AS business_state_code,
           NULL AS action_state_code,
           COALESCE(next_attempt_at, due_at) AS effective_due_at,
           attempt_count,
           max_attempts,
           lease_expires_at,
           last_heartbeat_at,
           last_error_code,
           failure_class,
           recovery_note AS recovery_note_code,
           NULL AS safe_summary,
           updated_at
    FROM background_jobs
    UNION ALL
    SELECT 'SCHEDULED_AUTOMATION' AS work_kind,
           scheduled_automation_run_id AS work_id,
           execution_state,
           state AS business_state_code,
           action_state AS action_state_code,
           COALESCE(next_attempt_at, created_at) AS effective_due_at,
           attempt_count,
           max_attempts,
           lease_expires_at,
           last_heartbeat_at,
           last_error_code,
           failure_class,
           recovery_note AS recovery_note_code,
           action_summary AS safe_summary,
           updated_at
    FROM scheduled_automation_runs
)
"#;

#[async_trait]
impl SchedulerOperationsStorePort for SqliteRuntimeStateStore {
    async fn scheduler_queue_metrics(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerQueueMetricsRecord> {
        let now_text = format_timestamp(now)?;
        let sql = format!(
            "SELECT \
             SUM(CASE WHEN execution_state = 'READY' AND effective_due_at <= ?1 THEN 1 ELSE 0 END) AS due_count, \
             SUM(CASE WHEN execution_state IN ('CLAIMED','EXECUTING') THEN 1 ELSE 0 END) AS running_count, \
             SUM(CASE WHEN execution_state = 'RETRY_SCHEDULED' THEN 1 ELSE 0 END) AS retry_count, \
             SUM(CASE WHEN execution_state = 'RECOVERY_REQUIRED' THEN 1 ELSE 0 END) AS recovery_count, \
             SUM(CASE WHEN execution_state = 'DEAD_LETTERED' THEN 1 ELSE 0 END) AS dead_count, \
             MIN(CASE WHEN execution_state IN ('READY','RETRY_SCHEDULED') AND effective_due_at <= ?1 THEN effective_due_at END) AS oldest_due_at, \
             SUM(CASE WHEN execution_state IN ('CLAIMED','EXECUTING') AND lease_expires_at > ?1 THEN 1 ELSE 0 END) AS active_lease_count, \
             SUM(CASE WHEN execution_state IN ('CLAIMED','EXECUTING') AND lease_expires_at <= ?1 THEN 1 ELSE 0 END) AS expired_lease_count \
             FROM ({OPERATIONAL_SELECT})"
        );
        let row = sqlx::query(&sql)
            .bind(now_text)
            .fetch_one(&self.pool)
            .await?;
        Ok(SchedulerQueueMetricsRecord {
            due_count: count(&row, "due_count")?,
            running_count: count(&row, "running_count")?,
            retry_scheduled_count: count(&row, "retry_count")?,
            recovery_required_count: count(&row, "recovery_count")?,
            dead_lettered_count: count(&row, "dead_count")?,
            oldest_due_at: optional_timestamp(&row, "oldest_due_at")?,
            active_lease_count: count(&row, "active_lease_count")?,
            expired_lease_count: count(&row, "expired_lease_count")?,
        })
    }

    async fn list_scheduler_queue(
        &self,
        query: SchedulerQueueQuery,
    ) -> Result<Vec<SchedulerOperationalRecord>> {
        validate_scheduler_queue_limit(query.limit)?;
        let sql = format!(
            "{OPERATIONAL_SELECT} \
             WHERE (?1 IS NULL OR work_kind = ?1) \
               AND (?2 IS NULL OR execution_state = ?2) \
             ORDER BY CASE WHEN effective_due_at IS NULL THEN 1 ELSE 0 END, \
                      effective_due_at, work_kind, work_id \
             LIMIT ?3"
        );
        let rows = sqlx::query(&sql)
            .bind(query.kind.map(|value| value.as_str()))
            .bind(query.execution_state.map(|value| value.as_str()))
            .bind(i64::try_from(query.limit)?)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_operational_row).collect()
    }

    async fn inspect_scheduler_work(
        &self,
        work: &SchedulerWorkRef,
    ) -> Result<Option<SchedulerOperationalRecord>> {
        let sql = format!("{OPERATIONAL_SELECT} WHERE work_kind = ?1 AND work_id = ?2");
        sqlx::query(&sql)
            .bind(work.kind.as_str())
            .bind(&work.work_id)
            .fetch_optional(&self.pool)
            .await?
            .map(map_operational_row)
            .transpose()
    }

    async fn retry_scheduler_work(
        &self,
        mut request: SchedulerMutationRequest,
    ) -> Result<SchedulerMutationResult> {
        request.operator_reason = validate_scheduler_operator_reason(&request.operator_reason)?;
        self.mutate_scheduler_work(request, SchedulerOperatorAction::Retry)
            .await
    }

    async fn cancel_scheduler_work(
        &self,
        mut request: SchedulerMutationRequest,
    ) -> Result<SchedulerMutationResult> {
        request.operator_reason = validate_scheduler_operator_reason(&request.operator_reason)?;
        self.mutate_scheduler_work(request, SchedulerOperatorAction::Cancel)
            .await
    }

    async fn preview_stale_scheduler_work(
        &self,
        request: SchedulerRecoveryPreviewRequest,
    ) -> Result<Vec<SchedulerRecoveryPreviewCandidate>> {
        validate_scheduler_queue_limit(request.limit)?;
        let now = format_timestamp(request.now)?;
        let rows = self
            .list_scheduler_queue(SchedulerQueueQuery {
                kind: request.kind,
                execution_state: None,
                now: request.now,
                limit: 100,
            })
            .await?;
        let mut transaction = self.pool.begin().await?;
        let mut candidates = Vec::new();
        for row in rows.into_iter().filter(|row| {
            matches!(
                row.execution_state,
                SchedulerExecutionState::Claimed | SchedulerExecutionState::Executing
            ) && row
                .lease_expires_at
                .is_some_and(|expires| expires <= request.now)
        }) {
            if candidates.len() == request.limit {
                break;
            }
            let (reason, disposition) = recovery_policy(&row);
            let token = Uuid::new_v4().to_string();
            let token_digest = digest_token(&token);
            sqlx::query(
                "INSERT INTO scheduler_recovery_previews (token_digest, work_kind, work_id, expected_state, expected_updated_at, recovery_reason_code, proposed_disposition, created_at, expires_at, consumed_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL)",
            )
            .bind(&token_digest)
            .bind(row.work.kind.as_str())
            .bind(&row.work.work_id)
            .bind(row.execution_state.as_str())
            .bind(format_timestamp(row.updated_at)?)
            .bind(reason.as_str())
            .bind(disposition.as_str())
            .bind(&now)
            .bind(format_timestamp(request.expires_at)?)
            .execute(&mut *transaction)
            .await?;
            insert_audit(
                &mut transaction,
                SchedulerOperatorAction::RecoverStalePreview,
                &row.work,
                Some(row.execution_state),
                Some(row.updated_at),
                Some(row.execution_state),
                Some(row.updated_at),
                SchedulerOperationResultCode::Applied,
                Some(row.execution_state),
                Some(reason.as_str()),
                None,
                Some(&token_digest),
                Some(request.expires_at),
                request.now,
            )
            .await?;
            candidates.push(SchedulerRecoveryPreviewCandidate {
                preview_token: token,
                work: row.work,
                expected_state: row.execution_state,
                expected_updated_at: row.updated_at,
                recovery_reason: reason,
                proposed_disposition: disposition,
                expires_at: request.expires_at,
            });
        }
        transaction.commit().await?;
        Ok(candidates)
    }

    async fn apply_stale_scheduler_recovery(
        &self,
        preview_token: &str,
        operator_reason: &str,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationResult> {
        let operator_reason = validate_scheduler_operator_reason(operator_reason)?;
        let digest = digest_token(preview_token);
        let mut transaction = self.pool.begin().await?;
        let preview = sqlx::query("SELECT work_kind, work_id, expected_state, expected_updated_at, recovery_reason_code, proposed_disposition, expires_at, consumed_at FROM scheduler_recovery_previews WHERE token_digest = ?1")
            .bind(&digest)
            .fetch_optional(&mut *transaction)
            .await?;
        let Some(preview) = preview else {
            transaction.commit().await?;
            return Ok(SchedulerMutationResult {
                code: SchedulerOperationResultCode::PreviewExpired,
                observed: None,
            });
        };
        let work = SchedulerWorkRef::new(
            SchedulerWorkKind::parse(preview.get::<&str, _>("work_kind"))?,
            preview.get::<String, _>("work_id"),
        )?;
        let expected_state =
            SchedulerExecutionState::parse(preview.get::<&str, _>("expected_state"))?;
        let expected_updated_at = parse_timestamp(preview.get::<&str, _>("expected_updated_at"))?;
        let expires_at = parse_timestamp(preview.get::<&str, _>("expires_at"))?;
        let unavailable =
            preview.get::<Option<String>, _>("consumed_at").is_some() || expires_at < now;
        let observed = fetch_operational_in_tx(&mut transaction, &work).await?;
        if unavailable {
            insert_audit(
                &mut transaction,
                SchedulerOperatorAction::RecoverStaleApply,
                &work,
                Some(expected_state),
                Some(expected_updated_at),
                observed.as_ref().map(|v| v.execution_state),
                observed.as_ref().map(|v| v.updated_at),
                SchedulerOperationResultCode::PreviewExpired,
                observed.as_ref().map(|v| v.execution_state),
                None,
                Some(&operator_reason),
                Some(&digest),
                Some(expires_at),
                now,
            )
            .await?;
            transaction.commit().await?;
            return Ok(SchedulerMutationResult {
                code: SchedulerOperationResultCode::PreviewExpired,
                observed,
            });
        }
        let Some(current) = observed else {
            insert_audit(
                &mut transaction,
                SchedulerOperatorAction::RecoverStaleApply,
                &work,
                Some(expected_state),
                Some(expected_updated_at),
                None,
                None,
                SchedulerOperationResultCode::NotFound,
                None,
                None,
                Some(&operator_reason),
                Some(&digest),
                Some(expires_at),
                now,
            )
            .await?;
            transaction.commit().await?;
            return Ok(SchedulerMutationResult {
                code: SchedulerOperationResultCode::NotFound,
                observed: None,
            });
        };
        if current.execution_state != expected_state
            || current.updated_at != expected_updated_at
            || current.lease_expires_at.is_none_or(|value| value > now)
        {
            insert_audit(
                &mut transaction,
                SchedulerOperatorAction::RecoverStaleApply,
                &work,
                Some(expected_state),
                Some(expected_updated_at),
                Some(current.execution_state),
                Some(current.updated_at),
                SchedulerOperationResultCode::StaleExpectation,
                Some(current.execution_state),
                None,
                Some(&operator_reason),
                Some(&digest),
                Some(expires_at),
                now,
            )
            .await?;
            transaction.commit().await?;
            return Ok(SchedulerMutationResult {
                code: SchedulerOperationResultCode::StaleExpectation,
                observed: Some(current),
            });
        }
        let disposition =
            SchedulerRetryDisposition::parse(preview.get::<&str, _>("proposed_disposition"))?;
        apply_recovery_update(
            &mut transaction,
            &work,
            expected_state,
            expected_updated_at,
            disposition,
            now,
        )
        .await?;
        sqlx::query("UPDATE scheduler_recovery_previews SET consumed_at = ?2 WHERE token_digest = ?1 AND consumed_at IS NULL")
            .bind(&digest).bind(format_timestamp(now)?).execute(&mut *transaction).await?;
        let after = fetch_operational_in_tx(&mut transaction, &work).await?;
        insert_audit(
            &mut transaction,
            SchedulerOperatorAction::RecoverStaleApply,
            &work,
            Some(expected_state),
            Some(expected_updated_at),
            Some(current.execution_state),
            Some(current.updated_at),
            SchedulerOperationResultCode::Applied,
            after.as_ref().map(|v| v.execution_state),
            Some(preview.get::<&str, _>("recovery_reason_code")),
            Some(&operator_reason),
            Some(&digest),
            Some(expires_at),
            now,
        )
        .await?;
        transaction.commit().await?;
        Ok(SchedulerMutationResult {
            code: SchedulerOperationResultCode::Applied,
            observed: after,
        })
    }
}

impl SqliteRuntimeStateStore {
    async fn mutate_scheduler_work(
        &self,
        request: SchedulerMutationRequest,
        action: SchedulerOperatorAction,
    ) -> Result<SchedulerMutationResult> {
        let mut transaction = self.pool.begin().await?;
        let observed = fetch_operational_in_tx(&mut transaction, &request.work).await?;
        let Some(current) = observed else {
            transaction.commit().await?;
            return Ok(SchedulerMutationResult {
                code: SchedulerOperationResultCode::NotFound,
                observed: None,
            });
        };
        let code = if current.execution_state != request.expected_state
            || current.updated_at != request.expected_updated_at
        {
            SchedulerOperationResultCode::StaleExpectation
        } else if !legal_state(action, current.execution_state)
            || (action == SchedulerOperatorAction::Retry
                && current.action_state_code.as_deref() == Some("OUTCOME_UNKNOWN"))
        {
            SchedulerOperationResultCode::InvalidState
        } else {
            apply_operator_update(&mut transaction, &request, action).await?;
            SchedulerOperationResultCode::Applied
        };
        let after = if code == SchedulerOperationResultCode::Applied {
            fetch_operational_in_tx(&mut transaction, &request.work).await?
        } else {
            Some(current.clone())
        };
        insert_audit(
            &mut transaction,
            action,
            &request.work,
            Some(request.expected_state),
            Some(request.expected_updated_at),
            Some(current.execution_state),
            Some(current.updated_at),
            code,
            after.as_ref().map(|v| v.execution_state),
            None,
            Some(&request.operator_reason),
            None,
            None,
            request.now,
        )
        .await?;
        transaction.commit().await?;
        Ok(SchedulerMutationResult {
            code,
            observed: after,
        })
    }
}

fn legal_state(action: SchedulerOperatorAction, state: SchedulerExecutionState) -> bool {
    match action {
        SchedulerOperatorAction::Retry => matches!(
            state,
            SchedulerExecutionState::RetryScheduled | SchedulerExecutionState::DeadLettered
        ),
        SchedulerOperatorAction::Cancel => matches!(
            state,
            SchedulerExecutionState::Ready | SchedulerExecutionState::RetryScheduled
        ),
        _ => false,
    }
}

async fn apply_operator_update(
    transaction: &mut Transaction<'_, Sqlite>,
    request: &SchedulerMutationRequest,
    action: SchedulerOperatorAction,
) -> Result<()> {
    let now = format_timestamp(request.now)?;
    let expected = request.expected_state.as_str();
    let updated = format_timestamp(request.expected_updated_at)?;
    let result = match (request.work.kind, action) {
        (SchedulerWorkKind::BackgroundJob, SchedulerOperatorAction::Retry) => sqlx::query("UPDATE background_jobs SET execution_state='READY', lifecycle_state='PENDING', next_attempt_at=?1, max_attempts=CASE WHEN attempt_count >= max_attempts THEN attempt_count + 1 ELSE max_attempts END, claimed_by=NULL, lease_expires_at=NULL, last_heartbeat_at=NULL, execution_timeout_at=NULL, updated_at=?1 WHERE background_job_id=?2 AND execution_state=?3 AND updated_at=?4")
            .bind(&now).bind(&request.work.work_id).bind(expected).bind(updated).execute(&mut **transaction).await?,
        (SchedulerWorkKind::BackgroundJob, SchedulerOperatorAction::Cancel) => sqlx::query("UPDATE background_jobs SET execution_state='CANCELED', lifecycle_state='CANCELED', next_attempt_at=NULL, claimed_by=NULL, lease_expires_at=NULL, last_heartbeat_at=NULL, execution_timeout_at=NULL, updated_at=?1, finished_at=?1 WHERE background_job_id=?2 AND execution_state=?3 AND updated_at=?4")
            .bind(&now).bind(&request.work.work_id).bind(expected).bind(updated).execute(&mut **transaction).await?,
        (SchedulerWorkKind::ScheduledAutomation, SchedulerOperatorAction::Retry) => sqlx::query("UPDATE scheduled_automation_runs SET execution_state='READY', next_attempt_at=?1, max_attempts=CASE WHEN attempt_count >= max_attempts THEN attempt_count + 1 ELSE max_attempts END, claimed_by=NULL, lease_expires_at=NULL, last_heartbeat_at=NULL, execution_timeout_at=NULL, updated_at=?1 WHERE scheduled_automation_run_id=?2 AND execution_state=?3 AND updated_at=?4")
            .bind(&now).bind(&request.work.work_id).bind(expected).bind(updated).execute(&mut **transaction).await?,
        (SchedulerWorkKind::ScheduledAutomation, SchedulerOperatorAction::Cancel) => sqlx::query("UPDATE scheduled_automation_runs SET execution_state='CANCELED', state='BLOCKED', blocked_reason='scheduler.operator.canceled', next_attempt_at=NULL, claimed_by=NULL, lease_expires_at=NULL, last_heartbeat_at=NULL, execution_timeout_at=NULL, updated_at=?1 WHERE scheduled_automation_run_id=?2 AND execution_state=?3 AND updated_at=?4")
            .bind(&now).bind(&request.work.work_id).bind(expected).bind(updated).execute(&mut **transaction).await?,
        _ => anyhow::bail!("unsupported scheduler operator update"),
    };
    anyhow::ensure!(
        result.rows_affected() == 1,
        "scheduler operator compare-and-set failed"
    );
    Ok(())
}

async fn apply_recovery_update(
    transaction: &mut Transaction<'_, Sqlite>,
    work: &SchedulerWorkRef,
    expected_state: SchedulerExecutionState,
    expected_updated_at: OffsetDateTime,
    disposition: SchedulerRetryDisposition,
    now: OffsetDateTime,
) -> Result<()> {
    let state = match disposition {
        SchedulerRetryDisposition::RetryScheduled => "RETRY_SCHEDULED",
        SchedulerRetryDisposition::DeadLettered => "DEAD_LETTERED",
        SchedulerRetryDisposition::RecoveryRequired => "RECOVERY_REQUIRED",
        SchedulerRetryDisposition::NoRetry => "RECOVERY_REQUIRED",
    };
    let now_text = format_timestamp(now)?;
    let updated = format_timestamp(expected_updated_at)?;
    let table = match work.kind {
        SchedulerWorkKind::BackgroundJob => "background_jobs",
        SchedulerWorkKind::ScheduledAutomation => "scheduled_automation_runs",
        SchedulerWorkKind::RecurringTrigger => {
            anyhow::bail!("recurring trigger recovery is unsupported")
        }
    };
    let id_column = match work.kind {
        SchedulerWorkKind::BackgroundJob => "background_job_id",
        _ => "scheduled_automation_run_id",
    };
    let sql = format!("UPDATE {table} SET execution_state=?1, next_attempt_at=CASE WHEN ?1='RETRY_SCHEDULED' THEN ?2 ELSE NULL END, recovery_note=CASE WHEN ?1='RECOVERY_REQUIRED' THEN 'scheduler.recovery.non_idempotent_outcome_unknown' ELSE recovery_note END, claimed_by=NULL, lease_expires_at=NULL, last_heartbeat_at=NULL, execution_timeout_at=NULL, updated_at=?2 WHERE {id_column}=?3 AND execution_state=?4 AND updated_at=?5");
    let result = sqlx::query(&sql)
        .bind(state)
        .bind(now_text)
        .bind(&work.work_id)
        .bind(expected_state.as_str())
        .bind(updated)
        .execute(&mut **transaction)
        .await?;
    anyhow::ensure!(
        result.rows_affected() == 1,
        "scheduler recovery compare-and-set failed"
    );
    Ok(())
}

fn recovery_policy(
    row: &SchedulerOperationalRecord,
) -> (SchedulerRecoveryReasonCode, SchedulerRetryDisposition) {
    let effective_state = if row.execution_state == SchedulerExecutionState::Claimed
        && !row
            .action_state_code
            .as_deref()
            .is_none_or(|value| value == "RESERVED")
    {
        SchedulerExecutionState::Executing
    } else {
        row.execution_state
    };
    match evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
        execution_state: effective_state,
        attempt_count: row.attempt_count,
        max_attempts: row.max_attempts,
        effect_idempotency: SchedulerEffectIdempotency::UnknownOrNonIdempotent,
    }) {
        ExpiredLeaseRecoveryDecision::RetryScheduled { reason } => {
            (reason, SchedulerRetryDisposition::RetryScheduled)
        }
        ExpiredLeaseRecoveryDecision::DeadLettered { reason } => {
            (reason, SchedulerRetryDisposition::DeadLettered)
        }
        ExpiredLeaseRecoveryDecision::RecoveryRequired { reason } => {
            (reason, SchedulerRetryDisposition::RecoveryRequired)
        }
        ExpiredLeaseRecoveryDecision::NotRecoverable => (
            SchedulerRecoveryReasonCode::NonIdempotentOutcomeUnknown,
            SchedulerRetryDisposition::RecoveryRequired,
        ),
    }
}

async fn fetch_operational_in_tx(
    transaction: &mut Transaction<'_, Sqlite>,
    work: &SchedulerWorkRef,
) -> Result<Option<SchedulerOperationalRecord>> {
    let sql = format!("{OPERATIONAL_SELECT} WHERE work_kind=?1 AND work_id=?2");
    sqlx::query(&sql)
        .bind(work.kind.as_str())
        .bind(&work.work_id)
        .fetch_optional(&mut **transaction)
        .await?
        .map(map_operational_row)
        .transpose()
}

#[allow(clippy::too_many_arguments)] // Audit columns stay explicit at the transactional boundary.
async fn insert_audit(
    transaction: &mut Transaction<'_, Sqlite>,
    action: SchedulerOperatorAction,
    work: &SchedulerWorkRef,
    expected_state: Option<SchedulerExecutionState>,
    expected_updated_at: Option<OffsetDateTime>,
    observed_state: Option<SchedulerExecutionState>,
    observed_updated_at: Option<OffsetDateTime>,
    result: SchedulerOperationResultCode,
    resulting_state: Option<SchedulerExecutionState>,
    reason_code: Option<&str>,
    operator_reason: Option<&str>,
    preview_digest: Option<&str>,
    preview_expires_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query("INSERT INTO scheduler_operator_audit_events (audit_event_id, action, work_kind, work_id, expected_state, expected_updated_at, observed_state, observed_updated_at, result_code, resulting_state, reason_code, operator_reason, preview_token_digest, preview_expires_at, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)")
        .bind(Uuid::new_v4().to_string()).bind(action.as_str()).bind(work.kind.as_str()).bind(&work.work_id)
        .bind(expected_state.map(|v| v.as_str())).bind(expected_updated_at.map(format_timestamp).transpose()?)
        .bind(observed_state.map(|v| v.as_str())).bind(observed_updated_at.map(format_timestamp).transpose()?)
        .bind(result.as_str()).bind(resulting_state.map(|v| v.as_str())).bind(reason_code).bind(operator_reason)
        .bind(preview_digest).bind(preview_expires_at.map(format_timestamp).transpose()?).bind(format_timestamp(now)?)
        .execute(&mut **transaction).await?;
    Ok(())
}

fn map_operational_row(row: sqlx::sqlite::SqliteRow) -> Result<SchedulerOperationalRecord> {
    Ok(SchedulerOperationalRecord {
        work: SchedulerWorkRef::new(
            SchedulerWorkKind::parse(row.get::<&str, _>("work_kind"))?,
            row.get::<String, _>("work_id"),
        )?,
        execution_state: SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?,
        business_state_code: row.get("business_state_code"),
        action_state_code: row.get("action_state_code"),
        effective_due_at: optional_timestamp(&row, "effective_due_at")?,
        attempt_count: u32::try_from(row.get::<i64, _>("attempt_count"))?,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        lease_expires_at: optional_timestamp(&row, "lease_expires_at")?,
        last_heartbeat_at: optional_timestamp(&row, "last_heartbeat_at")?,
        last_error_code: row.get("last_error_code"),
        failure_class: row
            .get::<Option<String>, _>("failure_class")
            .as_deref()
            .map(SchedulerFailureClass::parse)
            .transpose()?,
        recovery_note_code: row.get("recovery_note_code"),
        safe_summary: row.get("safe_summary"),
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn optional_timestamp(
    row: &sqlx::sqlite::SqliteRow,
    column: &str,
) -> Result<Option<OffsetDateTime>> {
    row.get::<Option<String>, _>(column)
        .as_deref()
        .map(parse_timestamp)
        .transpose()
}

fn count(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<u64> {
    Ok(u64::try_from(
        row.get::<Option<i64>, _>(column).unwrap_or(0),
    )?)
}

fn digest_token(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}
