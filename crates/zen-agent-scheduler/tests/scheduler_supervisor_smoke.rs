use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_scheduler::{
    SchedulerRuntimeConfig, SchedulerShutdownOutcome, SchedulerSupervisor, SchedulerTickSummary,
    SchedulerWorkerKind, SchedulerWorkerRuntime, SchedulerWorkerState,
};

#[derive(Default)]
struct RecordingRuntime {
    calls: Mutex<HashMap<SchedulerWorkerKind, usize>>,
    fail_kind: Option<SchedulerWorkerKind>,
}

#[async_trait]
impl SchedulerWorkerRuntime for RecordingRuntime {
    async fn run_scheduler_worker_once(
        &self,
        kind: SchedulerWorkerKind,
        _runtime: &SchedulerRuntimeConfig,
        _now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        *self.calls.lock().expect("calls").entry(kind).or_default() += 1;
        if self.fail_kind == Some(kind) {
            anyhow::bail!("injected worker failure");
        }
        Ok(SchedulerTickSummary::default())
    }
}

#[derive(Default)]
struct BlockingRuntime {
    calls: AtomicUsize,
    release: tokio::sync::Notify,
}

struct SequenceRuntime {
    failures: Mutex<VecDeque<bool>>,
}

struct SummaryRuntime;

#[async_trait]
impl SchedulerWorkerRuntime for SummaryRuntime {
    async fn run_scheduler_worker_once(
        &self,
        _kind: SchedulerWorkerKind,
        _runtime: &SchedulerRuntimeConfig,
        _now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        Ok(SchedulerTickSummary {
            claimed_count: 2,
            executed_count: 1,
            retry_scheduled_count: 1,
            stale_fence_count: 1,
            claim_conflict_count: 3,
            deduplicated_count: 4,
            ..Default::default()
        })
    }
}

#[tokio::test(start_paused = true)]
async fn scheduler_snapshot_reader_observes_folded_metrics_without_shutdown_authority() -> Result<()>
{
    let mut config = SchedulerRuntimeConfig::manual_background_defaults();
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    let handle = SchedulerSupervisor::start_with_runtime(Arc::new(SummaryRuntime), config)?;
    let reader = handle.snapshot_reader();
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    let worker = reader
        .snapshot()
        .workers
        .into_iter()
        .find(|worker| worker.kind == SchedulerWorkerKind::BackgroundJob)
        .expect("background worker");
    assert_eq!(worker.claimed_count, 2);
    assert_eq!(worker.executed_count, 1);
    assert_eq!(worker.retry_scheduled_count, 1);
    assert_eq!(worker.stale_fence_count, 1);
    assert_eq!(worker.claim_conflict_count, 3);
    assert_eq!(worker.deduplicated_count, 4);
    assert!(worker.last_duration_ms.is_some());
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    Ok(())
}

#[async_trait]
impl SchedulerWorkerRuntime for SequenceRuntime {
    async fn run_scheduler_worker_once(
        &self,
        _kind: SchedulerWorkerKind,
        _runtime: &SchedulerRuntimeConfig,
        _now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        if self
            .failures
            .lock()
            .expect("failures")
            .pop_front()
            .unwrap_or(false)
        {
            anyhow::bail!("injected infrastructure failure");
        }
        Ok(SchedulerTickSummary::default())
    }
}

#[async_trait]
impl SchedulerWorkerRuntime for BlockingRuntime {
    async fn run_scheduler_worker_once(
        &self,
        _kind: SchedulerWorkerKind,
        _runtime: &SchedulerRuntimeConfig,
        _now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.release.notified().await;
        }
        Ok(SchedulerTickSummary::default())
    }
}

