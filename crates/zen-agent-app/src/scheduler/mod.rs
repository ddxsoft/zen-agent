use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;

use crate::ZenAgentApp;

pub use zen_agent_scheduler::*;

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
