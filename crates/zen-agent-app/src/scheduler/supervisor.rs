use std::sync::{Arc, RwLock};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;

use crate::ZenAgentApp;

use super::{
    SchedulerRuntimeConfig, SchedulerTickSummary, SchedulerWorkerConfig, SchedulerWorkerKind,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerWorkerState {
    Disabled,
    Unavailable,
    Starting,
    Idle,
    Running,
    Throttled,
    Stopping,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerWorkerSnapshot {
    pub kind: SchedulerWorkerKind,
    pub state: SchedulerWorkerState,
    pub last_tick_at: Option<OffsetDateTime>,
    pub last_success_at: Option<OffsetDateTime>,
    pub last_heartbeat_at: Option<OffsetDateTime>,
    pub last_error_code: Option<String>,
    pub completed_tick_count: u64,
    pub failed_tick_count: u64,
    pub skipped_overlap_count: u64,
    pub throttle_multiplier: u8,
    pub last_duration_ms: Option<u64>,
    pub claimed_count: u64,
    pub executed_count: u64,
    pub continued_count: u64,
    pub failed_count: u64,
    pub retry_scheduled_count: u64,
    pub dead_lettered_count: u64,
    pub recovery_required_count: u64,
    pub stale_fence_count: u64,
    pub claim_conflict_count: u64,
    pub deduplicated_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRuntimeSnapshot {
    pub enabled: bool,
    pub holder_id: String,
    pub started_at: Option<OffsetDateTime>,
    pub workers: Vec<SchedulerWorkerSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerShutdownOutcome {
    Drained,
    TimedOutWithLeasesPreserved,
}

#[async_trait]
pub trait SchedulerWorkerRuntime: Send + Sync + 'static {
    fn worker_available(&self, _kind: SchedulerWorkerKind) -> bool {
        true
    }

    async fn run_scheduler_worker_with_shutdown(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: OffsetDateTime,
        _stop: tokio::sync::watch::Receiver<bool>,
    ) -> Result<SchedulerTickSummary> {
        self.run_scheduler_worker_once(kind, runtime, now).await
    }

    async fn run_scheduler_worker_once(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary>;
}

#[async_trait]
impl SchedulerWorkerRuntime for ZenAgentApp {
    fn worker_available(&self, kind: SchedulerWorkerKind) -> bool {
        kind != SchedulerWorkerKind::Maintenance || self.maintenance_available()
    }

    async fn run_scheduler_worker_with_shutdown(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: OffsetDateTime,
        stop: tokio::sync::watch::Receiver<bool>,
    ) -> Result<SchedulerTickSummary> {
        if kind == SchedulerWorkerKind::Maintenance {
            self.run_maintenance_worker(runtime, now, Some(stop)).await
        } else {
            ZenAgentApp::run_scheduler_worker_once(self, kind, runtime, now).await
        }
    }

    async fn run_scheduler_worker_once(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        ZenAgentApp::run_scheduler_worker_once(self, kind, runtime, now).await
    }
}

pub struct SchedulerSupervisor;

pub struct SchedulerSupervisorHandle {
    stop_tx: tokio::sync::watch::Sender<bool>,
    snapshot: Arc<RwLock<SchedulerRuntimeSnapshot>>,
    join_task: Option<tokio::task::JoinHandle<Result<()>>>,
    force_tx: Option<tokio::sync::oneshot::Sender<()>>,
    shutdown_grace: std::time::Duration,
}

#[derive(Clone)]
pub struct SchedulerSupervisorSnapshotReader {
    snapshot: Arc<RwLock<SchedulerRuntimeSnapshot>>,
}

impl SchedulerSupervisorSnapshotReader {
    pub fn from_snapshot(snapshot: SchedulerRuntimeSnapshot) -> Self {
        Self {
            snapshot: Arc::new(RwLock::new(snapshot)),
        }
    }
    pub fn snapshot(&self) -> SchedulerRuntimeSnapshot {
        self.snapshot
            .read()
            .expect("scheduler snapshot poisoned")
            .clone()
    }
}

#[derive(Clone)]
pub struct SchedulerSupervisorStopSignal {
    stop_tx: tokio::sync::watch::Sender<bool>,
}

impl SchedulerSupervisor {
    pub fn start(
        app: ZenAgentApp,
        config: SchedulerRuntimeConfig,
    ) -> Result<SchedulerSupervisorHandle> {
        Self::start_with_runtime(Arc::new(app), config)
    }

    pub fn start_with_runtime(
        runtime: Arc<dyn SchedulerWorkerRuntime>,
        config: SchedulerRuntimeConfig,
    ) -> Result<SchedulerSupervisorHandle> {
        config.validate()?;
        let enabled = config.enabled;
        let snapshot = Arc::new(RwLock::new(SchedulerRuntimeSnapshot {
            enabled,
            holder_id: config.holder_id.clone(),
            started_at: enabled.then(OffsetDateTime::now_utc),
            workers: worker_kinds()
                .into_iter()
                .map(|kind| SchedulerWorkerSnapshot {
                    kind,
                    state: if !worker_enabled(kind, &config) {
                        SchedulerWorkerState::Disabled
                    } else if !runtime.worker_available(kind) {
                        SchedulerWorkerState::Unavailable
                    } else {
                        SchedulerWorkerState::Starting
                    },
                    last_tick_at: None,
                    last_success_at: None,
                    last_heartbeat_at: None,
                    last_error_code: (worker_enabled(kind, &config)
                        && !runtime.worker_available(kind))
                    .then(|| "maintenance.backend_unavailable".to_owned()),
                    completed_tick_count: 0,
                    failed_tick_count: 0,
                    skipped_overlap_count: 0,
                    throttle_multiplier: 1,
                    last_duration_ms: None,
                    claimed_count: 0,
                    executed_count: 0,
                    continued_count: 0,
                    failed_count: 0,
                    retry_scheduled_count: 0,
                    dead_lettered_count: 0,
                    recovery_required_count: 0,
                    stale_fence_count: 0,
                    claim_conflict_count: 0,
                    deduplicated_count: 0,
                })
                .collect(),
        }));
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let mut workers = tokio::task::JoinSet::new();
        for kind in worker_kinds() {
            if !worker_enabled(kind, &config) || !runtime.worker_available(kind) {
                continue;
            }
            workers.spawn(run_worker_loop(
                runtime.clone(),
                config.clone(),
                kind,
                worker_config(kind, &config).clone(),
                stop_rx.clone(),
                snapshot.clone(),
            ));
        }
        let (force_tx, mut force_rx) = tokio::sync::oneshot::channel();
        let final_snapshot = snapshot.clone();
        let join_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = &mut force_rx => {
                        workers.abort_all();
                        while workers.join_next().await.is_some() {}
                        for kind in worker_kinds() {
                            update_worker(&final_snapshot, kind, |state| {
                                if !matches!(state.state, SchedulerWorkerState::Disabled | SchedulerWorkerState::Unavailable | SchedulerWorkerState::Stopped) {
                                    state.state = SchedulerWorkerState::Stopped;
                                    state.last_error_code = Some("scheduler.shutdown.leases_preserved".into());
                                }
                            });
                        }
                        return Ok(());
                    }
                    joined = workers.join_next() => match joined {
                        None => return Ok(()),
                        Some(Ok(())) => {},
                        Some(Err(error)) => {
                            workers.abort_all();
                            while workers.join_next().await.is_some() {}
                            return Err(error.into());
                        }
                    }
                }
            }
        });
        Ok(SchedulerSupervisorHandle {
            stop_tx,
            snapshot,
            join_task: Some(join_task),
            force_tx: Some(force_tx),
            shutdown_grace: config.shutdown_grace,
        })
    }
}

