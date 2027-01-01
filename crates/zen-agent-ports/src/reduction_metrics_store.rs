use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ReductionInvocationMetricSample, ReductionMetricsComparabilityKey, ReductionMetricsRollup,
    ReductionMetricsWindow,
};

#[async_trait]
pub trait ReductionMetricsStorePort: Send + Sync {
    /// Internal cohort report. Never grant session access through this port.
    async fn context_attempt_rollups(
        &self,
        _workspace_id: &str,
        _window: ReductionMetricsWindow,
    ) -> Result<zen_agent_domain::AttemptRollupReport> {
        anyhow::bail!("attempt rollups unavailable")
    }

    async fn append_reduction_invocation_metric_sample(
        &self,
        sample: ReductionInvocationMetricSample,
    ) -> Result<()>;

    async fn get_reduction_metrics_rollup(
        &self,
        key: ReductionMetricsComparabilityKey,
        window: ReductionMetricsWindow,
    ) -> Result<ReductionMetricsRollup>;

    async fn list_reduction_metrics_rollups_for_workspace(
        &self,
        workspace_id: String,
        window: ReductionMetricsWindow,
    ) -> Result<Vec<ReductionMetricsRollup>>;
}
