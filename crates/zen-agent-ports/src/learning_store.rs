use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ExperienceRecord, ExperienceRecordId, LearningIntent, LearningIntentId,
    LearningIntentReviewState, LearningIntentRouteResult, SessionId, TaskId,
};

#[async_trait]
pub trait ExperienceRecordStorePort: Send + Sync {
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

#[async_trait]
pub trait LearningIntentStorePort: Send + Sync {
    async fn upsert_learning_intent(&self, intent: LearningIntent) -> Result<LearningIntent>;

    async fn get_learning_intent(&self, id: &LearningIntentId) -> Result<Option<LearningIntent>>;

    async fn get_learning_intent_by_dedupe_key(
        &self,
        workspace_id: &str,
        dedupe_key: &str,
    ) -> Result<Option<LearningIntent>>;

    async fn list_learning_intents(
        &self,
        workspace_id: &str,
        state: Option<LearningIntentReviewState>,
        limit: usize,
    ) -> Result<Vec<LearningIntent>>;

    async fn update_learning_intent_review_state(
        &self,
        id: &LearningIntentId,
        state: LearningIntentReviewState,
        reviewed_by: &str,
        review_note: &str,
    ) -> Result<Option<LearningIntent>>;

    async fn update_learning_intent_route_result(
        &self,
        id: &LearningIntentId,
        route_result: LearningIntentRouteResult,
    ) -> Result<Option<LearningIntent>>;
}