impl SchedulerSupervisorHandle {
    pub fn snapshot_reader(&self) -> SchedulerSupervisorSnapshotReader {
        SchedulerSupervisorSnapshotReader {
            snapshot: self.snapshot.clone(),
        }
    }
    pub fn stop_signal(&self) -> SchedulerSupervisorStopSignal {
        SchedulerSupervisorStopSignal {
            stop_tx: self.stop_tx.clone(),
        }
    }

    pub fn snapshot(&self) -> SchedulerRuntimeSnapshot {
        self.snapshot
            .read()
            .expect("scheduler snapshot poisoned")
            .clone()
    }

    pub async fn shutdown(mut self) -> Result<SchedulerShutdownOutcome> {
        let _ = self.stop_tx.send(true);
        let mut join_task = self.join_task.take().expect("scheduler join task");
        match tokio::time::timeout(self.shutdown_grace, &mut join_task).await {
            Ok(result) => {
                result??;
                Ok(SchedulerShutdownOutcome::Drained)
            }
            Err(_) => {
                if let Some(force) = self.force_tx.take() {
                    let _ = force.send(());
                }
                join_task.await??;
                Ok(SchedulerShutdownOutcome::TimedOutWithLeasesPreserved)
            }
        }
    }
}

impl Drop for SchedulerSupervisorHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        if let Some(force) = self.force_tx.take() {
            let _ = force.send(());
        }
        // Detach the root joiner so it can abort and drain all owned workers.
    }
}

impl SchedulerSupervisorStopSignal {
    pub fn stop(&self) {
        let _ = self.stop_tx.send(true);
    }
}

