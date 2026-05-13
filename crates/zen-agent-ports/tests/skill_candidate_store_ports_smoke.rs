use async_trait::async_trait;
use zen_agent_domain::{SkillCandidate, SkillCandidateId, SkillCandidateState};
use zen_agent_ports::SkillCandidateStorePort;

#[derive(Clone)]
struct CompileOnlyCandidateStore;

#[async_trait]
impl SkillCandidateStorePort for CompileOnlyCandidateStore {
    async fn upsert_skill_candidate(
        &self,
        candidate: SkillCandidate,
    ) -> anyhow::Result<SkillCandidate> {
        Ok(candidate)
    }

    async fn get_skill_candidate(
        &self,
        _id: &SkillCandidateId,
    ) -> anyhow::Result<Option<SkillCandidate>> {
        Ok(None)
    }

    async fn get_skill_candidate_by_dedupe_key(
        &self,
        _dedupe_key: &str,
    ) -> anyhow::Result<Option<SkillCandidate>> {
        Ok(None)
    }

    async fn list_skill_candidates(
        &self,
        _state: Option<SkillCandidateState>,
        _limit: usize,
    ) -> anyhow::Result<Vec<SkillCandidate>> {
        Ok(Vec::new())
    }

    async fn review_skill_candidate(
        &self,
        _id: &SkillCandidateId,
        _state: SkillCandidateState,
        _operator_note: String,
    ) -> anyhow::Result<Option<SkillCandidate>> {
        Ok(None)
    }
}

#[test]
fn skill_candidate_store_port_is_object_safe_enough_for_runtime() {
    fn assert_port<T: SkillCandidateStorePort + Send + Sync>() {}
    assert_port::<CompileOnlyCandidateStore>();
}
