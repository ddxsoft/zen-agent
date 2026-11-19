use std::sync::Arc;

use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{SchedulerWorkKind, SchedulerWorkRef};
use zen_agent_ports::{
    validate_scheduler_operator_reason, validate_scheduler_queue_limit, SchedulerMutationRequest,
    SchedulerOperationalRecord, SchedulerOperationsStorePort, SchedulerQueueMetricsRecord,
    SchedulerQueueQuery, SchedulerRecoveryPreviewRequest,
};

use super::{
    SchedulerCancelRequest, SchedulerHealthReason, SchedulerHealthState, SchedulerLeaseState,
    SchedulerOperationSnapshot, SchedulerProcessMetricsSnapshot, SchedulerQueueFilter,
    SchedulerQueueItemSnapshot, SchedulerQueueMetricsSnapshot, SchedulerRecoveryPreviewSnapshot,
    SchedulerRetryRequest, SchedulerRuntimeConfig, SchedulerStatusSnapshot,
    SchedulerSupervisorSnapshotReader, SchedulerWorkDetailSnapshot, SchedulerWorkerKind,
    SchedulerWorkerState, SchedulerWorkerStatusSnapshot,
};

#[derive(Clone)]
pub struct SchedulerOperationsService {
    runtime: SchedulerRuntimeConfig,
    supervisor: SchedulerSupervisorSnapshotReader,
    store: Arc<dyn SchedulerOperationsStorePort>,
}

impl SchedulerOperationsService {
    pub fn new(
        runtime: SchedulerRuntimeConfig,
        supervisor: SchedulerSupervisorSnapshotReader,
        store: Arc<dyn SchedulerOperationsStorePort>,
    ) -> Self {
        Self {
            runtime,
            supervisor,
            store,
        }
    }

    pub async fn status(&self, now: OffsetDateTime) -> Result<SchedulerStatusSnapshot> {
        let runtime = self.supervisor.snapshot();
        let durable = self.store.scheduler_queue_metrics(now).await?;
        let (health, health_reasons) = self.classify_health(&runtime, &durable, now);
        let workers = runtime
            .workers
            .iter()
            .map(|worker| SchedulerWorkerStatusSnapshot {
                kind: worker.kind,
                state: worker.state,
                last_tick_at: worker.last_tick_at,
                last_success_at: worker.last_success_at,
                last_heartbeat_at: worker.last_heartbeat_at,
                last_error_code: worker.last_error_code.clone(),
                last_duration_ms: worker.last_duration_ms,
                completed_tick_count: worker.completed_tick_count,
                failed_tick_count: worker.failed_tick_count,
                skipped_overlap_count: worker.skipped_overlap_count,
                throttle_multiplier: worker.throttle_multiplier,
            })
            .collect();
        let process = runtime.workers.iter().fold(
            SchedulerProcessMetricsSnapshot::default(),
            |mut total, worker| {
                total.claimed_count = total.claimed_count.saturating_add(worker.claimed_count);
                total.executed_count = total.executed_count.saturating_add(worker.executed_count);
                total.continued_count =
                    total.continued_count.saturating_add(worker.continued_count);
                total.failed_count = total.failed_count.saturating_add(worker.failed_count);
                total.retry_scheduled_count = total
                    .retry_scheduled_count
                    .saturating_add(worker.retry_scheduled_count);
                total.dead_lettered_count = total
                    .dead_lettered_count
                    .saturating_add(worker.dead_lettered_count);
                total.recovery_required_count = total
                    .recovery_required_count
                    .saturating_add(worker.recovery_required_count);
                total.stale_fence_count = total
                    .stale_fence_count
                    .saturating_add(worker.stale_fence_count);
                total.claim_conflict_count = total
                    .claim_conflict_count
                    .saturating_add(worker.claim_conflict_count);
                total.deduplicated_count = total
                    .deduplicated_count
                    .saturating_add(worker.deduplicated_count);
                total.skipped_overlap_count = total
                    .skipped_overlap_count
                    .saturating_add(worker.skipped_overlap_count);
                total
            },
        );
        Ok(SchedulerStatusSnapshot {
            observed_at: now,
            health,
            health_reasons,
            enabled: runtime.enabled,
            started_at: runtime.started_at,
            workers,
            queue: map_metrics(durable, now),
            process,
        })
    }