async fn run_worker_loop(
    runtime: Arc<dyn SchedulerWorkerRuntime>,
    runtime_config: SchedulerRuntimeConfig,
    kind: SchedulerWorkerKind,
    worker: SchedulerWorkerConfig,
    mut stop_rx: tokio::sync::watch::Receiver<bool>,
    snapshot: Arc<RwLock<SchedulerRuntimeSnapshot>>,
) {
    update_worker(&snapshot, kind, |state| {
        state.state = SchedulerWorkerState::Idle
    });
    let mut interval = tokio::time::interval(worker.interval);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval.tick().await;
    let mut throttle_multiplier = 1_u8;
    loop {
        if *stop_rx.borrow() {
            break;
        }
        tokio::select! {
            biased;
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    break;
                }
            }
            _ = interval.tick() => {
                let started = tokio::time::Instant::now();
                let tick_at = OffsetDateTime::now_utc();
                update_worker(&snapshot, kind, |state| {
                    state.state = SchedulerWorkerState::Running;
                    state.last_tick_at = Some(tick_at);
                    state.last_heartbeat_at = Some(tick_at);
                });
                match runtime.run_scheduler_worker_with_shutdown(kind, &runtime_config, tick_at, stop_rx.clone()).await {
                    Ok(summary) => {
                        throttle_multiplier = 1;
                        let finished = OffsetDateTime::now_utc();
                        update_worker(&snapshot, kind, |state| {
                            state.state = SchedulerWorkerState::Idle;
                            state.last_success_at = Some(finished);
                            state.last_heartbeat_at = Some(finished);
                            state.last_error_code = None;
                            state.completed_tick_count = state.completed_tick_count.saturating_add(1);
                            state.throttle_multiplier = 1;
                            state.last_duration_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
                            state.claimed_count = state.claimed_count.saturating_add(u64::try_from(summary.claimed_count).unwrap_or(u64::MAX));
                            state.executed_count = state.executed_count.saturating_add(u64::try_from(summary.executed_count).unwrap_or(u64::MAX));
                            state.continued_count = state.continued_count.saturating_add(u64::try_from(summary.continued_count).unwrap_or(u64::MAX));
                            state.failed_count = state.failed_count.saturating_add(u64::try_from(summary.failed_count).unwrap_or(u64::MAX));
                            state.retry_scheduled_count = state.retry_scheduled_count.saturating_add(u64::try_from(summary.retry_scheduled_count).unwrap_or(u64::MAX));
                            state.dead_lettered_count = state.dead_lettered_count.saturating_add(u64::try_from(summary.dead_lettered_count).unwrap_or(u64::MAX));
                            state.recovery_required_count = state.recovery_required_count.saturating_add(u64::try_from(summary.recovery_required_count).unwrap_or(u64::MAX));
                            state.stale_fence_count = state.stale_fence_count.saturating_add(u64::try_from(summary.stale_fence_count).unwrap_or(u64::MAX));
                            state.claim_conflict_count = state.claim_conflict_count.saturating_add(u64::try_from(summary.claim_conflict_count).unwrap_or(u64::MAX));
                            state.deduplicated_count = state.deduplicated_count.saturating_add(u64::try_from(summary.deduplicated_count).unwrap_or(u64::MAX));
                            state.skipped_overlap_count = state.skipped_overlap_count.saturating_add(
                                elapsed_intervals(started.elapsed(), worker.interval),
                            );
                        });
                    }
                    Err(_) => {
                        throttle_multiplier = throttle_multiplier.saturating_mul(2).min(8);
                        update_worker(&snapshot, kind, |state| {
                            state.state = SchedulerWorkerState::Throttled;
                            state.last_error_code = Some("scheduler.worker.infrastructure_failure".to_owned());
                            state.failed_tick_count = state.failed_tick_count.saturating_add(1);
                            state.throttle_multiplier = throttle_multiplier;
                            state.last_duration_ms = Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
                            state.skipped_overlap_count = state.skipped_overlap_count.saturating_add(
                                elapsed_intervals(started.elapsed(), worker.interval),
                            );
                        });
                        let extra = worker.interval.saturating_mul(u32::from(throttle_multiplier.saturating_sub(1)));
                        tokio::select! {
                            changed = stop_rx.changed() => {
                                if changed.is_err() || *stop_rx.borrow() { break; }
                            }
                            _ = tokio::time::sleep(extra) => {
                                update_worker(&snapshot, kind, |state| state.state = SchedulerWorkerState::Idle);
                            }
                        }
                    }
                }
            }
        }
    }
    update_worker(&snapshot, kind, |state| {
        state.state = SchedulerWorkerState::Stopping;
    });
    update_worker(&snapshot, kind, |state| {
        state.state = SchedulerWorkerState::Stopped;
    });
}

