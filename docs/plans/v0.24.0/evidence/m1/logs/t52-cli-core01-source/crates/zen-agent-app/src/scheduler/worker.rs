use std::future::Future;

use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::SchedulerMutationOutcome;

#[derive(Debug)]
pub(crate) enum LeaseBoundWorkOutcome<T> {
    Completed(Result<T>),
    LeaseLost,
    HeartbeatFailed(anyhow::Error),
}

pub(crate) async fn run_with_lease_heartbeat<T, F, R, RFut>(
    lease_ttl: time::Duration,
    mut renew: R,
    work: F,
) -> LeaseBoundWorkOutcome<T>
where
    F: Future<Output = Result<T>>,
    R: FnMut(OffsetDateTime) -> RFut,
    RFut: Future<Output = Result<SchedulerMutationOutcome>>,
{
    let ttl_ms = lease_ttl.whole_milliseconds().max(1) as u64;
    let heartbeat_ms = (ttl_ms / 3).clamp(100, 10_000);
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(heartbeat_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    interval.tick().await;
    tokio::pin!(work);
    loop {
        tokio::select! {
            result = &mut work => return LeaseBoundWorkOutcome::Completed(result),
            _ = interval.tick() => {
                match renew(OffsetDateTime::now_utc()).await {
                    Ok(SchedulerMutationOutcome::Applied) => {}
                    Ok(SchedulerMutationOutcome::StaleFence) => return LeaseBoundWorkOutcome::LeaseLost,
                    Ok(other) => return LeaseBoundWorkOutcome::HeartbeatFailed(anyhow::anyhow!("lease heartbeat rejected: {}", other.as_str())),
                    Err(error) => return LeaseBoundWorkOutcome::HeartbeatFailed(error),
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchedulerWorkerKind {
    Maintenance,
    BackgroundJob,
    StewardshipTrigger,
    ScheduledAutomation,
}

impl SchedulerWorkerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Maintenance => "maintenance",
            Self::BackgroundJob => "background-job",
            Self::StewardshipTrigger => "stewardship-trigger",
            Self::ScheduledAutomation => "scheduled-automation",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchedulerTickSummary {
    pub continued_count: usize,
    pub claimed_count: usize,
    pub executed_count: usize,
    pub failed_count: usize,
    pub retry_scheduled_count: usize,
    pub dead_lettered_count: usize,
    pub recovery_required_count: usize,
    pub stale_fence_count: usize,
    pub claim_conflict_count: usize,
    pub deduplicated_count: usize,
    pub inspected_count: usize,
    pub reserved_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SchedulerClaimOutcome {
    pub executed_count: usize,
    pub failed_count: usize,
    pub retry_scheduled_count: usize,
    pub dead_lettered_count: usize,
    pub recovery_required_count: usize,
    pub stale_fence_count: usize,
}

impl SchedulerTickSummary {
    pub(crate) fn fold_claim(&mut self, outcome: SchedulerClaimOutcome) {
        self.executed_count += outcome.executed_count;
        self.failed_count += outcome.failed_count;
        self.retry_scheduled_count += outcome.retry_scheduled_count;
        self.dead_lettered_count += outcome.dead_lettered_count;
        self.recovery_required_count += outcome.recovery_required_count;
        self.stale_fence_count += outcome.stale_fence_count;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use super::*;

    #[tokio::test]
    async fn heartbeat_renews_until_work_completes() {
        let renewals = Arc::new(AtomicUsize::new(0));
        let observed = renewals.clone();
        let outcome = run_with_lease_heartbeat(
            time::Duration::milliseconds(150),
            move |_| {
                let observed = observed.clone();
                async move {
                    observed.fetch_add(1, Ordering::SeqCst);
                    Ok(SchedulerMutationOutcome::Applied)
                }
            },
            async {
                tokio::time::sleep(std::time::Duration::from_millis(260)).await;
                Ok(7)
            },
        )
        .await;
        assert!(matches!(outcome, LeaseBoundWorkOutcome::Completed(Ok(7))));
        assert!(renewals.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn stale_heartbeat_stops_authority_bound_work() {
        let outcome = run_with_lease_heartbeat(
            time::Duration::milliseconds(150),
            |_| async { Ok(SchedulerMutationOutcome::StaleFence) },
            async {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                Ok(7)
            },
        )
        .await;
        assert!(matches!(outcome, LeaseBoundWorkOutcome::LeaseLost));
    }
}
