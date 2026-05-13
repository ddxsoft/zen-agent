use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind, SessionId, TaskId,
};
use zen_agent_ports::ExperienceRecordStorePort;

struct InMemoryLearningStore;

#[async_trait]
impl ExperienceRecordStorePort for InMemoryLearningStore {
    async fn create_experience_record(&self, record: ExperienceRecord) -> Result<ExperienceRecord> {
        Ok(record)
    }

    async fn get_experience_record(
        &self,
        _experience_id: &ExperienceRecordId,
    ) -> Result<Option<ExperienceRecord>> {
        Ok(None)
    }

    async fn get_experience_record_for_task(
        &self,
        _task_id: &TaskId,
    ) -> Result<Option<ExperienceRecord>> {
        Ok(None)
    }

    async fn list_experience_records_for_session(
        &self,
        _session_id: &SessionId,
        _limit: usize,
    ) -> Result<Vec<ExperienceRecord>> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn experience_record_store_port_exposes_task_and_session_queries() -> Result<()> {
    let store = InMemoryLearningStore;
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        outcome: ExperienceOutcome::Succeeded,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no: 1,
        source_last_sequence_no: 3,
        summary: "Task succeeded.".to_owned(),
        signals: vec![LearningSignal {
            kind: LearningSignalKind::TaskSucceeded,
            detail: "task_state=SUCCEEDED".to_owned(),
        }],
        confidence: 100,
        created_at: now,
        updated_at: now,
    };

    let stored = store.create_experience_record(record.clone()).await?;
    assert_eq!(stored.task_id, record.task_id);
    assert!(store
        .get_experience_record_for_task(&record.task_id)
        .await?
        .is_none());
    assert!(store
        .list_experience_records_for_session(&record.session_id, 16)
        .await?
        .is_empty());

    Ok(())
}
