use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{MaintenanceJobId, MaintenanceJobRecord};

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
    async fn update_maintenance_job(
        &self,
        job: MaintenanceJobRecord,
    ) -> Result<MaintenanceJobRecord>;
    async fn list_runnable_maintenance_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<MaintenanceJobRecord>>;
}
