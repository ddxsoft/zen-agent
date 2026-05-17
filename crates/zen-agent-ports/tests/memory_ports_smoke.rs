use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceIngestBatch,
    MemoryEvidenceIngestReceipt, MemoryEvidenceLifecycleState, MemoryEvidenceProvenance,
    MemoryEvidenceQuery, MemoryEvidenceReviewState, MemoryEvidenceSourceKind,
    MemoryEvidenceSourceLink, MemoryId, MemoryRecord, SessionId, TaskId,
};
use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort};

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

#[async_trait]
impl MemoryEvidenceStorePort for InMemoryFakeStore {
    async fn ingest_memory_evidence(
        &self,
        batch: MemoryEvidenceIngestBatch,
    ) -> Result<MemoryEvidenceIngestReceipt> {
        Ok(MemoryEvidenceIngestReceipt {
            admitted_count: batch.chunks.len() as u32,
            dropped_count: 0,
            duplicate_count: 0,
            chunk_ids: batch
                .chunks
                .into_iter()
                .map(|chunk| chunk.chunk_id)
                .collect(),
            degraded_reason: None,
        })
    }

    async fn get_memory_evidence_chunk(
        &self,
        _chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        Ok(None)
    }

    async fn list_memory_evidence(
        &self,
        _query: MemoryEvidenceQuery,
    ) -> Result<Vec<MemoryEvidenceChunk>> {
        Ok(Vec::new())
    }

    async fn list_memory_evidence_source_links(
        &self,
        _chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Vec<MemoryEvidenceSourceLink>> {
        Ok(Vec::new())
    }

    async fn update_memory_evidence_lifecycle(
        &self,
        _chunk_id: &MemoryEvidenceChunkId,
        _lifecycle: MemoryEvidenceLifecycleState,
        _review_state: MemoryEvidenceReviewState,
        _reason: Option<String>,
    ) -> Result<Option<MemoryEvidenceChunk>> {
        Ok(None)
    }
}

#[tokio::test]
async fn memory_store_port_exposes_context_query_contract() -> Result<()> {
    let store = InMemoryFakeStore;
    let records = store.list_memories_for_context("default", None).await?;
    assert!(records.is_empty());
    Ok(())
}

#[tokio::test]
async fn memory_evidence_store_port_exposes_ingest_and_query_contract() -> Result<()> {
    let store = InMemoryFakeStore;
    let receipt = store
        .ingest_memory_evidence(MemoryEvidenceIngestBatch {
            workspace_id: "default".to_owned(),
            chunks: vec![MemoryEvidenceChunk::new(
                MemoryEvidenceChunkId("mev:test".to_owned()),
                "default",
                "stable fact",
                0,
                80,
                MemoryEvidenceLifecycleState::Admitted,
                MemoryEvidenceReviewState::Accepted,
                MemoryEvidenceProvenance {
                    source_kind: MemoryEvidenceSourceKind::ToolOutputProjection,
                    source_identity: "tool-output:call-1".to_owned(),
                    source_session_id: Some(SessionId(uuid::Uuid::from_u128(1))),
                    source_task_id: Some(TaskId(uuid::Uuid::from_u128(2))),
                    source_goal_id: None,
                    source_tool_call_id: Some("call-1".to_owned()),
                    source_channel_id: None,
                    source_runtime_event_id: Some("event-1".to_owned()),
                    captured_at: OffsetDateTime::UNIX_EPOCH,
                    normalization_version: "v0.5.3-m3-norm-v1".to_owned(),
                },
                OffsetDateTime::UNIX_EPOCH,
            )?],
            source_links: Vec::new(),
            created_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert_eq!(receipt.admitted_count, 1);
    assert_eq!(receipt.duplicate_count, 0);
    assert_eq!(receipt.chunk_ids.len(), 1);
    Ok(())
}
