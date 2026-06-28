use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{McpRegistryCandidate, McpRegistryCandidateId, McpRegistryDraft};

/// Persists validated MCP registry candidates and immutable reviewed drafts only.
/// Network discovery and signature verification remain M2 responsibilities.
#[async_trait]
pub trait McpRegistryStorePort: Send + Sync {
    async fn create_candidate(
        &self,
        candidate: McpRegistryCandidate,
    ) -> Result<McpRegistryCandidate>;

    async fn get_candidate(
        &self,
        candidate_id: &McpRegistryCandidateId,
    ) -> Result<Option<McpRegistryCandidate>>;

    async fn update_candidate(
        &self,
        candidate: McpRegistryCandidate,
    ) -> Result<McpRegistryCandidate>;

    async fn mark_superseded_candidates_stale(
        &self,
        candidate: &McpRegistryCandidate,
    ) -> Result<()>;

    async fn save_draft(&self, draft: McpRegistryDraft) -> Result<McpRegistryDraft>;

    async fn get_draft(
        &self,
        candidate_id: &McpRegistryCandidateId,
        draft_digest: &str,
    ) -> Result<Option<McpRegistryDraft>>;
}
