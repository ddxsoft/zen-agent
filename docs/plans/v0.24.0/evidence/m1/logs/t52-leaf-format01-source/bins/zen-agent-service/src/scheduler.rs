use anyhow::{Context, Result};
use zen_agent_app::{SchedulerRetryConfig, SchedulerRuntimeConfig, SchedulerWorkerConfig};

use crate::config::{ResolvedSchedulerConfig, ResolvedSchedulerWorkerConfig};

impl TryFrom<&ResolvedSchedulerConfig> for SchedulerRuntimeConfig {
    type Error = anyhow::Error;

    fn try_from(value: &ResolvedSchedulerConfig) -> Result<Self> {
        let runtime = Self {
            maintenance: map_worker(&value.maintenance)?,
            enabled: value.enabled,
            holder_id: value.holder_id.clone(),
            shutdown_grace: std::time::Duration::from_millis(value.shutdown_grace_ms),
            background_jobs: map_worker(&value.background_jobs)?,
            stewardship_enabled: value.stewardship.enabled,
            stewardship_triggers: map_worker(&value.stewardship.triggers)?,
            scheduled_automations: map_worker(&value.stewardship.automations)?,
            retry: SchedulerRetryConfig {
                max_attempts: value.retry.max_attempts,
                base_delay: time::Duration::milliseconds(
                    i64::try_from(value.retry.base_delay_ms)
                        .context("scheduler retry base_delay_ms exceeds i64")?,
                ),
                max_delay: time::Duration::milliseconds(
                    i64::try_from(value.retry.max_delay_ms)
                        .context("scheduler retry max_delay_ms exceeds i64")?,
                ),
            },
        };
        runtime.validate()?;
        Ok(runtime)
    }
}

fn map_worker(value: &ResolvedSchedulerWorkerConfig) -> Result<SchedulerWorkerConfig> {
    Ok(SchedulerWorkerConfig {
        enabled: value.enabled,
        interval: std::time::Duration::from_millis(value.interval_ms),
        batch_limit: value.batch_limit,
        max_concurrency: value.max_concurrency,
        lease_ttl: time::Duration::milliseconds(
            i64::try_from(value.lease_ttl_ms).context("scheduler lease_ttl_ms exceeds i64")?,
        ),
        execution_timeout: time::Duration::milliseconds(
            i64::try_from(value.execution_timeout_ms)
                .context("scheduler execution_timeout_ms exceeds i64")?,
        ),
    })
}
