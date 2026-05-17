use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningIntent, LearningIntentId, LearningIntentKind, LearningIntentReviewState,
    LearningIntentRiskLabel, LearningIntentSourceLink, LearningSignal, LearningSignalKind,
    SessionId, TaskId,
};
use zen_agent_ports::{ExperienceRecordStorePort, LearningIntentStorePort};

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

#[async_trait]
impl LearningIntentStorePort for InMemoryLearningStore {
    async fn upsert_learning_intent(&self, mut intent: LearningIntent) -> Result<LearningIntent> {
        intent.validate()?;
        Ok(intent)
    }

    async fn get_learning_intent(&self, _id: &LearningIntentId) -> Result<Option<LearningIntent>> {
        Ok(None)
    }

    async fn get_learning_intent_by_dedupe_key(
        &self,
        _workspace_id: &str,
        _dedupe_key: &str,
    ) -> Result<Option<LearningIntent>> {
        Ok(None)
    }

    async fn list_learning_intents(
        &self,
        _workspace_id: &str,
        _state: Option<LearningIntentReviewState>,
        _limit: usize,
    ) -> Result<Vec<LearningIntent>> {
        Ok(Vec::new())
    }

    async fn update_learning_intent_review_state(
        &self,
        _id: &LearningIntentId,
        _state: LearningIntentReviewState,
        _reviewed_by: &str,
        _review_note: &str,
    ) -> Result<Option<LearningIntent>> {
        Ok(None)
    }

    async fn update_learning_intent_route_result(
        &self,
        _id: &LearningIntentId,
        _route_result: zen_agent_domain::LearningIntentRouteResult,
    ) -> Result<Option<LearningIntent>> {
        Ok(None)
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

#[tokio::test]
async fn learning_intent_store_port_exposes_review_and_dedupe_queries() -> Result<()> {
    let store = InMemoryLearningStore;
    let intent = LearningIntent::new(
        LearningIntentId(Uuid::new_v4()),
        "default",
        LearningIntentKind::ProfileFactUpdate,
        "prefer concise implementation plans",
        88,
        LearningIntentRiskLabel::Low,
        "profile:preference.output.concise_plans",
        vec![LearningIntentSourceLink::experience(ExperienceRecordId(
            Uuid::new_v4(),
        ))],
        None,
        None,
        None,
        OffsetDateTime::UNIX_EPOCH,
    )?;

    let stored = store.upsert_learning_intent(intent.clone()).await?;
    assert_eq!(stored.learning_intent_id, intent.learning_intent_id);
    assert!(store
        .get_learning_intent(&intent.learning_intent_id)
        .await?
        .is_none());
    assert!(store
        .get_learning_intent_by_dedupe_key("default", &intent.dedupe_key)
        .await?
        .is_none());
    assert!(store
        .list_learning_intents(
            "default",
            Some(LearningIntentReviewState::PendingReview),
            16
        )
        .await?
        .is_empty());

    Ok(())
}
