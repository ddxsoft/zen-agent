use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    MaintenanceClaim, MaintenanceFailure, MaintenanceJobId, MaintenanceJobRecord,
    MaintenanceRecoverySummary, MaintenanceSuccess, SchedulerMutationOutcome,
};

#[async_trait]
pub trait MaintenanceJobStorePort: Send + Sync {
    async fn create_maintenance_job(
        &self,
        job: MaintenanceJobRecord,
    ) -> Result<MaintenanceJobRecord>;
    async fn get_maintenance_job(
        &self,
        maintenance_job_id: &MaintenanceJobId,
    ) -> Result<Option<MaintenanceJobRecord>>;
    async fn claim_due_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        holder_id: &str,
        lease_ttl: time::Duration,
        limit: usize,
    ) -> Result<Vec<MaintenanceClaim>>;
    async fn renew_maintenance_claim(
        &self,
        claim: &MaintenanceClaim,
        now: OffsetDateTime,
        renewed_until: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome>;
    async fn finish_maintenance_claim(
        &self,
        claim: &MaintenanceClaim,
        result: std::result::Result<MaintenanceSuccess, MaintenanceFailure>,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome>;
    async fn recover_expired_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<MaintenanceRecoverySummary>;
    async fn list_runnable_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<MaintenanceJobRecord>>;
}
