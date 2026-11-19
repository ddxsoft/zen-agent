use anyhow::Result;
use time::Duration;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRetryConfig {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerWorkerConfig {
    pub enabled: bool,
    pub interval: std::time::Duration,
    pub batch_limit: usize,
    pub max_concurrency: usize,
    pub lease_ttl: Duration,
    pub execution_timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedulerRuntimeConfig {
    pub enabled: bool,
    pub holder_id: String,
    pub shutdown_grace: std::time::Duration,
    pub background_jobs: SchedulerWorkerConfig,
    pub maintenance: SchedulerWorkerConfig,
    pub stewardship_enabled: bool,
    pub stewardship_triggers: SchedulerWorkerConfig,
    pub scheduled_automations: SchedulerWorkerConfig,
    pub retry: SchedulerRetryConfig,
}

impl SchedulerRuntimeConfig {
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            !self.holder_id.trim().is_empty(),
            "scheduler holder_id is required"
        );
        anyhow::ensure!(
            self.holder_id.len() <= 128,
            "scheduler holder_id exceeds 128 bytes"
        );
        anyhow::ensure!(
            !self.shutdown_grace.is_zero(),
            "scheduler shutdown_grace must be positive"
        );
        self.background_jobs.validate("background_jobs")?;
        self.maintenance.validate("maintenance")?;
        self.stewardship_triggers.validate("stewardship_triggers")?;
        self.scheduled_automations
            .validate("scheduled_automations")?;
        anyhow::ensure!(
            self.retry.max_attempts > 0,
            "scheduler retry max_attempts must be positive"
        );
        anyhow::ensure!(
            self.retry.base_delay.is_positive(),
            "scheduler retry base_delay must be positive"
        );
        anyhow::ensure!(
            self.retry.max_delay.is_positive(),
            "scheduler retry max_delay must be positive"
        );
        anyhow::ensure!(
            self.retry.base_delay <= self.retry.max_delay,
            "scheduler retry base_delay exceeds max_delay"
        );
        Ok(())
    }

    pub fn manual_background_defaults() -> Self {
        let worker = SchedulerWorkerConfig::manual_background_defaults();
        Self {
            enabled: true,
            holder_id: format!("manual-background-tick:{}", Uuid::new_v4()),
            shutdown_grace: std::time::Duration::from_secs(5),
            background_jobs: worker,
            maintenance: SchedulerWorkerConfig {
                enabled: false,
                ..SchedulerWorkerConfig::maintenance_defaults()
            },
            stewardship_enabled: false,
            stewardship_triggers: SchedulerWorkerConfig::manual_automation_defaults(),
            scheduled_automations: SchedulerWorkerConfig::manual_automation_defaults(),
            retry: SchedulerRetryConfig::manual_defaults(),
        }
    }

    pub fn manual_automation_defaults() -> Self {
        let worker = SchedulerWorkerConfig::manual_automation_defaults();
        Self {
            enabled: true,
            holder_id: format!("manual-automation-tick:{}", Uuid::new_v4()),
            shutdown_grace: std::time::Duration::from_secs(5),
            background_jobs: SchedulerWorkerConfig::manual_background_defaults(),
            maintenance: SchedulerWorkerConfig {
                enabled: false,
                ..SchedulerWorkerConfig::maintenance_defaults()
            },
            stewardship_enabled: true,
            stewardship_triggers: worker.clone(),
            scheduled_automations: worker,
            retry: SchedulerRetryConfig::manual_defaults(),
        }
    }
}

impl SchedulerWorkerConfig {
    pub fn maintenance_defaults() -> Self {
        Self {
            enabled: true,
            interval: std::time::Duration::from_secs(1),
            batch_limit: 10,
            max_concurrency: 1,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        }
    }

    fn validate(&self, name: &str) -> Result<()> {
        anyhow::ensure!(!self.interval.is_zero(), "{name} interval must be positive");
        anyhow::ensure!(
            (1..=100).contains(&self.batch_limit),
            "{name} batch_limit must be between 1 and 100"
        );
        anyhow::ensure!(
            self.max_concurrency > 0,
            "{name} max_concurrency must be positive"
        );
        anyhow::ensure!(
            self.max_concurrency <= self.batch_limit,
            "{name} max_concurrency exceeds batch_limit"
        );
        anyhow::ensure!(
            self.lease_ttl.is_positive(),
            "{name} lease_ttl must be positive"
        );
        anyhow::ensure!(
            self.execution_timeout.is_positive(),
            "{name} execution_timeout must be positive"
        );
        Ok(())
    }

    fn manual_background_defaults() -> Self {
        Self {
            enabled: true,
            interval: std::time::Duration::from_millis(100),
            batch_limit: 100,
            max_concurrency: 1,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::minutes(5),
        }
    }

    fn manual_automation_defaults() -> Self {
        Self {
            enabled: true,
            interval: std::time::Duration::from_secs(1),
            batch_limit: 100,
            max_concurrency: 1,
            lease_ttl: Duration::minutes(5),
            execution_timeout: Duration::minutes(10),
        }
    }
}

impl SchedulerRetryConfig {
    fn manual_defaults() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::seconds(5),
            max_delay: Duration::seconds(300),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_validation_rejects_unsafe_worker_bounds() {
        let mut runtime = SchedulerRuntimeConfig::manual_background_defaults();
        runtime.background_jobs.max_concurrency = runtime.background_jobs.batch_limit + 1;
        assert!(runtime.validate().is_err());
        runtime = SchedulerRuntimeConfig::manual_background_defaults();
        runtime.retry.base_delay = Duration::seconds(10);
        runtime.retry.max_delay = Duration::seconds(5);
        assert!(runtime.validate().is_err());
    }
}
