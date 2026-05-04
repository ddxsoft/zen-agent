use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{MemoryId, MemoryRecord, SessionId};

#[async_trait]
pub trait MemoryStorePort: Send + Sync {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord>;
    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord>;
    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>>;
    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>>;
}
