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

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use zen_agent_domain::{
        MaintenanceJobId, MaintenanceRecoverySummary, MemoryFtsBackfillStatus,
    };

    #[derive(Default)]
    struct StubMaintenanceStore {
        recover_calls: AtomicUsize,
        claim_calls: AtomicUsize,
        finish_calls: AtomicUsize,
        queued_claims: Mutex<Vec<MaintenanceClaim>>,
        finished_results: Mutex<Vec<std::result::Result<MaintenanceSuccess, MaintenanceFailure>>>,
    }

    #[async_trait]
    impl MaintenanceJobStorePort for StubMaintenanceStore {
        async fn create_maintenance_job(
            &self,
            job: MaintenanceJobRecord,
        ) -> Result<MaintenanceJobRecord> {
            Ok(job)
        }
        async fn get_maintenance_job(
            &self,
            _maintenance_job_id: &MaintenanceJobId,
        ) -> Result<Option<MaintenanceJobRecord>> {
            Ok(None)
        }
        async fn claim_due_maintenance_jobs(
            &self,
            _now: OffsetDateTime,
            _holder_id: &str,
            _lease_ttl: time::Duration,
            _limit: usize,
        ) -> Result<Vec<MaintenanceClaim>> {
            self.claim_calls.fetch_add(1, Ordering::SeqCst);
            Ok(std::mem::take(&mut *self.queued_claims.lock().unwrap()))
        }
        async fn renew_maintenance_claim(
            &self,
            _claim: &MaintenanceClaim,
            _now: OffsetDateTime,
            _renewed_until: OffsetDateTime,
        ) -> Result<SchedulerMutationOutcome> {
            Ok(SchedulerMutationOutcome::Applied)
        }
        async fn finish_maintenance_claim(
            &self,
            _claim: &MaintenanceClaim,
            result: std::result::Result<MaintenanceSuccess, MaintenanceFailure>,
            _now: OffsetDateTime,
        ) -> Result<SchedulerMutationOutcome> {
            self.finish_calls.fetch_add(1, Ordering::SeqCst);
            self.finished_results.lock().unwrap().push(result);
            Ok(SchedulerMutationOutcome::Applied)
        }
        async fn recover_expired_maintenance_jobs(
            &self,
            _now: OffsetDateTime,
            _limit: usize,
        ) -> Result<MaintenanceRecoverySummary> {
            self.recover_calls.fetch_add(1, Ordering::SeqCst);
            Ok(MaintenanceRecoverySummary::default())
        }
        async fn list_runnable_maintenance_jobs(
            &self,
            _now: OffsetDateTime,
            _limit: usize,
        ) -> Result<Vec<MaintenanceJobRecord>> {
            Ok(Vec::new())
        }
    }

    #[derive(Default)]
    struct StubFtsPort {
        backfill_calls: AtomicUsize,
        fail: bool,
    }

    #[async_trait]
    impl MemoryFtsMaintenancePort for StubFtsPort {
        async fn backfill_memory_fts(&self, limit: usize) -> Result<MemoryFtsBackfillStatus> {
            self.backfill_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                anyhow::bail!("fts backend down");
            }
            Ok(MemoryFtsBackfillStatus {
                inserted_count: limit as u32,
                covered_memory_count: limit as u32,
                total_memory_count: limit as u32,
                ready: true,
            })
        }
    }

    fn make_claim(job_type: &str, payload_json: &str) -> MaintenanceClaim {
        let now = OffsetDateTime::now_utc();
        MaintenanceClaim {
            job: MaintenanceJobRecord::pending(job_type.to_owned(), payload_json.to_owned(), now),
            holder_id: "worker-1".to_owned(),
            fencing_token: 1,
            lease_expires_at: now + time::Duration::seconds(30),
        }
    }

    #[tokio::test]
    async fn maintenance_disabled_config_skips_without_touching_store_or_fts() -> Result<()> {
        let store = Arc::new(StubMaintenanceStore::default());
        let fts = Arc::new(StubFtsPort::default());
        let service = MaintenanceService::new(RuntimeMaintenanceDeps {
            store: store.clone(),
            fts: fts.clone(),
        });
        let mut config = SchedulerRuntimeConfig::manual_background_defaults();
        config.enabled = true;
        config.maintenance.enabled = false;

        let summary = service
            .run_once(&config, OffsetDateTime::now_utc(), None)
            .await?;

        assert_eq!(summary, SchedulerTickSummary::default());
        assert_eq!(store.recover_calls.load(Ordering::SeqCst), 0);
        assert_eq!(store.claim_calls.load(Ordering::SeqCst), 0);
        assert_eq!(fts.backfill_calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[tokio::test]
    async fn maintenance_backfill_executes_once_and_maps_fts_failure_to_retryable() -> Result<()> {
        let store = Arc::new(StubMaintenanceStore {
            queued_claims: Mutex::new(vec![make_claim(
                "memory_fts.backfill",
                r#"{"batch_size": 10}"#,
            )]),
            ..Default::default()
        });
        let fts = Arc::new(StubFtsPort {
            fail: true,
            ..Default::default()
        });
        let service = MaintenanceService::new(RuntimeMaintenanceDeps {
            store: store.clone(),
            fts: fts.clone(),
        });
        let mut config = SchedulerRuntimeConfig::manual_background_defaults();
        config.enabled = true;
        config.maintenance.enabled = true;

        let summary = service
            .run_once(&config, OffsetDateTime::now_utc(), None)
            .await?;

        assert_eq!(summary.claimed_count, 1);
        assert_eq!(summary.retry_scheduled_count, 1);
        assert_eq!(fts.backfill_calls.load(Ordering::SeqCst), 1);
        assert_eq!(store.finish_calls.load(Ordering::SeqCst), 1);
        let finished = store.finished_results.lock().unwrap();
        let err = finished[0]
            .as_ref()
            .expect_err("fts failure must record error");
        assert_eq!(err.code, MaintenanceFailureCode::RetryableDependency);
        Ok(())
    }

    #[tokio::test]
    async fn maintenance_unsupported_job_type_fails_without_calling_fts() -> Result<()> {
        let store = Arc::new(StubMaintenanceStore {
            queued_claims: Mutex::new(vec![make_claim("unknown.job", "{}")]),
            ..Default::default()
        });
        let fts = Arc::new(StubFtsPort::default());
        let service = MaintenanceService::new(RuntimeMaintenanceDeps {
            store: store.clone(),
            fts: fts.clone(),
        });
        let mut config = SchedulerRuntimeConfig::manual_background_defaults();
        config.enabled = true;
        config.maintenance.enabled = true;

        let summary = service
            .run_once(&config, OffsetDateTime::now_utc(), None)
            .await?;

        assert_eq!(summary.claimed_count, 1);
        assert_eq!(summary.failed_count, 1);
        assert_eq!(fts.backfill_calls.load(Ordering::SeqCst), 0);
        let finished = store.finished_results.lock().unwrap();
        let err = finished[0]
            .as_ref()
            .expect_err("unsupported job must record failure");
        assert_eq!(err.code, MaintenanceFailureCode::Unsupported);
        Ok(())
    }
}