    pub async fn list_queue(
        &self,
        filter: SchedulerQueueFilter,
        now: OffsetDateTime,
    ) -> Result<Vec<SchedulerQueueItemSnapshot>> {
        validate_scheduler_queue_limit(filter.limit)?;
        self.store
            .list_scheduler_queue(SchedulerQueueQuery {
                kind: filter.kind,
                execution_state: filter.execution_state,
                now,
                limit: filter.limit,
            })
            .await?
            .into_iter()
            .map(|record| map_item(record, now))
            .collect()
    }

    pub async fn inspect(
        &self,
        work: &SchedulerWorkRef,
        now: OffsetDateTime,
    ) -> Result<Option<SchedulerWorkDetailSnapshot>> {
        self.store
            .inspect_scheduler_work(work)
            .await?
            .map(|record| map_detail(record, now))
            .transpose()
    }

    pub async fn retry(
        &self,
        request: SchedulerRetryRequest,
        now: OffsetDateTime,
    ) -> Result<SchedulerOperationSnapshot> {
        self.mutate(request, now, true).await
    }

    pub async fn cancel(
        &self,
        request: SchedulerCancelRequest,
        now: OffsetDateTime,
    ) -> Result<SchedulerOperationSnapshot> {
        self.mutate(request, now, false).await
    }

    async fn mutate(
        &self,
        request: SchedulerRetryRequest,
        now: OffsetDateTime,
        retry: bool,
    ) -> Result<SchedulerOperationSnapshot> {
        let operator_reason = validate_scheduler_operator_reason(&request.operator_reason)?;
        let request = SchedulerMutationRequest {
            work: request.work,
            expected_state: request.expected_state,
            expected_updated_at: request.expected_updated_at,
            operator_reason,
            now,
        };
        let result = if retry {
            self.store.retry_scheduler_work(request).await?
        } else {
            self.store.cancel_scheduler_work(request).await?
        };
        Ok(SchedulerOperationSnapshot {
            code: result.code,
            work: result
                .observed
                .map(|record| map_detail(record, now))
                .transpose()?,
        })
    }

    pub async fn preview_recover_stale(
        &self,
        kind: Option<SchedulerWorkKind>,
        limit: usize,
        now: OffsetDateTime,
    ) -> Result<Vec<SchedulerRecoveryPreviewSnapshot>> {
        validate_scheduler_queue_limit(limit)?;
        self.store
            .preview_stale_scheduler_work(SchedulerRecoveryPreviewRequest {
                kind,
                now,
                expires_at: now + time::Duration::minutes(5),
                limit,
            })
            .await
            .map(|items| {
                items
                    .into_iter()
                    .map(|item| SchedulerRecoveryPreviewSnapshot {
                        preview_token: item.preview_token,
                        work: item.work,
                        expected_state: item.expected_state,
                        expected_updated_at: item.expected_updated_at,
                        recovery_reason: item.recovery_reason,
                        proposed_disposition: item.proposed_disposition,
                        expires_at: item.expires_at,
                    })
                    .collect()
            })
    }

    pub async fn apply_recover_stale(
        &self,
        token: &str,
        reason: &str,
        now: OffsetDateTime,
    ) -> Result<SchedulerOperationSnapshot> {
        let reason = validate_scheduler_operator_reason(reason)?;
        let result = self
            .store
            .apply_stale_scheduler_recovery(token, &reason, now)
            .await?;
        Ok(SchedulerOperationSnapshot {
            code: result.code,
            work: result
                .observed
                .map(|record| map_detail(record, now))
                .transpose()?,
        })
    }

    fn classify_health(
        &self,
        runtime: &super::SchedulerRuntimeSnapshot,
        durable: &SchedulerQueueMetricsRecord,
        now: OffsetDateTime,
    ) -> (SchedulerHealthState, Vec<SchedulerHealthReason>) {
        if !self.runtime.enabled || !runtime.enabled {
            return (
                SchedulerHealthState::Disabled,
                vec![reason("scheduler.health.disabled", None)],
            );
        }
        if durable.recovery_required_count > 0 {
            return (
                SchedulerHealthState::RecoveryRequired,
                vec![reason("scheduler.health.recovery_required", None)],
            );
        }
        for worker in &runtime.workers {
            if !self.worker_enabled(worker.kind) {
                continue;
            }
            let threshold = self.worker_stall_threshold(worker.kind);
            let stale = worker
                .last_heartbeat_at
                .is_some_and(|heartbeat| now - heartbeat > threshold);
            if worker.state == SchedulerWorkerState::Stopped || stale {
                return (
                    SchedulerHealthState::Stalled,
                    vec![reason("scheduler.health.worker_stalled", Some(worker.kind))],
                );
            }
        }
        let degraded_worker = runtime.workers.iter().find(|worker| {
            self.worker_enabled(worker.kind)
                && (worker.state == SchedulerWorkerState::Throttled
                    || worker.last_error_code.is_some())
        });
        if degraded_worker.is_some()
            || durable.expired_lease_count > 0
            || durable.retry_scheduled_count > 0
            || durable.dead_lettered_count > 0
        {
            return (
                SchedulerHealthState::Degraded,
                vec![reason(
                    "scheduler.health.degraded",
                    degraded_worker.map(|worker| worker.kind),
                )],
            );
        }
        (SchedulerHealthState::Healthy, Vec::new())
    }