fn update_worker(
    snapshot: &Arc<RwLock<SchedulerRuntimeSnapshot>>,
    kind: SchedulerWorkerKind,
    update: impl FnOnce(&mut SchedulerWorkerSnapshot),
) {
    let mut snapshot = snapshot.write().expect("scheduler snapshot poisoned");
    if let Some(worker) = snapshot
        .workers
        .iter_mut()
        .find(|worker| worker.kind == kind)
    {
        update(worker);
    }
}

fn elapsed_intervals(elapsed: std::time::Duration, interval: std::time::Duration) -> u64 {
    if interval.is_zero() {
        return 0;
    }
    u64::try_from(elapsed.as_nanos() / interval.as_nanos()).unwrap_or(u64::MAX)
}

fn worker_kinds() -> [SchedulerWorkerKind; 4] {
    [
        SchedulerWorkerKind::Maintenance,
        SchedulerWorkerKind::BackgroundJob,
        SchedulerWorkerKind::StewardshipTrigger,
        SchedulerWorkerKind::ScheduledAutomation,
    ]
}

fn worker_config(
    kind: SchedulerWorkerKind,
    config: &SchedulerRuntimeConfig,
) -> &SchedulerWorkerConfig {
    match kind {
        SchedulerWorkerKind::Maintenance => &config.maintenance,
        SchedulerWorkerKind::BackgroundJob => &config.background_jobs,
        SchedulerWorkerKind::StewardshipTrigger => &config.stewardship_triggers,
        SchedulerWorkerKind::ScheduledAutomation => &config.scheduled_automations,
    }
}

fn worker_enabled(kind: SchedulerWorkerKind, config: &SchedulerRuntimeConfig) -> bool {
    config.enabled
        && worker_config(kind, config).enabled
        && (matches!(
            kind,
            SchedulerWorkerKind::BackgroundJob | SchedulerWorkerKind::Maintenance
        ) || config.stewardship_enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct BlockingWorkerRuntime {
        started: Arc<tokio::sync::Notify>,
        hang: bool,
    }

    #[async_trait]
    impl SchedulerWorkerRuntime for BlockingWorkerRuntime {
        async fn run_scheduler_worker_once(
            &self,
            _kind: SchedulerWorkerKind,
            _runtime: &SchedulerRuntimeConfig,
            _now: OffsetDateTime,
        ) -> Result<SchedulerTickSummary> {
            self.started.notify_waiters();
            if self.hang {
                std::future::pending::<()>().await;
            }
            Ok(SchedulerTickSummary::default())
        }
    }

    fn single_worker_config(grace: Duration) -> SchedulerRuntimeConfig {
        let mut config = SchedulerRuntimeConfig::manual_background_defaults();
        config.enabled = true;
        config.stewardship_enabled = false;
        config.shutdown_grace = grace;
        config.background_jobs.enabled = true;
        config.background_jobs.interval = Duration::from_millis(10);
        config.maintenance.enabled = false;
        config.stewardship_triggers.enabled = false;
        config.scheduled_automations.enabled = false;
        config
    }

    #[tokio::test]
    async fn supervisor_shutdown_preserves_in_flight_leases_on_grace_timeout() -> Result<()> {
        // 1. Clean drain returns Drained.
        let started = Arc::new(tokio::sync::Notify::new());
        let handle = SchedulerSupervisor::start_with_runtime(
            Arc::new(BlockingWorkerRuntime {
                started: started.clone(),
                hang: false,
            }),
            single_worker_config(Duration::from_secs(1)),
        )?;
        started.notified().await;
        assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);

        // 2. Hanging in-flight tick times out grace period and preserves leases without fabricating completion.
        let started = Arc::new(tokio::sync::Notify::new());
        let handle = SchedulerSupervisor::start_with_runtime(
            Arc::new(BlockingWorkerRuntime {
                started: started.clone(),
                hang: true,
            }),
            single_worker_config(Duration::from_millis(50)),
        )?;
        started.notified().await;
        let reader = handle.snapshot_reader();
        let outcome = handle.shutdown().await?;
        assert_eq!(
            outcome,
            SchedulerShutdownOutcome::TimedOutWithLeasesPreserved
        );
        let bg = reader
            .snapshot()
            .workers
            .into_iter()
            .find(|w| w.kind == SchedulerWorkerKind::BackgroundJob)
            .expect("background worker snapshot");
        assert_eq!(bg.state, SchedulerWorkerState::Stopped);
        assert_eq!(
            bg.last_error_code.as_deref(),
            Some("scheduler.shutdown.leases_preserved")
        );
        assert_eq!(bg.executed_count, 0);
        Ok(())
    }
}