#[tokio::test(start_paused = true)]
async fn one_worker_failure_does_not_stop_other_workers() -> Result<()> {
    let runtime = Arc::new(RecordingRuntime {
        fail_kind: Some(SchedulerWorkerKind::StewardshipTrigger),
        ..Default::default()
    });
    let mut config = SchedulerRuntimeConfig::manual_automation_defaults();
    config.holder_id = "supervisor-isolation".to_owned();
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    config.stewardship_triggers.interval = std::time::Duration::from_secs(1);
    config.scheduled_automations.interval = std::time::Duration::from_secs(1);
    let handle = SchedulerSupervisor::start_with_runtime(runtime.clone(), config)?;

    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(5)).await;
    tokio::task::yield_now().await;
    let calls = runtime.calls.lock().expect("calls").clone();
    assert!(
        calls
            .get(&SchedulerWorkerKind::BackgroundJob)
            .copied()
            .unwrap_or(0)
            >= 1
    );
    assert!(
        calls
            .get(&SchedulerWorkerKind::ScheduledAutomation)
            .copied()
            .unwrap_or(0)
            >= 1
    );
    assert!(
        calls
            .get(&SchedulerWorkerKind::StewardshipTrigger)
            .copied()
            .unwrap_or(0)
            >= 1
    );
    let snapshot = handle.snapshot();
    assert!(snapshot.workers.iter().any(|worker| {
        worker.kind == SchedulerWorkerKind::StewardshipTrigger && worker.failed_tick_count >= 1
    }));
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn disabled_scheduler_starts_no_workers() -> Result<()> {
    let runtime = Arc::new(RecordingRuntime::default());
    let mut config = SchedulerRuntimeConfig::manual_automation_defaults();
    config.enabled = false;
    let handle = SchedulerSupervisor::start_with_runtime(runtime.clone(), config)?;
    tokio::time::advance(std::time::Duration::from_secs(10)).await;
    tokio::task::yield_now().await;
    assert!(runtime.calls.lock().expect("calls").is_empty());
    assert!(handle
        .snapshot()
        .workers
        .iter()
        .all(|worker| worker.state == SchedulerWorkerState::Disabled));
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn slow_tick_is_not_overlapped() -> Result<()> {
    let runtime = Arc::new(BlockingRuntime::default());
    let mut config = SchedulerRuntimeConfig::manual_background_defaults();
    config.holder_id = "supervisor-no-overlap".to_owned();
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    let handle = SchedulerSupervisor::start_with_runtime(runtime.clone(), config)?;
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    wait_for_calls(&runtime.calls, 1).await;

    tokio::time::advance(std::time::Duration::from_secs(3)).await;
    tokio::task::yield_now().await;
    assert_eq!(runtime.calls.load(Ordering::SeqCst), 1);
    runtime.release.notify_waiters();
    tokio::task::yield_now().await;
    let snapshot = handle.snapshot();
    let background = snapshot
        .workers
        .iter()
        .find(|worker| worker.kind == SchedulerWorkerKind::BackgroundJob)
        .expect("background snapshot");
    assert!(background.skipped_overlap_count >= 3);
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn shutdown_waits_for_in_flight_tick_and_starts_no_new_tick() -> Result<()> {
    let runtime = Arc::new(BlockingRuntime::default());
    let mut config = SchedulerRuntimeConfig::manual_background_defaults();
    config.holder_id = "supervisor-drain".to_owned();
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    let handle = SchedulerSupervisor::start_with_runtime(runtime.clone(), config)?;
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    wait_for_calls(&runtime.calls, 1).await;

    let shutdown = tokio::spawn(handle.shutdown());
    tokio::task::yield_now().await;
    assert!(!shutdown.is_finished());
    runtime.release.notify_waiters();
    assert_eq!(shutdown.await??, SchedulerShutdownOutcome::Drained);
    tokio::time::advance(std::time::Duration::from_secs(5)).await;
    assert_eq!(runtime.calls.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn shutdown_timeout_preserves_in_flight_worker_ownership() -> Result<()> {
    let runtime = Arc::new(BlockingRuntime::default());
    let mut config = SchedulerRuntimeConfig::manual_background_defaults();
    config.holder_id = "supervisor-timeout".to_owned();
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    config.shutdown_grace = std::time::Duration::from_secs(2);
    let handle = SchedulerSupervisor::start_with_runtime(runtime.clone(), config)?;
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    wait_for_calls(&runtime.calls, 1).await;

    let shutdown = tokio::spawn(handle.shutdown());
    tokio::task::yield_now().await;
    assert!(!shutdown.is_finished());
    tokio::time::advance(std::time::Duration::from_secs(2)).await;
    tokio::task::yield_now().await;
    assert_eq!(
        shutdown.await??,
        SchedulerShutdownOutcome::TimedOutWithLeasesPreserved
    );
    assert_eq!(runtime.calls.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn disabled_stewardship_starts_only_background_worker() -> Result<()> {
    let runtime = Arc::new(RecordingRuntime::default());
    let mut config = SchedulerRuntimeConfig::manual_automation_defaults();
    config.holder_id = "supervisor-background-only".to_owned();
    config.stewardship_enabled = false;
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    let handle = SchedulerSupervisor::start_with_runtime(runtime.clone(), config)?;
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    let calls = runtime.calls.lock().expect("calls").clone();
    assert_eq!(calls.len(), 1);
    assert!(calls.contains_key(&SchedulerWorkerKind::BackgroundJob));
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn repeated_failures_throttle_and_success_resets_multiplier() -> Result<()> {
    let runtime = Arc::new(SequenceRuntime {
        failures: Mutex::new(VecDeque::from([true, true, true, false])),
    });
    let mut config = SchedulerRuntimeConfig::manual_background_defaults();
    config.holder_id = "supervisor-throttle".to_owned();
    config.background_jobs.interval = std::time::Duration::from_secs(1);
    let handle = SchedulerSupervisor::start_with_runtime(runtime, config)?;
    tokio::task::yield_now().await;

    advance_until_multiplier(&handle, 2).await;
    advance_until_multiplier(&handle, 4).await;
    advance_until_multiplier(&handle, 8).await;
    advance_until_multiplier(&handle, 1).await;
    let worker = handle
        .snapshot()
        .workers
        .into_iter()
        .find(|worker| worker.kind == SchedulerWorkerKind::BackgroundJob)
        .expect("background snapshot");
    assert_eq!(worker.failed_tick_count, 3);
    assert_eq!(worker.completed_tick_count, 1);
    assert!(worker.last_error_code.is_none());
    assert_eq!(handle.shutdown().await?, SchedulerShutdownOutcome::Drained);
    Ok(())
}

async fn wait_for_calls(calls: &AtomicUsize, expected: usize) {
    for _ in 0..20 {
        if calls.load(Ordering::SeqCst) >= expected {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("worker did not start");
}

async fn advance_until_multiplier(
    handle: &zen_agent_scheduler::SchedulerSupervisorHandle,
    expected: u8,
) {
    for _ in 0..20 {
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        let multiplier = handle
            .snapshot()
            .workers
            .into_iter()
            .find(|worker| worker.kind == SchedulerWorkerKind::BackgroundJob)
            .expect("background snapshot")
            .throttle_multiplier;
        if multiplier == expected {
            return;
        }
    }
    panic!("worker did not reach throttle multiplier {expected}");
}
