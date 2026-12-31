use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionRunSummary, MemoryEvidenceChunk,
    MemoryEvidenceChunkId, MemoryEvidenceIngestBatch, MemoryEvidenceIngestReceipt,
    MemoryEvidenceLifecycleState, MemoryEvidenceQuery, MemoryEvidenceReviewState,
    MemoryEvidenceSourceLink, MemoryFtsBackfillStatus, MemoryId, MemoryIdentity,
    MemoryImportanceRecord, MemoryImportanceReviewState, MemoryImportanceSignal,
    MemoryImportanceSource, MemoryImportanceTag, MemoryRecallOutcome, MemoryRecallQuery,
    MemoryRecallResult, MemoryRecord, MemoryScope, MemoryVectorCandidate, MemoryVectorIndexScope,
    MemoryVectorIndexState, RecallChannelBatch, RecallChannelRequest, SessionId, UserId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryQualityRecallEvent {
    pub workspace_id: String,
    pub event_kind: String,
    pub recall_state: String,
    pub adapter_path: Option<String>,
    pub selected_count: u32,
    pub zero_match_bucket: Option<String>,
    pub degraded_reason: Option<String>,
    pub recorded_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryDepositionStateCounts {
    pub proposed_count: u32,
    pub accepted_write_count: u32,
    pub rejected_count: u32,
    pub skipped_count: u32,
    pub degraded_count: u32,
}

#[async_trait]
pub trait MemoryStorePort: Send + Sync {
    async fn create_memory_for_owner(
        &self,
        _owner: &zen_agent_domain::UserId,
        _memory: MemoryRecord,
    ) -> Result<MemoryRecord> {
        anyhow::bail!("team.retrieval.unavailable")
    }
    async fn get_memory_for_owner(
        &self,
        _query: &MemoryRecallQuery,
        _id: &MemoryId,
    ) -> Result<Option<MemoryRecord>> {
        anyhow::bail!("team.retrieval.unavailable")
    }

    async fn create_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord>;
    async fn update_memory(&self, memory: MemoryRecord) -> Result<MemoryRecord>;
    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>>;
    async fn delete_memory(&self, _memory_id: &MemoryId) -> Result<bool> {
        Ok(false)
    }
    async fn get_memories_by_ids(&self, memory_ids: &[MemoryId]) -> Result<Vec<MemoryRecord>> {
        let mut seen = std::collections::HashSet::new();
        let mut records = Vec::new();
        for id in memory_ids {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(record) = self.get_memory(id).await? {
                records.push(record);
            }
        }
        Ok(records)
    }
    async fn get_memories_by_ids_for_owner(
        &self,
        owner: &UserId,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<MemoryRecord>> {
        anyhow::ensure!(
            owner == &UserId::local_single_user(),
            "team.retrieval.unavailable"
        );
        self.get_memories_by_ids(memory_ids).await
    }
    async fn load_fts_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch>;
    async fn load_keyword_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch>;
    async fn resolve_recall_records(
        &self,
        query: &MemoryRecallQuery,
        identities: &[MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>>;
    async fn recall_memories_for_context(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>>;
    async fn recall_memories_for_context_with_diagnostics(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome>;
    /// Read-only inventory for estimates. Legacy stores can answer for the
    /// local user only. Never substitute their inventory for another owner.
    async fn list_context_memories_for_owner(
        &self,
        owner: &UserId,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        external_scope: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        anyhow::ensure!(
            owner == &UserId::local_single_user(),
            "team.retrieval.unavailable"
        );
        self.list_memories_for_context_scoped(workspace_id, session_id, external_scope)
            .await
    }
    async fn list_memories_for_context(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        self.list_memories_for_context_scoped(workspace_id, session_id, None)
            .await
    }
    async fn list_memories_for_context_scoped(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        external_scope: Option<&str>,
    ) -> Result<Vec<MemoryRecord>> {
        let records = self
            .list_memories_for_context(workspace_id, session_id)
            .await?;
        Ok(records
            .into_iter()
            .filter(|record| {
                zen_agent_domain::external_scope_matches(
                    record.external_scope.as_deref(),
                    external_scope,
                )
            })
            .collect())
    }
    async fn list_user_memories_by_title_prefix(
        &self,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        title_prefix: &str,
    ) -> Result<Vec<MemoryRecord>> {
        let mut records = self
            .list_memories_for_context(workspace_id, session_id)
            .await?
            .into_iter()
            .filter(|record| {
                record.scope == MemoryScope::User && record.title.starts_with(title_prefix)
            })
            .collect::<Vec<_>>();
        records.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| right.created_at.cmp(&left.created_at))
                .then_with(|| right.memory_id.0.cmp(&left.memory_id.0))
        });
        Ok(records)
    }
    async fn list_user_memories_by_title_prefix_for_owner(
        &self,
        _owner: &UserId,
        workspace_id: &str,
        session_id: Option<&SessionId>,
        title_prefix: &str,
    ) -> Result<Vec<MemoryRecord>> {
        self.list_user_memories_by_title_prefix(workspace_id, session_id, title_prefix)
            .await
    }
    async fn list_memory_quality_recall_events(
        &self,
        workspace_id: &str,
        since: OffsetDateTime,
        until: OffsetDateTime,
        limit: u32,
    ) -> Result<Vec<MemoryQualityRecallEvent>>;
    async fn count_committed_memories(&self, workspace_id: &str) -> Result<u32>;
    /// Count exactly the scopes visible to this recall. Unsupported stores must
    /// not report zero: absence of an observation is not an empty store.
    async fn count_memories_for_recall(&self, _query: &MemoryRecallQuery) -> Result<u32> {
        anyhow::bail!("recall scope count is unsupported")
    }
}

#[async_trait]
pub trait MemoryEvidenceStorePort: Send + Sync {
    async fn ingest_memory_evidence(
        &self,
        batch: MemoryEvidenceIngestBatch,
    ) -> Result<MemoryEvidenceIngestReceipt>;

    async fn get_memory_evidence_chunk(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Option<MemoryEvidenceChunk>>;

    async fn list_memory_evidence(
        &self,
        query: MemoryEvidenceQuery,
    ) -> Result<Vec<MemoryEvidenceChunk>>;

    async fn list_memory_evidence_source_links(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
    ) -> Result<Vec<MemoryEvidenceSourceLink>>;

    async fn update_memory_evidence_lifecycle(
        &self,
        chunk_id: &MemoryEvidenceChunkId,
        lifecycle: MemoryEvidenceLifecycleState,
        review_state: MemoryEvidenceReviewState,
        reason: Option<String>,
    ) -> Result<Option<MemoryEvidenceChunk>>;
}

#[async_trait]
pub trait MemoryFtsMaintenancePort: Send + Sync {
    async fn backfill_memory_fts(&self, limit: usize) -> Result<MemoryFtsBackfillStatus>;
}

#[async_trait]
pub trait MemoryVectorIndexPort: Send + Sync {
    /// Provider-bound score policy. Legacy providers keep the original release policy.
    fn recall_scoring_policy(&self) -> Option<zen_agent_domain::RecallScoringPolicyV1> {
        None
    }
    async fn inspect_memory_vector_index(
        &self,
        scope: &MemoryVectorIndexScope,
    ) -> Result<MemoryVectorIndexState>;
    async fn rebuild_committed_memory_vectors(&self, scope: &MemoryVectorIndexScope)
        -> Result<u32>;
    async fn query_memory_vector_candidates(
        &self,
        query: MemoryRecallQuery,
        context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<Vec<MemoryVectorCandidate>>;
    async fn load_vector_recall_channel(
        &self,
        request: RecallChannelRequest,
        context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<RecallChannelBatch>;
    async fn delete_memory_vector_index(&self, scope: &MemoryVectorIndexScope) -> Result<u32>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedMemoryImportance {
    pub memory_id: MemoryId,
    pub scope: MemoryScope,
    pub importance_signal: MemoryImportanceSignal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedMemoryImportance {
    pub memory_id: MemoryId,
    pub scope: MemoryScope,
    pub tag: MemoryImportanceTag,
    pub source: MemoryImportanceSource,
}

#[async_trait]
pub trait MemoryDepositionStorePort: Send + Sync {
    async fn list_pending_memory_archivist_progress(
        &self,
        _limit: u32,
    ) -> Result<Vec<zen_agent_domain::MemoryArchivistProgress>> {
        anyhow::bail!("pending memory archivist progress is unsupported")
    }

    async fn get_memory_archivist_progress(
        &self,
        _workspace_id: &str,
        _session_id: &SessionId,
    ) -> Result<Option<zen_agent_domain::MemoryArchivistProgress>> {
        anyhow::bail!("memory archivist progress is unsupported")
    }

    async fn commit_memory_archivist_page(
        &self,
        _page: zen_agent_domain::MemoryArchivistPageCommit,
    ) -> Result<zen_agent_domain::MemoryArchivistPageCommitOutcome> {
        anyhow::bail!("atomic memory archivist pages are unsupported")
    }

    /// Atomically admits a canonical candidate, optional accepted memory and its FTS row.
    /// Implementations must not emulate this with independent writes.
    async fn admit_memory_deposition(
        &self,
        _input: zen_agent_domain::MemoryDepositionAdmission,
    ) -> Result<zen_agent_domain::MemoryDepositionAdmissionReceipt> {
        anyhow::bail!("atomic memory deposition admission is unsupported")
    }

    async fn persist_memory_deposition_candidate(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate>;

    async fn get_memory_deposition_candidate_by_duplicate_key(
        &self,
        duplicate_key: &str,
    ) -> Result<Option<MemoryDepositionCandidate>>;

    async fn list_latest_memory_deposition_candidates(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>>;

    async fn list_accepted_memory_importance(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<AcceptedMemoryImportance>>;

    async fn persist_memory_importance_record(
        &self,
        record: MemoryImportanceRecord,
    ) -> Result<MemoryImportanceRecord>;

    async fn review_memory_importance_tag(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
        review_state: MemoryImportanceReviewState,
        operator_note: Option<String>,
        now: OffsetDateTime,
    ) -> Result<Option<MemoryImportanceRecord>>;

    async fn list_committed_memory_importance_tags(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<CommittedMemoryImportance>>;

    async fn list_latest_memory_importance_records(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>>;

    async fn list_accepted_workspace_tool_rule_memory_ids(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<MemoryId>>;

    /// Return unique rule IDs in projection order, followed by any other
    /// accepted rules in the recall result. Only the first `limit` are rendered.
    /// Shared stores must filter owner and workspace before applying the limit.
    /// Only local single-user stores can use the bounded compatibility lookup.
    async fn list_tool_rule_ids_for_prompt(
        &self,
        owner: &UserId,
        workspace_id: &str,
        limit: usize,
        recalled: &[MemoryId],
    ) -> Result<Vec<MemoryId>> {
        anyhow::ensure!(
            owner == &UserId::local_single_user(),
            "team.retrieval.unavailable"
        );
        let scan = if recalled.is_empty() {
            limit
        } else {
            limit.max(128)
        };
        let mut ids = self
            .list_accepted_workspace_tool_rule_memory_ids(workspace_id, scan)
            .await?;
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()) && (seen.len() <= limit || recalled.contains(id)));
        Ok(ids)
    }

    async fn persist_memory_deposition_run(
        &self,
        run: MemoryDepositionRunSummary,
    ) -> Result<MemoryDepositionRunSummary>;

    async fn list_latest_memory_deposition_runs(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>>;

    async fn count_committed_memory_importance_tags(&self, workspace_id: &str) -> Result<u32>;

    async fn count_deposition_candidates_by_state(
        &self,
        workspace_id: &str,
        since: OffsetDateTime,
        until: OffsetDateTime,
    ) -> Result<MemoryDepositionStateCounts>;
}
