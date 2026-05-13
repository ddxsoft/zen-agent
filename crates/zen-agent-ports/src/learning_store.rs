use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ExperienceRecord, ExperienceRecordId, SessionId, TaskId};

#[async_trait]
pub trait ExperienceRecordStorePort {
    async fn create_experience_record(&self, record: ExperienceRecord) -> Result<ExperienceRecord>;

    async fn get_experience_record(
        &self,
        experience_id: &ExperienceRecordId,
    ) -> Result<Option<ExperienceRecord>>;

    async fn get_experience_record_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ExperienceRecord>>;

    async fn list_experience_records_for_session(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<Vec<ExperienceRecord>>;
}
