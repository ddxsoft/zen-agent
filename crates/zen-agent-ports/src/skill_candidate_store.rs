use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SkillCandidate, SkillCandidateId, SkillCandidateState};

#[async_trait]
pub trait SkillCandidateStorePort: Send + Sync {
    async fn upsert_skill_candidate(&self, candidate: SkillCandidate) -> Result<SkillCandidate>;

    async fn get_skill_candidate(&self, id: &SkillCandidateId) -> Result<Option<SkillCandidate>>;

    async fn get_skill_candidate_by_dedupe_key(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<SkillCandidate>>;

    async fn list_skill_candidates(
        &self,
        state: Option<SkillCandidateState>,
        limit: usize,
    ) -> Result<Vec<SkillCandidate>>;

    async fn review_skill_candidate(
        &self,
        id: &SkillCandidateId,
        state: SkillCandidateState,
        operator_note: String,
    ) -> Result<Option<SkillCandidate>>;
}
