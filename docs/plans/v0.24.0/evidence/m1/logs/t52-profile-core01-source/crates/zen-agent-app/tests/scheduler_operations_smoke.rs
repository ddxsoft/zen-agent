use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use time::{macros::datetime, OffsetDateTime};
use zen_agent_app::{
    SchedulerHealthState, SchedulerOperationsService, SchedulerRuntimeConfig,
    SchedulerRuntimeSnapshot, SchedulerSupervisorSnapshotReader, SchedulerWorkerKind,
    SchedulerWorkerSnapshot, SchedulerWorkerState,
};
use zen_agent_domain::{SchedulerOperationResultCode, SchedulerWorkRef};
use zen_agent_ports::{
    SchedulerMutationRequest, SchedulerMutationResult, SchedulerOperationalRecord,
    SchedulerOperationsStorePort, SchedulerQueueMetricsRecord, SchedulerQueueQuery,
    SchedulerRecoveryPreviewCandidate, SchedulerRecoveryPreviewRequest,
};

#[derive(Clone)]
struct StaticOperationsStore {
    metrics: SchedulerQueueMetricsRecord,
}

#[async_trait]
impl SchedulerOperationsStorePort for StaticOperationsStore {
    async fn scheduler_queue_metrics(
        &self,
        _now: OffsetDateTime,
    ) -> Result<SchedulerQueueMetricsRecord> {
        Ok(self.metrics.clone())
    }
    async fn list_scheduler_queue(
        &self,
        _query: SchedulerQueueQuery,
    ) -> Result<Vec<SchedulerOperationalRecord>> {
        Ok(Vec::new())
    }
    async fn inspect_scheduler_work(
        &self,
        _work: &SchedulerWorkRef,
    ) -> Result<Option<SchedulerOperationalRecord>> {
        Ok(None)
    }
    async fn retry_scheduler_work(
        &self,
        _request: SchedulerMutationRequest,
    ) -> Result<SchedulerMutationResult> {
        Ok(not_found())
    }
    async fn cancel_scheduler_work(
        &self,
        _request: SchedulerMutationRequest,
    ) -> Result<SchedulerMutationResult> {
        Ok(not_found())
    }
    async fn preview_stale_scheduler_work(
        &self,
        _request: SchedulerRecoveryPreviewRequest,
    ) -> Result<Vec<SchedulerRecoveryPreviewCandidate>> {
        Ok(Vec::new())
    }
    async fn apply_stale_scheduler_recovery(
        &self,
        _preview_token: &str,
        _operator_reason: &str,
        _now: OffsetDateTime,
    ) -> Result<SchedulerMutationResult> {
        Ok(not_found())
    }
}

fn not_found() -> SchedulerMutationResult {
    SchedulerMutationResult {
        code: SchedulerOperationResultCode::NotFound,
        observed: None,
    }
}

#[tokio::test]
async fn scheduler_health_uses_disabled_recovery_stalled_degraded_healthy_priority() -> Result<()> {
    let now = datetime!(2026-07-16 08:00:00 UTC);
    let mut disabled_config = SchedulerRuntimeConfig::manual_background_defaults();
    disabled_config.enabled = false;
    assert_eq!(
        status(
            disabled_config,
            disabled_snapshot(),
            SchedulerQueueMetricsRecord::default(),
            now
        )
        .await?
        .health,
        SchedulerHealthState::Disabled
    );

    let enabled = SchedulerRuntimeConfig::manual_background_defaults();
    let recovery = SchedulerQueueMetricsRecord {
        recovery_required_count: 1,
        ..SchedulerQueueMetricsRecord::default()
    };
    assert_eq!(
        status(enabled.clone(), healthy_snapshot(now), recovery, now)
            .await?
            .health,
        SchedulerHealthState::RecoveryRequired
    );
    assert_eq!(
        status(
            enabled.clone(),
            worker_snapshot(SchedulerWorkerState::Stopped, Some(now), None),
            SchedulerQueueMetricsRecord::default(),
            now
        )
        .await?
        .health,
        SchedulerHealthState::Stalled
    );
    let retry = SchedulerQueueMetricsRecord {
        retry_scheduled_count: 1,
        ..SchedulerQueueMetricsRecord::default()
    };
    assert_eq!(
        status(enabled.clone(), healthy_snapshot(now), retry, now)
            .await?
            .health,
        SchedulerHealthState::Degraded
    );
    assert_eq!(
        status(
            enabled,
            healthy_snapshot(now),
            SchedulerQueueMetricsRecord::default(),
            now
        )
        .await?
        .health,
        SchedulerHealthState::Healthy
    );
    Ok(())
}

#[tokio::test]
async fn stalled_health_includes_stable_reason_without_holder_identity() -> Result<()> {
    let now = datetime!(2026-07-16 09:00:00 UTC);
    let status = status(
        SchedulerRuntimeConfig::manual_background_defaults(),
        worker_snapshot(
            SchedulerWorkerState::Idle,
            Some(now - time::Duration::minutes(2)),
            None,
        ),
        SchedulerQueueMetricsRecord::default(),
        now,
    )
    .await?;
    assert_eq!(status.health, SchedulerHealthState::Stalled);
    assert!(status
        .health_reasons
        .iter()
        .any(|reason| reason.code == "scheduler.health.worker_stalled"));
    assert!(!format!("{status:?}").contains("test-holder"));
    Ok(())
}

async fn status(
    config: SchedulerRuntimeConfig,
    snapshot: SchedulerRuntimeSnapshot,
    metrics: SchedulerQueueMetricsRecord,
    now: OffsetDateTime,
) -> Result<zen_agent_app::SchedulerStatusSnapshot> {
    SchedulerOperationsService::new(
        config,
        SchedulerSupervisorSnapshotReader::from_snapshot(snapshot),
        Arc::new(StaticOperationsStore { metrics }),
    )
    .status(now)
    .await
}

fn disabled_snapshot() -> SchedulerRuntimeSnapshot {
    worker_snapshot(SchedulerWorkerState::Disabled, None, None)
}
fn healthy_snapshot(now: OffsetDateTime) -> SchedulerRuntimeSnapshot {
    worker_snapshot(SchedulerWorkerState::Idle, Some(now), None)
}

fn worker_snapshot(
    state: SchedulerWorkerState,
    heartbeat: Option<OffsetDateTime>,
    error: Option<&str>,
) -> SchedulerRuntimeSnapshot {
    SchedulerRuntimeSnapshot {
        enabled: state != SchedulerWorkerState::Disabled,
        holder_id: "test-holder-secret".to_owned(),
        started_at: heartbeat,
        workers: vec![SchedulerWorkerSnapshot {
            continued_count: 0,
            kind: SchedulerWorkerKind::BackgroundJob,
            state,
            last_tick_at: heartbeat,
            last_success_at: heartbeat,
            last_heartbeat_at: heartbeat,
            last_error_code: error.map(str::to_owned),
            completed_tick_count: 0,
            failed_tick_count: 0,
            skipped_overlap_count: 0,
            throttle_multiplier: 1,
            last_duration_ms: None,
            claimed_count: 0,
            executed_count: 0,
            failed_count: 0,
            retry_scheduled_count: 0,
            dead_lettered_count: 0,
            recovery_required_count: 0,
            stale_fence_count: 0,
            claim_conflict_count: 0,
            deduplicated_count: 0,
        }],
    }
}
