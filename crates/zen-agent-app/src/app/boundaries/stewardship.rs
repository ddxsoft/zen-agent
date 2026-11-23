use async_trait::async_trait;

use crate::stewardship::{service::StewardshipRuntimeBoundary, snapshot::GoalMemoryLinkSnapshot};

use super::RuntimeArchitecture;

#[async_trait]
impl StewardshipRuntimeBoundary for RuntimeArchitecture {
    async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.memory_service()
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }
}
