use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_domain::{MemoryEvidenceQuery, MemoryEvidenceRetrievalScope, SessionId};
use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort, ProfileFactStorePort};

use crate::app::{
    contracts::PromptContextSources,
    core_types::{PromptContextSourceData, PromptContextSourceRequest},
};

#[derive(Clone)]
pub(crate) struct PromptContextServiceDeps {
    pub memories: Arc<dyn MemoryStorePort>,
    pub evidence: Arc<dyn MemoryEvidenceStorePort>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
}

#[derive(Clone)]
pub(crate) struct PromptContextService {
    deps: PromptContextServiceDeps,
}

impl PromptContextService {
    pub(crate) fn new(deps: PromptContextServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "prompt_context"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.memories,
            &self.deps.evidence,
            &self.deps.profiles,
        );
        3
    }
}

#[async_trait]
impl PromptContextSources for PromptContextService {
    async fn load(&self, input: PromptContextSourceRequest) -> Result<PromptContextSourceData> {
        let session_id = SessionId(Uuid::parse_str(&input.session_id)?);
        let memories = self
            .deps
            .memories
            .list_memories_for_context(&input.workspace_id, Some(&session_id))
            .await?;
        let memory_evidence = self
            .deps
            .evidence
            .list_memory_evidence(MemoryEvidenceQuery {
                workspace_id: input.workspace_id.clone(),
                scope: MemoryEvidenceRetrievalScope::Session,
                goal_id: None,
                session_id: Some(session_id),
                include_lifecycle_states: None,
                include_review_states: None,
                limit: 8,
            })
            .await?;
        let profile_facts = self
            .deps
            .profiles
            .list_active_profile_facts_for_context(&input.workspace_id, 16)
            .await?;

        Ok(PromptContextSourceData {
            memories,
            memory_evidence,
            profile_facts,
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
        ExperienceRecordId, MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceIngestBatch,
        MemoryEvidenceIngestReceipt, MemoryEvidenceLifecycleState, MemoryEvidenceProvenance,
        MemoryEvidenceQuery, MemoryEvidenceRetrievalScope, MemoryEvidenceReviewState,
        MemoryEvidenceSourceKind, MemoryEvidenceSourceLink, MemoryId, MemoryRecallQuery,
        MemoryRecallResult, MemoryRecord, ProfileFact, ProfileFactId, ProfileFactKind,
        ProfileFactScope, ProfileFactState, SessionId,
    };
    use zen_agent_ports::{MemoryEvidenceStorePort, MemoryStorePort, ProfileFactStorePort};

    use super::{PromptContextService, PromptContextServiceDeps};
    use crate::app::{contracts::PromptContextSources, core_types::PromptContextSourceRequest};

    #[tokio::test]
    async fn prompt_context_sources_load_memories_for_workspace_and_session() -> Result<()> {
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
        let service = prompt_context_service(memories.clone(), None, None);

        let loaded = <PromptContextService as PromptContextSources>::load(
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

    #[tokio::test]
    async fn prompt_context_sources_load_session_memory_evidence() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let expected_chunk = memory_evidence_chunk("workspace-1", session_id.clone())?;
        let evidence = Arc::new(FakeMemoryEvidenceStore::new(vec![expected_chunk.clone()]));
        let service = prompt_context_service(
            Arc::new(FakeMemoryStore::default()),
            Some(evidence.clone()),
            None,
        );

        let loaded = <PromptContextService as PromptContextSources>::load(
            &service,
            PromptContextSourceRequest {
                workspace_id: "workspace-1".to_string(),
                session_id: session_id.clone().0.to_string(),
                prompt_text: "summarize tool findings".to_string(),
            },
        )
        .await?;

        assert_eq!(loaded.memory_evidence, vec![expected_chunk]);
        assert_eq!(
            evidence.last_query.lock().expect("lock poisoned").as_ref(),
            Some(&MemoryEvidenceQuery {
                workspace_id: "workspace-1".to_string(),
                scope: MemoryEvidenceRetrievalScope::Session,
                goal_id: None,
                session_id: Some(session_id),
                include_lifecycle_states: None,
                include_review_states: None,
                limit: 8,
            })
        );
        Ok(())
    }

    #[tokio::test]
    async fn prompt_context_sources_load_active_profile_facts_for_workspace() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let expected_fact = profile_fact("workspace-1");
        let profiles = Arc::new(FakeProfileFactStore::new(vec![expected_fact.clone()]));
        let service = prompt_context_service(
            Arc::new(FakeMemoryStore::default()),
            None,
            Some(profiles.clone()),
        );

        let loaded = <PromptContextService as PromptContextSources>::load(
            &service,
            PromptContextSourceRequest {
                workspace_id: "workspace-1".to_string(),
                session_id: session_id.0.to_string(),
                prompt_text: "apply workspace preference".to_string(),
            },
        )
        .await?;

        assert_eq!(loaded.profile_facts, vec![expected_fact]);
        assert_eq!(
            profiles
                .last_request
                .lock()
                .expect("lock poisoned")
                .as_ref(),
            Some(&("workspace-1".to_string(), 16))
        );
        Ok(())
    }

    fn prompt_context_service(
        memories: Arc<FakeMemoryStore>,
        evidence: Option<Arc<FakeMemoryEvidenceStore>>,
        profiles: Option<Arc<FakeProfileFactStore>>,
    ) -> PromptContextService {
        PromptContextService::new(PromptContextServiceDeps {
            memories,
            evidence: evidence.unwrap_or_else(|| Arc::new(FakeMemoryEvidenceStore::default())),
            profiles: profiles.unwrap_or_else(|| Arc::new(FakeProfileFactStore::default())),
        })
    }

    #[derive(Default)]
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

    struct FakeMemoryEvidenceStore {
        chunks: Vec<MemoryEvidenceChunk>,
        last_query: Mutex<Option<MemoryEvidenceQuery>>,
    }

    impl FakeMemoryEvidenceStore {
        fn new(chunks: Vec<MemoryEvidenceChunk>) -> Self {
            Self {
                chunks,
                last_query: Mutex::new(None),
            }
        }
    }

    impl Default for FakeMemoryEvidenceStore {
        fn default() -> Self {
            Self::new(Vec::new())
        }
    }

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
            query: MemoryEvidenceQuery,
        ) -> Result<Vec<MemoryEvidenceChunk>> {
            *self.last_query.lock().expect("lock poisoned") = Some(query);
            Ok(self.chunks.clone())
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

    #[derive(Default)]
    struct FakeProfileFactStore {
        facts: Vec<ProfileFact>,
        last_request: Mutex<Option<(String, usize)>>,
    }

    impl FakeProfileFactStore {
        fn new(facts: Vec<ProfileFact>) -> Self {
            Self {
                facts,
                last_request: Mutex::new(None),
            }
        }
    }

    #[async_trait]
    impl ProfileFactStorePort for FakeProfileFactStore {
        async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
            Ok(fact)
        }

        async fn get_profile_fact(
            &self,
            _profile_fact_id: &ProfileFactId,
        ) -> Result<Option<ProfileFact>> {
            Ok(None)
        }

        async fn get_profile_fact_by_key(&self, _profile_key: &str) -> Result<Option<ProfileFact>> {
            Ok(None)
        }

        async fn list_profile_facts(
            &self,
            _state: Option<ProfileFactState>,
            _limit: usize,
        ) -> Result<Vec<ProfileFact>> {
            Ok(Vec::new())
        }

        async fn list_active_profile_facts_for_context(
            &self,
            workspace_id: &str,
            limit: usize,
        ) -> Result<Vec<ProfileFact>> {
            *self.last_request.lock().expect("lock poisoned") =
                Some((workspace_id.to_string(), limit));
            Ok(self.facts.clone())
        }

        async fn disable_profile_fact(
            &self,
            _profile_fact_id: &ProfileFactId,
            _reason: String,
        ) -> Result<Option<ProfileFact>> {
            Ok(None)
        }

        async fn reset_profile_facts(&self) -> Result<u64> {
            Ok(0)
        }
    }

    fn memory_evidence_chunk(
        workspace_id: &str,
        session_id: SessionId,
    ) -> Result<MemoryEvidenceChunk> {
        let provenance = MemoryEvidenceProvenance {
            source_kind: MemoryEvidenceSourceKind::RuntimeEvent,
            source_identity: "runtime-event-1".to_string(),
            source_session_id: Some(session_id),
            source_task_id: None,
            source_goal_id: None,
            source_tool_call_id: None,
            source_channel_id: None,
            source_runtime_event_id: Some("runtime-event-1".to_string()),
            captured_at: OffsetDateTime::UNIX_EPOCH,
            normalization_version: "test-v1".to_string(),
        };
        let chunk_id = MemoryEvidenceChunkId::from_content_address(
            "Tool output included operation id op_123.",
            provenance.source_kind.as_str(),
            &provenance.source_identity,
            0,
            &provenance.normalization_version,
        );

        MemoryEvidenceChunk::new(
            chunk_id,
            workspace_id,
            "Tool output included operation id op_123.",
            0,
            80,
            MemoryEvidenceLifecycleState::Admitted,
            MemoryEvidenceReviewState::Accepted,
            provenance,
            OffsetDateTime::UNIX_EPOCH,
        )
    }

    fn profile_fact(workspace_id: &str) -> ProfileFact {
        ProfileFact {
            profile_fact_id: ProfileFactId(Uuid::new_v4()),
            profile_key: "workspace.response_style".to_string(),
            workspace_id: Some(workspace_id.to_string()),
            kind: ProfileFactKind::Workspace,
            scope: ProfileFactScope::Workspace,
            state: ProfileFactState::Active,
            value: "Prefer concise runbook updates.".to_string(),
            explanation: "Captured from repeated user feedback.".to_string(),
            confidence: 80,
            stable_evidence_count: 1,
            source_experience_ids: vec![ExperienceRecordId(Uuid::new_v4())],
            disabled_reason: None,
            reset_at: None,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }
}
