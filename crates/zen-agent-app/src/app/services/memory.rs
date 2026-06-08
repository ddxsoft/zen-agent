use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_domain::SessionId;
use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort};

use crate::app::{
    contracts::PromptContextSources,
    core_types::{PromptContextSourceData, PromptContextSourceRequest},
};

#[derive(Clone)]
pub(crate) struct MemoryServiceDeps {
    pub memories: Arc<dyn MemoryStorePort>,
    pub evidence: Arc<dyn MemoryEvidenceStorePort>,
}

#[derive(Clone)]
pub(crate) struct MemoryService {
    deps: MemoryServiceDeps,
}

impl MemoryService {
    pub(crate) fn new(deps: MemoryServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "memory"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (&self.deps.memories, &self.deps.evidence);
        2
    }
}

#[async_trait]
impl PromptContextSources for MemoryService {
    async fn load(&self, input: PromptContextSourceRequest) -> Result<PromptContextSourceData> {
        let session_id = SessionId(Uuid::parse_str(&input.session_id)?);
        let memories = self
            .deps
            .memories
            .list_memories_for_context(&input.workspace_id, Some(&session_id))
            .await?;

        Ok(PromptContextSourceData {
            memories,
            ..PromptContextSourceData::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use anyhow::Result;
    use async_trait::async_trait;
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceIngestBatch,
        MemoryEvidenceIngestReceipt, MemoryEvidenceLifecycleState, MemoryEvidenceQuery,
        MemoryEvidenceReviewState, MemoryEvidenceSourceLink, MemoryId, MemoryRecallQuery,
        MemoryRecallResult, MemoryRecord, SessionId,
    };
    use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort};

    use super::{MemoryService, MemoryServiceDeps};
    use crate::app::{contracts::PromptContextSources, core_types::PromptContextSourceRequest};

    #[tokio::test]
    async fn prompt_context_sources_loads_memories_for_workspace_and_session() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let expected_memory = MemoryRecord::new_session(
            "workspace-1".to_string(),
            session_id.clone(),
            None,
            "project convention".to_string(),
            "Always cite operation ids in runbook updates.".to_string(),
            OffsetDateTime::UNIX_EPOCH,
        );
        let memories = Arc::new(FakeMemoryStore::new(vec![expected_memory.clone()]));
        let service = MemoryService::new(MemoryServiceDeps {
            memories: memories.clone(),
            evidence: Arc::new(FakeMemoryEvidenceStore),
        });

        let loaded = <MemoryService as PromptContextSources>::load(
            &service,
            PromptContextSourceRequest {
                workspace_id: "workspace-1".to_string(),
                session_id: session_id.0.to_string(),
                prompt_text: "update the runbook".to_string(),
            },
        )
        .await?;

        assert_eq!(loaded.memories, vec![expected_memory]);
        assert_eq!(
            memories
                .last_request
                .lock()
                .expect("lock poisoned")
                .as_ref(),
            Some(&("workspace-1".to_string(), Some(session_id)))
        );
        Ok(())
    }

    struct FakeMemoryStore {
        memories: Vec<MemoryRecord>,
        last_request: Mutex<Option<(String, Option<SessionId>)>>,
    }

    impl FakeMemoryStore {
        fn new(memories: Vec<MemoryRecord>) -> Self {
            Self {
                memories,
                last_request: Mutex::new(None),
            }
        }
    }

    #[async_trait]
    impl MemoryStorePort for FakeMemoryStore {
        async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
            Ok(memory)
        }

        async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord> {
            Ok(memory)
        }

        async fn get_memory(&self, _memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
            Ok(None)
        }

        async fn recall_memories_for_context(
            &self,
            _query: MemoryRecallQuery,
        ) -> Result<Vec<MemoryRecallResult>> {
            Ok(Vec::new())
        }

        async fn list_memories_for_context(
            &self,
            workspace_id: &str,
            session_id: Option<&SessionId>,
        ) -> Result<Vec<MemoryRecord>> {
            *self.last_request.lock().expect("lock poisoned") =
                Some((workspace_id.to_string(), session_id.cloned()));
            Ok(self.memories.clone())
        }
    }

    struct FakeMemoryEvidenceStore;

    #[async_trait]
    impl MemoryEvidenceStorePort for FakeMemoryEvidenceStore {
        async fn ingest_memory_evidence(
            &self,
            _batch: MemoryEvidenceIngestBatch,
        ) -> Result<MemoryEvidenceIngestReceipt> {
            Ok(MemoryEvidenceIngestReceipt {
                admitted_count: 0,
                dropped_count: 0,
                duplicate_count: 0,
                chunk_ids: Vec::new(),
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
}
