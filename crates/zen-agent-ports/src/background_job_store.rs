use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{BackgroundJobId, BackgroundJobRecord, SessionId, TaskId};

#[async_trait]
pub trait BackgroundJobStorePort: Send + Sync {
    async fn create_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord>;

    async fn get_background_job(
        &self,
        background_job_id: &BackgroundJobId,
    ) -> Result<Option<BackgroundJobRecord>>;

    async fn update_background_job(&self, job: BackgroundJobRecord) -> Result<BackgroundJobRecord>;

    async fn list_task_background_jobs(&self, task_id: &TaskId)
        -> Result<Vec<BackgroundJobRecord>>;

    async fn list_runnable_background_jobs(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>>;

    async fn list_active_background_jobs_for_session_by_type(
        &self,
        session_id: &SessionId,
        job_type: &str,
        limit: usize,
    ) -> Result<Vec<BackgroundJobRecord>>;

    async fn get_latest_background_job_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<BackgroundJobRecord>>;
}
