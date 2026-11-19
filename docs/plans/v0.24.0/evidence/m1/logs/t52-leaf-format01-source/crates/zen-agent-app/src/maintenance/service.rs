use std::sync::Arc;

use anyhow::Result;
use time::OffsetDateTime;
use tokio::sync::watch;
use zen_agent_domain::{
    MaintenanceClaim, MaintenanceFailure, MaintenanceFailureCode, MaintenanceJobRecord,
    MaintenanceSuccess, SchedulerMutationOutcome,
};
use zen_agent_ports::{MaintenanceJobStorePort, MemoryFtsMaintenancePort};

use crate::scheduler::{
    worker::{run_with_lease_heartbeat, LeaseBoundWorkOutcome},
    SchedulerRuntimeConfig, SchedulerTickSummary,
};

#[derive(Clone)]
pub struct RuntimeMaintenanceDeps {
    pub store: Arc<dyn MaintenanceJobStorePort>,
    pub fts: Arc<dyn MemoryFtsMaintenancePort>,
}

pub(crate) struct MaintenanceService {
    deps: RuntimeMaintenanceDeps,
}

impl MaintenanceService {
    pub(crate) fn new(deps: RuntimeMaintenanceDeps) -> Self {
        Self { deps }
    }

    pub(crate) async fn run_once(
        &self,
        runtime: &SchedulerRuntimeConfig,
        now: OffsetDateTime,
        stop: Option<watch::Receiver<bool>>,
    ) -> Result<SchedulerTickSummary> {
        let config = &runtime.maintenance;
        let mut summary = SchedulerTickSummary::default();
        if !runtime.enabled || !config.enabled || stopping(&stop) {
            return Ok(summary);
        }
        let recovered = self
            .deps
            .store
            .recover_expired_maintenance_jobs(now, config.batch_limit)
            .await?;
        summary.retry_scheduled_count += recovered.requeued_count as usize;
        summary.recovery_required_count += recovered.recovery_required_count as usize;
        summary.failed_count += recovered.failed_count as usize;
        let mut remaining = config.batch_limit;
        while remaining > 0 && !stopping(&stop) {
            // Only lease work that can start now; queued futures must not consume leases.
            let claims = self
                .deps
                .store
                .claim_due_maintenance_jobs(
                    OffsetDateTime::now_utc(),
                    &runtime.holder_id,
                    config.lease_ttl,
                    remaining.min(config.max_concurrency),
                )
                .await?;
            if claims.is_empty() {
                break;
            }
            remaining -= claims.len();
            summary.claimed_count += claims.len();
            let mut tasks = tokio::task::JoinSet::new();
            for claim in claims {
                let deps = self.deps.clone();
                let config = config.clone();
                tasks.spawn(async move {
                    execute_claim(deps, claim, config.lease_ttl, config.execution_timeout).await
                });
            }
            // JoinSet aborts owned work on cancellation. No terminal ACK is made on abort.
            while let Some(joined) = tasks.join_next().await {
                let result = joined??;
                summary.executed_count += result.executed_count;
                summary.continued_count += result.continued_count;
                summary.retry_scheduled_count += result.retry_scheduled_count;
                summary.failed_count += result.failed_count;
                summary.recovery_required_count += result.recovery_required_count;
                summary.stale_fence_count += result.stale_fence_count;
            }
        }
        Ok(summary)
    }
}

fn stopping(stop: &Option<watch::Receiver<bool>>) -> bool {
    stop.as_ref()
        .is_some_and(|rx| *rx.borrow() || rx.has_changed().is_err())
}

async fn execute_claim(
    deps: RuntimeMaintenanceDeps,
    claim: MaintenanceClaim,
    lease_ttl: time::Duration,
    timeout: time::Duration,
) -> Result<SchedulerTickSummary> {
    let mut summary = SchedulerTickSummary::default();
    let result = run_with_lease_heartbeat(
        lease_ttl,
        |now| {
            deps.store
                .renew_maintenance_claim(&claim, now, now + lease_ttl)
        },
        async {
            Ok(
                match tokio::time::timeout(
                    std::time::Duration::try_from(timeout)?,
                    execute(&deps, &claim),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_) => Err(failure(
                        MaintenanceFailureCode::RetryableDependency,
                        "idempotent FTS backfill timed out",
                    )),
                },
            )
        },
    )
    .await;
    let result = match result {
        LeaseBoundWorkOutcome::Completed(result) => result?,
        LeaseBoundWorkOutcome::LeaseLost => {
            summary.stale_fence_count = 1;
            return Ok(summary);
        }
        LeaseBoundWorkOutcome::HeartbeatFailed(error) => return Err(error),
    };
    let applied = deps
        .store
        .finish_maintenance_claim(&claim, result.clone(), OffsetDateTime::now_utc())
        .await?;
    if applied != SchedulerMutationOutcome::Applied {
        summary.stale_fence_count = 1;
        return Ok(summary);
    }
    match result {
        Ok(success) if success.continuation.is_some() => summary.continued_count = 1,
        Ok(_) => summary.executed_count = 1,
        Err(error) => match error.code {
            MaintenanceFailureCode::RetryableDependency => summary.retry_scheduled_count = 1,
            MaintenanceFailureCode::OutcomeUnknown => summary.recovery_required_count = 1,
            _ => summary.failed_count = 1,
        },
    }
    Ok(summary)
}

async fn execute(
    deps: &RuntimeMaintenanceDeps,
    claim: &MaintenanceClaim,
) -> std::result::Result<MaintenanceSuccess, MaintenanceFailure> {
    if claim.job.job_type != "memory_fts.backfill" {
        return Err(failure(
            MaintenanceFailureCode::Unsupported,
            "unsupported maintenance job type",
        ));
    }
    let payload: serde_json::Value =
        serde_json::from_str(&claim.job.payload_json).map_err(|_| {
            failure(
                MaintenanceFailureCode::InvalidInput,
                "invalid FTS payload JSON",
            )
        })?;
    if !payload.is_object() {
        return Err(failure(
            MaintenanceFailureCode::InvalidInput,
            "FTS payload must be an object",
        ));
    }
    let limit = match payload.get("batch_size") {
        None => 100,
        Some(value) => value
            .as_u64()
            .filter(|n| (1..=10_000).contains(n))
            .ok_or_else(|| {
                failure(
                    MaintenanceFailureCode::InvalidInput,
                    "FTS batch_size must be between 1 and 10000",
                )
            })? as usize,
    };
    let status = deps.fts.backfill_memory_fts(limit).await.map_err(|_| {
        failure(
            MaintenanceFailureCode::RetryableDependency,
            "idempotent FTS backend unavailable",
        )
    })?;
    Ok(MaintenanceSuccess {
        output_json:
            serde_json::json!({"inserted_count":status.inserted_count,"ready":status.ready})
                .to_string(),
        continuation: (!status.ready).then(|| {
            MaintenanceJobRecord::pending(
                claim.job.job_type.clone(),
                claim.job.payload_json.clone(),
                OffsetDateTime::now_utc(),
            )
        }),
    })
}

fn failure(code: MaintenanceFailureCode, message: &str) -> MaintenanceFailure {
    MaintenanceFailure {
        code,
        message: message.into(),
    }
}
