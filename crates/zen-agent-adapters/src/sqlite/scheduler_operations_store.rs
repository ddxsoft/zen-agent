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
    background_job_store::apply_expired_background_job_recovery,
    session_store::{format_lease_timestamp, format_timestamp, parse_timestamp},
    stewardship_store::{
        apply_expired_scheduled_automation_recovery, scheduled_automation_recovery_decision,
    },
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
           execution_timeout_at,
           last_heartbeat_at,
           last_error_code,
           failure_class,
           recovery_note AS recovery_note_code,
           NULL AS effect_kind,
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
           execution_timeout_at,
           last_heartbeat_at,
           last_error_code,
           failure_class,
           recovery_note AS recovery_note_code,
           kind AS effect_kind,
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
        let sql = queue_metrics_sql();
        let row = sqlx::query(&sql)
            .bind(now_text)
            .bind(format_lease_timestamp(now)?)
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
        let sql = queue_listing_sql(query.kind.is_some(), query.execution_state.is_some());
        let rows = sqlx::query(&sql).bind(i64::try_from(query.limit)?);
        let rows = if let Some(kind) = query.kind {
            rows.bind(kind.as_str())
        } else {
            rows
        };
        let rows = if let Some(state) = query.execution_state {
            rows.bind(state.as_str())
        } else {
            rows
        };
        let rows = rows.fetch_all(&self.pool).await?;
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
        let kind_filter = if request.kind.is_some() {
            "AND work_kind = ?3"
        } else {
            ""
        };
        let sql = format!(
            "{OPERATIONAL_SELECT}
             WHERE execution_state IN ('CLAIMED', 'EXECUTING')
               AND (lease_expires_at <= ?1 OR execution_timeout_at <= ?1) {kind_filter}
             ORDER BY effective_due_at, work_kind, work_id LIMIT ?2"
        );
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let query = sqlx::query(&sql)
            .bind(format_lease_timestamp(request.now)?)
            .bind(i64::try_from(request.limit)?);
        let query = if let Some(kind) = request.kind {
            query.bind(kind.as_str())
        } else {
            query
        };
        let rows = query.fetch_all(&mut *transaction).await?;
        let mut candidates = Vec::new();
        for row in rows {
            let effect_kind = row.get::<Option<String>, _>("effect_kind");
            let row = map_operational_row(row)?;
            let (reason, disposition) = recovery_policy(&row, effect_kind.as_deref());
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
        let mut transaction = self.pool.begin_with("BEGIN IMMEDIATE").await?;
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
        let reason =
            SchedulerRecoveryReasonCode::parse(preview.get::<&str, _>("recovery_reason_code"))?;
        let decision =
            match SchedulerRetryDisposition::parse(preview.get::<&str, _>("proposed_disposition"))?
            {
                SchedulerRetryDisposition::RetryScheduled => {
                    ExpiredLeaseRecoveryDecision::RetryScheduled { reason }
                }
                SchedulerRetryDisposition::DeadLettered => {
                    ExpiredLeaseRecoveryDecision::DeadLettered { reason }
                }
                SchedulerRetryDisposition::RecoveryRequired
                | SchedulerRetryDisposition::NoRetry => {
                    ExpiredLeaseRecoveryDecision::RecoveryRequired { reason }
                }
            };
        let applied = if current.execution_state == expected_state
            && current.updated_at == expected_updated_at
        {
            match work.kind {
                SchedulerWorkKind::BackgroundJob => {
                    apply_expired_background_job_recovery(
                        &mut transaction,
                        &work.work_id,
                        expected_state,
                        decision,
                        now,
                    )
                    .await?
                }
                SchedulerWorkKind::ScheduledAutomation => {
                    apply_expired_scheduled_automation_recovery(
                        &mut transaction,
                        &work.work_id,
                        expected_state,
                        decision,
                        now,
                    )
                    .await?
                }
                SchedulerWorkKind::RecurringTrigger => false,
            }
        } else {
            false
        };
        if !applied {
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

fn recovery_policy(
    row: &SchedulerOperationalRecord,
    effect_kind: Option<&str>,
) -> (SchedulerRecoveryReasonCode, SchedulerRetryDisposition) {
    let decision = if let Some(kind) = effect_kind {
        scheduled_automation_recovery_decision(
            row.execution_state,
            row.action_state_code.as_deref().unwrap_or_default(),
            kind,
            row.attempt_count,
            row.max_attempts,
        )
    } else {
        evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
            execution_state: row.execution_state,
            attempt_count: row.attempt_count,
            max_attempts: row.max_attempts,
            effect_idempotency: SchedulerEffectIdempotency::UnknownOrNonIdempotent,
        })
    };
    match decision {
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

fn queue_metrics_sql() -> String {
    format!(
            "SELECT \
             SUM(CASE WHEN execution_state = 'READY' AND effective_due_at <= ?1 THEN 1 ELSE 0 END) AS due_count, \
             SUM(CASE WHEN execution_state IN ('CLAIMED','EXECUTING') THEN 1 ELSE 0 END) AS running_count, \
             SUM(CASE WHEN execution_state = 'RETRY_SCHEDULED' THEN 1 ELSE 0 END) AS retry_count, \
             SUM(CASE WHEN execution_state = 'RECOVERY_REQUIRED' THEN 1 ELSE 0 END) AS recovery_count, \
             SUM(CASE WHEN execution_state = 'DEAD_LETTERED' THEN 1 ELSE 0 END) AS dead_count, \
             MIN(CASE WHEN execution_state IN ('READY','RETRY_SCHEDULED') AND effective_due_at <= ?1 THEN effective_due_at END) AS oldest_due_at, \
             SUM(CASE WHEN execution_state IN ('CLAIMED','EXECUTING') AND lease_expires_at > ?2 THEN 1 ELSE 0 END) AS active_lease_count, \
             SUM(CASE WHEN execution_state IN ('CLAIMED','EXECUTING') AND lease_expires_at <= ?2 THEN 1 ELSE 0 END) AS expired_lease_count \
             FROM ({OPERATIONAL_SELECT}) \
             WHERE execution_state IN ('READY','RETRY_SCHEDULED','CLAIMED','EXECUTING','RECOVERY_REQUIRED','DEAD_LETTERED')"
        )
}

fn queue_listing_sql(filter_kind: bool, filter_state: bool) -> String {
    let kind = if filter_kind {
        "AND work_kind = ?2"
    } else {
        ""
    };
    let state = match (filter_kind, filter_state) {
        (true, true) => "AND execution_state = ?3",
        (false, true) => "AND execution_state = ?2",
        (_, false) => "",
    };
    format!(
        "{OPERATIONAL_SELECT}
         WHERE 1 = 1 {kind} {state}
         ORDER BY CASE WHEN effective_due_at IS NULL THEN 1 ELSE 0 END,
                  effective_due_at, work_kind, work_id
         LIMIT ?1"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn production_query_plans_filter_by_state_at_the_source() -> Result<()> {
        let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
        let now = "2026-07-16T09:00:00.000000000Z";

        let metrics = sqlx::query(&format!("EXPLAIN QUERY PLAN {}", queue_metrics_sql()))
            .bind(now)
            .bind(now)
            .fetch_all(&store.pool)
            .await?;
        let filtered = sqlx::query(&format!(
            "EXPLAIN QUERY PLAN {}",
            queue_listing_sql(false, true)
        ))
        .bind(20_i64)
        .bind("READY")
        .fetch_all(&store.pool)
        .await?;
        let unfiltered = sqlx::query(&format!(
            "EXPLAIN QUERY PLAN {}",
            queue_listing_sql(false, false)
        ))
        .bind(20_i64)
        .fetch_all(&store.pool)
        .await?;

        let plan_details = |rows: Vec<sqlx::sqlite::SqliteRow>| {
            rows.into_iter()
                .map(|row| row.get::<String, _>("detail"))
                .collect::<Vec<_>>()
        };
        for (label, rows) in [("metrics", metrics), ("filtered list", filtered)] {
            let plan = plan_details(rows);
            println!("{label}: {plan:?}");
            for table in ["background_jobs", "scheduled_automation_runs"] {
                assert!(
                    plan.iter()
                        .any(|detail| detail.starts_with(&format!("SEARCH {table}"))
                            && detail.contains("execution_state=?")),
                    "{plan:?}"
                );
            }
        }
        println!("unfiltered list: {:?}", plan_details(unfiltered));
        Ok(())
    }
}