    fn worker_enabled(&self, kind: SchedulerWorkerKind) -> bool {
        match kind {
            SchedulerWorkerKind::Maintenance => self.runtime.maintenance.enabled,
            SchedulerWorkerKind::BackgroundJob => self.runtime.background_jobs.enabled,
            SchedulerWorkerKind::StewardshipTrigger => {
                self.runtime.stewardship_enabled && self.runtime.stewardship_triggers.enabled
            }
            SchedulerWorkerKind::ScheduledAutomation => {
                self.runtime.stewardship_enabled && self.runtime.scheduled_automations.enabled
            }
        }
    }
    fn worker_stall_threshold(&self, kind: SchedulerWorkerKind) -> time::Duration {
        let worker = match kind {
            SchedulerWorkerKind::Maintenance => &self.runtime.maintenance,
            SchedulerWorkerKind::BackgroundJob => &self.runtime.background_jobs,
            SchedulerWorkerKind::StewardshipTrigger => &self.runtime.stewardship_triggers,
            SchedulerWorkerKind::ScheduledAutomation => &self.runtime.scheduled_automations,
        };
        let interval = time::Duration::try_from(worker.interval.saturating_mul(3))
            .unwrap_or(time::Duration::MAX);
        interval.max(worker.lease_ttl)
    }
}

fn reason(code: &str, worker_kind: Option<SchedulerWorkerKind>) -> SchedulerHealthReason {
    SchedulerHealthReason {
        code: code.to_owned(),
        worker_kind,
    }
}
fn map_metrics(
    value: SchedulerQueueMetricsRecord,
    now: OffsetDateTime,
) -> SchedulerQueueMetricsSnapshot {
    SchedulerQueueMetricsSnapshot {
        due_count: value.due_count,
        running_count: value.running_count,
        retry_scheduled_count: value.retry_scheduled_count,
        recovery_required_count: value.recovery_required_count,
        dead_lettered_count: value.dead_lettered_count,
        oldest_due_age_ms: value
            .oldest_due_at
            .map(|due| u64::try_from((now - due).whole_milliseconds().max(0)).unwrap_or(u64::MAX)),
        active_lease_count: value.active_lease_count,
        expired_lease_count: value.expired_lease_count,
    }
}
fn map_item(
    record: SchedulerOperationalRecord,
    now: OffsetDateTime,
) -> Result<SchedulerQueueItemSnapshot> {
    let lease_state = match record.lease_expires_at {
        None => SchedulerLeaseState::None,
        Some(expires) if expires > now => SchedulerLeaseState::Active,
        Some(_) => SchedulerLeaseState::Expired,
    };
    Ok(SchedulerQueueItemSnapshot {
        work: record.work,
        execution_state: record.execution_state,
        business_state_code: record.business_state_code,
        action_state_code: record.action_state_code,
        effective_due_at: record.effective_due_at,
        attempt_count: record.attempt_count,
        max_attempts: record.max_attempts,
        lease_state,
        lease_expires_at: record.lease_expires_at,
        last_heartbeat_at: record.last_heartbeat_at,
        last_error_code: record.last_error_code,
        failure_class: record.failure_class,
        recovery_note_code: record.recovery_note_code,
        updated_at: record.updated_at,
    })
}
fn map_detail(
    mut record: SchedulerOperationalRecord,
    now: OffsetDateTime,
) -> Result<SchedulerWorkDetailSnapshot> {
    let safe_summary = record.safe_summary.take();
    Ok(SchedulerWorkDetailSnapshot {
        item: map_item(record, now)?,
        safe_summary,
    })
}
