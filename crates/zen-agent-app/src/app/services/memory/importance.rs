use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    LearningIntentReviewState, MemoryId, MemoryImportanceRecord, MemoryImportanceReviewState,
    MemoryImportanceSignal, MemoryImportanceSource, MemoryImportanceTag, MemoryRecord,
};

use super::{normalize_deposition_match_text, MemoryService};

impl MemoryService {
    pub(crate) async fn propose_memory_importance_for_test(
        &self,
        workspace_id: String,
        memory_id: String,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        let record = MemoryImportanceRecord::new_proposal(
            workspace_id,
            memory_id,
            tag,
            signal,
            MemoryImportanceSource::HeuristicExtract,
            OffsetDateTime::now_utc(),
        )?;
        self.deps
            .deposition
            .persist_memory_importance_record(record)
            .await
    }

    pub(crate) async fn propose_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        signal: MemoryImportanceSignal,
    ) -> Result<Option<MemoryImportanceRecord>> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        let Some(memory) = self.deps.memories.get_memory(&memory_id).await? else {
            return Err(anyhow!("memory not found"));
        };
        if memory
            .workspace_id
            .as_ref()
            .is_some_and(|memory_workspace_id| memory_workspace_id != &workspace_id)
        {
            return Err(anyhow!("memory workspace mismatch"));
        }
        if self
            .has_existing_importance_review_for_memory(&workspace_id, &memory_id)
            .await?
        {
            return Ok(None);
        }
        if self
            .has_pending_learning_intent_for_memory(&workspace_id, &memory)
            .await?
        {
            return Ok(None);
        }

        let record = MemoryImportanceRecord::new_proposal(
            workspace_id,
            memory_id,
            MemoryImportanceTag::from_signal(signal),
            signal,
            MemoryImportanceSource::HeuristicExtract,
            OffsetDateTime::now_utc(),
        )?;
        self.deps
            .deposition
            .persist_memory_importance_record(record)
            .await
            .map(Some)
    }

    pub(crate) async fn commit_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        self.deps
            .deposition
            .review_memory_importance_tag(
                &workspace_id,
                &memory_id,
                MemoryImportanceReviewState::Committed,
                Some(operator_note),
                OffsetDateTime::now_utc(),
            )
            .await?
            .ok_or_else(|| anyhow!("memory importance proposal not found"))
    }

    pub(crate) async fn reject_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        self.deps
            .deposition
            .review_memory_importance_tag(
                &workspace_id,
                &memory_id,
                MemoryImportanceReviewState::Rejected,
                Some(operator_note),
                OffsetDateTime::now_utc(),
            )
            .await?
            .ok_or_else(|| anyhow!("memory importance proposal not found"))
    }

    #[allow(dead_code)]
    pub(crate) async fn override_memory_importance_tag(
        &self,
        workspace_id: String,
        memory_id: String,
        tag: MemoryImportanceTag,
        signal: MemoryImportanceSignal,
        operator_note: String,
    ) -> Result<MemoryImportanceRecord> {
        let memory_id = MemoryId(Uuid::parse_str(&memory_id)?);
        let now = OffsetDateTime::now_utc();
        let mut record = MemoryImportanceRecord::new_proposal(
            workspace_id,
            memory_id,
            tag,
            signal,
            MemoryImportanceSource::OperatorOverride,
            now,
        )?;
        record.review_state = MemoryImportanceReviewState::Overridden;
        record.operator_note = Some(operator_note);
        self.deps
            .deposition
            .persist_memory_importance_record(record)
            .await
    }

    pub(crate) async fn list_latest_memory_importance_for_test(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        self.deps
            .deposition
            .list_latest_memory_importance_records(workspace_id, limit)
            .await
    }

    async fn has_existing_importance_review_for_memory(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
    ) -> Result<bool> {
        let records = self
            .deps
            .deposition
            .list_latest_memory_importance_records(workspace_id, 100)
            .await?;
        Ok(records.iter().any(|record| {
            &record.memory_id == memory_id
                && matches!(
                    record.review_state,
                    MemoryImportanceReviewState::Proposed
                        | MemoryImportanceReviewState::Committed
                        | MemoryImportanceReviewState::Overridden
                )
        }))
    }

    async fn has_pending_learning_intent_for_memory(
        &self,
        workspace_id: &str,
        memory: &MemoryRecord,
    ) -> Result<bool> {
        let pending = self
            .deps
            .learning_intents
            .list_learning_intents(
                workspace_id,
                Some(LearningIntentReviewState::PendingReview),
                50,
            )
            .await?;
        let memory_content =
            normalize_deposition_match_text(&format!("{} {}", memory.title, memory.content));
        Ok(pending.iter().any(|intent| {
            let intent_content = normalize_deposition_match_text(&intent.proposed_content);
            !memory_content.is_empty()
                && (intent_content.contains(&memory_content)
                    || memory_content.contains(&intent_content))
        }))
    }
}
