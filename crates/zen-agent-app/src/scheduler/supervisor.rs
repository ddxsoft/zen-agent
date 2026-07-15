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
    async fn run_scheduler_worker_once(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary>;
}

#[async_trait]
impl SchedulerWorkerRuntime for ZenAgentApp {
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
    join_task: tokio::task::JoinHandle<Result<()>>,
    shutdown_grace: std::time::Duration,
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
                    state: if worker_enabled(kind, &config) {
                        SchedulerWorkerState::Starting
                    } else {
                        SchedulerWorkerState::Disabled
                    },
                    last_tick_at: None,
                    last_success_at: None,
                    last_heartbeat_at: None,
                    last_error_code: None,
                    completed_tick_count: 0,
                    failed_tick_count: 0,
                    skipped_overlap_count: 0,
                    throttle_multiplier: 1,
                })
                .collect(),
        }));
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let mut workers = tokio::task::JoinSet::new();
        for kind in worker_kinds() {
            if !worker_enabled(kind, &config) {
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
        let join_task = tokio::spawn(async move {
            while let Some(joined) = workers.join_next().await {
                joined?;
            }
            Ok(())
        });
        Ok(SchedulerSupervisorHandle {
            stop_tx,
            snapshot,
            join_task,
            shutdown_grace: config.shutdown_grace,
        })
    }
}

impl SchedulerSupervisorHandle {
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

    pub async fn shutdown(self) -> Result<SchedulerShutdownOutcome> {
        let _ = self.stop_tx.send(true);
        let mut join_task = self.join_task;
        match tokio::time::timeout(self.shutdown_grace, &mut join_task).await {
            Ok(result) => {
                result??;
                Ok(SchedulerShutdownOutcome::Drained)
            }
            Err(_) => {
                join_task.abort();
                Ok(SchedulerShutdownOutcome::TimedOutWithLeasesPreserved)
            }
        }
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
                match runtime.run_scheduler_worker_once(kind, &runtime_config, tick_at).await {
                    Ok(_) => {
                        throttle_multiplier = 1;
                        let finished = OffsetDateTime::now_utc();
                        update_worker(&snapshot, kind, |state| {
                            state.state = SchedulerWorkerState::Idle;
                            state.last_success_at = Some(finished);
                            state.last_heartbeat_at = Some(finished);
                            state.last_error_code = None;
                            state.completed_tick_count = state.completed_tick_count.saturating_add(1);
                            state.throttle_multiplier = 1;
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

fn worker_kinds() -> [SchedulerWorkerKind; 3] {
    [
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
        SchedulerWorkerKind::BackgroundJob => &config.background_jobs,
        SchedulerWorkerKind::StewardshipTrigger => &config.stewardship_triggers,
        SchedulerWorkerKind::ScheduledAutomation => &config.scheduled_automations,
    }
}

fn worker_enabled(kind: SchedulerWorkerKind, config: &SchedulerRuntimeConfig) -> bool {
    config.enabled
        && worker_config(kind, config).enabled
        && (kind == SchedulerWorkerKind::BackgroundJob || config.stewardship_enabled)
}
