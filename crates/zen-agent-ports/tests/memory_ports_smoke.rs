use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{MemoryId, MemoryRecord, SessionId};
use zen_agent_ports::MemoryStorePort;

struct InMemoryFakeStore;

#[async_trait]
impl MemoryStorePort for InMemoryFakeStore {
    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        Ok(memory)
    }

    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
        Ok(memory)
    }

    async fn get_memory(&self, _memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        Ok(None)
    }

    async fn list_memories_for_context(
        &self,
        _workspace_id: &str,
        _session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn memory_store_port_exposes_context_query_contract() -> Result<()> {
    let store = InMemoryFakeStore;
    let records = store.list_memories_for_context("default", None).await?;
    assert!(records.is_empty());
    Ok(())
}
