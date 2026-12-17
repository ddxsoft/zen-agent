use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionRunSummary,
    MemoryDepositionSource, MemoryDepositionState, MemoryEvidenceChunk, MemoryEvidenceChunkId,
    MemoryEvidenceIngestBatch, MemoryEvidenceIngestReceipt, MemoryEvidenceLifecycleState,
    MemoryEvidenceProvenance, MemoryEvidenceQuery, MemoryEvidenceReviewState,
    MemoryEvidenceSourceKind, MemoryEvidenceSourceLink, MemoryId, MemoryImportanceRecord,
    MemoryImportanceReviewState, MemoryImportanceSignal, MemoryImportanceSource,
    MemoryImportanceTag, MemoryRecallAdapterPath, MemoryRecallDegradedReason,
    MemoryRecallDiagnostics, MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallReason,
    MemoryRecallResult, MemoryRecord, MemoryScope, MemoryVectorCandidate, MemoryVectorIndexState,
    RecallChannel, RecallChannelBatch, RecallChannelRequest, SessionId, TaskId,
};
use zen_agent_ports::{
    AcceptedMemoryImportance, CommittedMemoryImportance, MemoryDepositionStateCounts,
    MemoryDepositionStorePort, MemoryEvidenceStorePort, MemoryQualityRecallEvent, MemoryStorePort,
    MemoryVectorIndexPort,
};

#[derive(Default)]
struct InMemoryFakeStore {
    raw_requests: std::sync::Mutex<Vec<(RecallChannel, RecallChannelRequest)>>,
}

#[derive(Default)]
struct InMemoryDepositionStore {
    candidates: tokio::sync::Mutex<Vec<MemoryDepositionCandidate>>,
    importance_records: tokio::sync::Mutex<Vec<MemoryImportanceRecord>>,
    runs: tokio::sync::Mutex<Vec<MemoryDepositionRunSummary>>,
}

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

    async fn load_fts_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        self.record_raw_request(RecallChannel::Fts, request.clone());
        Ok(empty_raw_batch(RecallChannel::Fts, &request))
    }

    async fn load_keyword_recall_channel(
        &self,
        request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        self.record_raw_request(RecallChannel::Keyword, request.clone());
        Ok(empty_raw_batch(RecallChannel::Keyword, &request))
    }

    async fn resolve_recall_records(
        &self,
        _query: &MemoryRecallQuery,
        _identities: &[zen_agent_domain::MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>> {
        Ok(Vec::new())
    }

    async fn recall_memories_for_context(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        query.validate()?;
        Ok(vec![MemoryRecallResult {
            record: MemoryRecord::new_user(
                "output preference".to_owned(),
                "Prefer concise implementation plans.".to_owned(),
                OffsetDateTime::UNIX_EPOCH,
            ),
            score: 75,
            reason: MemoryRecallReason::LegacyFallback,
            matched_terms: vec!["concise".to_owned()],
            degraded_reason: Some(MemoryRecallDegradedReason::KeywordFallback),
            score_breakdown: None,
        }])
    }

    async fn recall_memories_for_context_with_diagnostics(
        &self,
        query: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome> {
        let results = self.recall_memories_for_context(query).await?;
        Ok(MemoryRecallOutcome {
            diagnostics: MemoryRecallDiagnostics {
                active_channels: Vec::new(),
                execution_status: None,
                adapter_path: MemoryRecallAdapterPath::KeywordFallback,
                candidate_count: results.len() as u32,
                scored_count: results.len() as u32,
                post_min_score_count: results.len() as u32,
                selected_count: 0,
                zero_match_bucket: None,
                degraded_reason: Some(MemoryRecallDegradedReason::KeywordFallback),
            },
            results,
        })
    }

    async fn list_memories_for_context(
        &self,
        _workspace_id: &str,
        _session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        Ok(Vec::new())
    }

    async fn list_memory_quality_recall_events(
        &self,
        _workspace_id: &str,
        _since: OffsetDateTime,
        _until: OffsetDateTime,
        _limit: u32,
    ) -> Result<Vec<MemoryQualityRecallEvent>> {
        Ok(Vec::new())
    }

    async fn count_committed_memories(&self, _workspace_id: &str) -> Result<u32> {
        Ok(0)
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

#[async_trait]
impl MemoryVectorIndexPort for InMemoryFakeStore {
    async fn inspect_memory_vector_index(
        &self,
        _workspace_id: &zen_agent_domain::MemoryVectorIndexScope,
    ) -> Result<MemoryVectorIndexState> {
        Ok(MemoryVectorIndexState::Disabled)
    }

    async fn rebuild_committed_memory_vectors(
        &self,
        _workspace_id: &zen_agent_domain::MemoryVectorIndexScope,
    ) -> Result<u32> {
        Ok(0)
    }

    async fn query_memory_vector_candidates(
        &self,
        _query: MemoryRecallQuery,
        _context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<Vec<MemoryVectorCandidate>> {
        Ok(Vec::new())
    }

    async fn load_vector_recall_channel(
        &self,
        request: RecallChannelRequest,
        _context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<RecallChannelBatch> {
        self.record_raw_request(RecallChannel::Vector, request.clone());
        Ok(empty_raw_batch(RecallChannel::Vector, &request))
    }

    async fn delete_memory_vector_index(
        &self,
        _workspace_id: &zen_agent_domain::MemoryVectorIndexScope,
    ) -> Result<u32> {
        Ok(0)
    }
}

impl InMemoryFakeStore {
    fn record_raw_request(&self, channel: RecallChannel, request: RecallChannelRequest) {
        self.raw_requests
            .lock()
            .expect("raw request lock poisoned")
            .push((channel, request));
    }
}

fn empty_raw_batch(channel: RecallChannel, _request: &RecallChannelRequest) -> RecallChannelBatch {
    RecallChannelBatch {
        channel,
        hits: Vec::new(),
        scanned_count: 0,
        truncated: false,
        degraded_reason: None,
    }
}

#[async_trait]
impl MemoryDepositionStorePort for InMemoryDepositionStore {
    async fn persist_memory_deposition_candidate(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        candidate.validate()?;
        self.candidates.lock().await.push(candidate.clone());
        Ok(candidate)
    }

    async fn get_memory_deposition_candidate_by_duplicate_key(
        &self,
        duplicate_key: &str,
    ) -> Result<Option<MemoryDepositionCandidate>> {
        Ok(self
            .candidates
            .lock()
            .await
            .iter()
            .find(|candidate| candidate.duplicate_key == duplicate_key)
            .cloned())
    }

    async fn list_latest_memory_deposition_candidates(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        Ok(self
            .candidates
            .lock()
            .await
            .iter()
            .filter(|candidate| candidate.workspace_id == workspace_id)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn list_accepted_memory_importance(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<AcceptedMemoryImportance>> {
        Ok(self
            .candidates
            .lock()
            .await
            .iter()
            .filter(|candidate| {
                candidate.workspace_id == workspace_id
                    && candidate.state == MemoryDepositionState::Accepted
                    && candidate.accepted_memory_id.is_some()
                    && candidate.importance_signal.is_some()
            })
            .filter(|candidate| {
                memory_ids.contains(candidate.accepted_memory_id.as_ref().expect("checked"))
            })
            .map(|candidate| AcceptedMemoryImportance {
                memory_id: candidate.accepted_memory_id.clone().expect("checked"),
                scope: candidate.scope.clone(),
                importance_signal: candidate.importance_signal.expect("checked"),
            })
            .collect())
    }

    async fn persist_memory_importance_record(
        &self,
        record: MemoryImportanceRecord,
    ) -> Result<MemoryImportanceRecord> {
        record.validate()?;
        let mut records = self.importance_records.lock().await;
        records.retain(|existing| {
            existing.workspace_id != record.workspace_id || existing.memory_id != record.memory_id
        });
        records.push(record.clone());
        Ok(record)
    }

    async fn review_memory_importance_tag(
        &self,
        workspace_id: &str,
        memory_id: &MemoryId,
        review_state: MemoryImportanceReviewState,
        operator_note: Option<String>,
        now: OffsetDateTime,
    ) -> Result<Option<MemoryImportanceRecord>> {
        let mut records = self.importance_records.lock().await;
        let Some(record) = records
            .iter_mut()
            .find(|record| record.workspace_id == workspace_id && &record.memory_id == memory_id)
        else {
            return Ok(None);
        };
        record.review_state = review_state;
        record.operator_note = operator_note;
        record.updated_at = now;
        Ok(Some(record.clone()))
    }

    async fn list_committed_memory_importance_tags(
        &self,
        workspace_id: &str,
        memory_ids: &[MemoryId],
    ) -> Result<Vec<CommittedMemoryImportance>> {
        Ok(self
            .importance_records
            .lock()
            .await
            .iter()
            .filter(|record| {
                record.workspace_id == workspace_id
                    && memory_ids.contains(&record.memory_id)
                    && matches!(
                        record.review_state,
                        MemoryImportanceReviewState::Committed
                            | MemoryImportanceReviewState::Overridden
                    )
            })
            .map(|record| CommittedMemoryImportance {
                memory_id: record.memory_id.clone(),
                scope: MemoryScope::Workspace,
                tag: record.tag,
                source: record.source,
            })
            .collect())
    }

    async fn list_latest_memory_importance_records(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        Ok(self
            .importance_records
            .lock()
            .await
            .iter()
            .filter(|record| record.workspace_id == workspace_id)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn list_accepted_workspace_tool_rule_memory_ids(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<MemoryId>> {
        Ok(self
            .candidates
            .lock()
            .await
            .iter()
            .filter(|candidate| {
                candidate.workspace_id == workspace_id
                    && candidate.scope == MemoryScope::Workspace
                    && candidate.kind == MemoryDepositionKind::ToolRule
                    && candidate.state == MemoryDepositionState::Accepted
            })
            .filter_map(|candidate| candidate.accepted_memory_id.clone())
            .take(limit)
            .collect())
    }

    async fn persist_memory_deposition_run(
        &self,
        run: MemoryDepositionRunSummary,
    ) -> Result<MemoryDepositionRunSummary> {
        run.validate()?;
        self.runs.lock().await.push(run.clone());
        Ok(run)
    }

    async fn list_latest_memory_deposition_runs(
        &self,
        workspace_id: &str,
        limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        Ok(self
            .runs
            .lock()
            .await
            .iter()
            .filter(|run| run.workspace_id == workspace_id)
            .take(limit as usize)
            .cloned()
            .collect())
    }

    async fn count_committed_memory_importance_tags(&self, workspace_id: &str) -> Result<u32> {
        Ok(self
            .importance_records
            .lock()
            .await
            .iter()
            .filter(|record| {
                record.workspace_id == workspace_id
                    && matches!(
                        record.review_state,
                        MemoryImportanceReviewState::Committed
                            | MemoryImportanceReviewState::Overridden
                    )
            })
            .count() as u32)
    }

    async fn count_deposition_candidates_by_state(
        &self,
        workspace_id: &str,
        since: OffsetDateTime,
        until: OffsetDateTime,
    ) -> Result<MemoryDepositionStateCounts> {
        let mut counts = MemoryDepositionStateCounts::default();
        for candidate in self.candidates.lock().await.iter().filter(|candidate| {
            candidate.workspace_id == workspace_id
                && candidate.created_at >= since
                && candidate.created_at <= until
        }) {
            match candidate.state {
                MemoryDepositionState::Proposed => counts.proposed_count += 1,
                MemoryDepositionState::Accepted if candidate.accepted_memory_id.is_some() => {
                    counts.accepted_write_count += 1;
                    counts.proposed_count += 1;
                }
                MemoryDepositionState::Accepted => counts.proposed_count += 1,
                MemoryDepositionState::Rejected => counts.rejected_count += 1,
                MemoryDepositionState::Skipped => counts.skipped_count += 1,
                MemoryDepositionState::Degraded => counts.degraded_count += 1,
            }
        }
        Ok(counts)
    }
}

#[tokio::test]
async fn raw_recall_port_preserves_bounded_requests_for_every_channel() -> Result<()> {
    let store = InMemoryFakeStore::default();

    for (limit, expected_hit_limit) in [(1, 32), (20, 80), (usize::MAX, 128)] {
        let query = MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: None,
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            external_scope: None,
            prompt: "release plan".to_owned(),
            limit,
            char_budget: 777,
            min_score: Some(73),
            now: OffsetDateTime::UNIX_EPOCH,
        };
        let request = RecallChannelRequest::for_query(query.clone());
        assert_eq!(request.hit_limit, expected_hit_limit);

        let lexical_port: &dyn MemoryStorePort = &store;
        let fts = lexical_port
            .load_fts_recall_channel(request.clone())
            .await?;
        fts.validate_for(&request, RecallChannel::Fts)?;
        let keyword = lexical_port
            .load_keyword_recall_channel(request.clone())
            .await?;
        keyword.validate_for(&request, RecallChannel::Keyword)?;

        let vector_port: &dyn MemoryVectorIndexPort = &store;
        let vector = vector_port
            .load_vector_recall_channel(request.clone(), &local_vector_query_context())
            .await?;
        vector.validate_for(&request, RecallChannel::Vector)?;
    }

    let recorded = store
        .raw_requests
        .lock()
        .expect("raw request lock poisoned");
    assert_eq!(recorded.len(), 9);
    for (_, request) in recorded.iter() {
        assert_eq!(request.query.char_budget, 777);
        assert_eq!(request.query.min_score, Some(73));
        assert!(matches!(request.hit_limit, 32 | 80 | 128));
        assert_eq!(
            request.hit_limit,
            request.query.limit.saturating_mul(4).clamp(32, 128)
        );
    }
    Ok(())
}

#[tokio::test]
async fn raw_recall_port_authoritative_resolution_is_object_safe() -> Result<()> {
    let store = InMemoryFakeStore::default();
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "release plan".to_owned(),
        limit: 4,
        char_budget: 1024,
        min_score: Some(10),
        now: OffsetDateTime::UNIX_EPOCH,
    };

    let port: &dyn MemoryStorePort = &store;
    assert!(port.resolve_recall_records(&query, &[]).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn memory_store_port_exposes_context_query_contract() -> Result<()> {
    let store = InMemoryFakeStore::default();
    let records = store.list_memories_for_context("default", None).await?;
    assert!(records.is_empty());
    Ok(())
}

#[test]
fn memory_quality_rollup_port_contract_is_service_owned() {
    let source = include_str!("../src/memory_store.rs");
    assert!(source.contains("list_memory_quality_recall_events"));
    assert!(source.contains("count_committed_memories"));
    assert!(source.contains("count_committed_memory_importance_tags"));
    assert!(source.contains("count_deposition_candidates_by_state"));
    assert!(!source.contains("vector_embedding"));
    assert!(!source.contains("session_quality"));
}

#[tokio::test]
async fn memory_vector_index_port_is_optional_and_rebuildable() -> Result<()> {
    let store = InMemoryFakeStore::default();
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?
            .as_str(),
        "disabled"
    );
    assert_eq!(
        store
            .rebuild_committed_memory_vectors(&local_vector_scope("default"))
            .await?,
        0
    );
    assert!(store
        .query_memory_vector_candidates(
            MemoryRecallQuery {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                workspace_id: "default".to_owned(),
                session_id: None,
                scopes: vec![MemoryScope::Workspace],
                external_scope: None,
                prompt: "release plan".to_owned(),
                limit: 4,
                char_budget: 1024,
                min_score: Some(1),
                now: OffsetDateTime::UNIX_EPOCH,
            },
            &local_vector_query_context()
        )
        .await?
        .is_empty());
    assert_eq!(
        store
            .delete_memory_vector_index(&local_vector_scope("default"))
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn memory_store_port_exposes_selective_recall_contract() -> Result<()> {
    let store = InMemoryFakeStore::default();
    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: None,
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            external_scope: None,
            prompt: "concise implementation plans".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(10),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].score, 75);
    assert_eq!(results[0].reason.as_str(), "legacy_fallback");
    assert_eq!(results[0].matched_terms, vec!["concise"]);
    assert_eq!(
        results[0]
            .degraded_reason
            .expect("degraded reason")
            .as_str(),
        "keyword_fallback"
    );

    let records = store.list_memories_for_context("default", None).await?;
    assert!(records.is_empty());
    Ok(())
}

#[tokio::test]
async fn legacy_recall_vector_path_does_not_apply_importance_boost() -> Result<()> {
    let store = InMemoryFakeStore::default();
    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: None,
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            external_scope: None,
            prompt: "concise implementation plans".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(10),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].score, 75);
    assert!(results[0]
        .score_breakdown
        .as_ref()
        .is_none_or(|breakdown| breakdown.importance_boost == 0));
    Ok(())
}

#[tokio::test]
async fn memory_evidence_store_port_exposes_ingest_and_query_contract() -> Result<()> {
    let store = InMemoryFakeStore::default();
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

#[tokio::test]
async fn memory_deposition_store_port_persists_candidates_and_detects_duplicates() -> Result<()> {
    let store = InMemoryDepositionStore::default();
    let candidate = make_memory_deposition_candidate_for_test();
    let duplicate_key = candidate.duplicate_key.clone();

    store
        .persist_memory_deposition_candidate(candidate.clone())
        .await?;
    let duplicate = store
        .get_memory_deposition_candidate_by_duplicate_key(&duplicate_key)
        .await?;
    assert_eq!(
        duplicate.expect("duplicate candidate").duplicate_key,
        duplicate_key
    );

    let latest = store
        .list_latest_memory_deposition_candidates("workspace-1", 10)
        .await?;
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].candidate_id, candidate.candidate_id);
    Ok(())
}

#[tokio::test]
async fn accepted_importance_read_contract_is_additive() -> Result<()> {
    let store = InMemoryDepositionStore::default();
    let memory_id = MemoryId(uuid::Uuid::from_u128(42));
    let mut candidate = make_memory_deposition_candidate_for_test();
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(memory_id.clone());
    candidate.importance_signal = Some(MemoryImportanceSignal::RepeatedToolFailure);
    store.persist_memory_deposition_candidate(candidate).await?;

    let annotations = store
        .list_accepted_memory_importance("workspace-1", std::slice::from_ref(&memory_id))
        .await?;
    assert_eq!(
        annotations,
        vec![AcceptedMemoryImportance {
            memory_id: memory_id.clone(),
            scope: MemoryScope::Workspace,
            importance_signal: MemoryImportanceSignal::RepeatedToolFailure,
        }]
    );

    let rules = store
        .list_accepted_workspace_tool_rule_memory_ids("workspace-1", 8)
        .await?;
    assert_eq!(rules, vec![memory_id]);
    Ok(())
}

#[tokio::test]
async fn memory_importance_port_exposes_committed_tags_and_legacy_signal_fallback() -> Result<()> {
    let store = InMemoryDepositionStore::default();
    let memory_id = MemoryId(uuid::Uuid::new_v4());
    let now = OffsetDateTime::UNIX_EPOCH;
    let record = MemoryImportanceRecord::new_proposal(
        "workspace-1".to_owned(),
        memory_id.clone(),
        MemoryImportanceTag::High,
        MemoryImportanceSignal::ExplicitUserEdict,
        MemoryImportanceSource::HeuristicExtract,
        now,
    )?;
    store
        .persist_memory_importance_record(record.clone())
        .await?;

    let tags = store
        .list_committed_memory_importance_tags("workspace-1", std::slice::from_ref(&memory_id))
        .await?;
    assert!(tags.is_empty(), "proposed tags must not affect recall");

    let committed = store
        .review_memory_importance_tag(
            "workspace-1",
            &memory_id,
            MemoryImportanceReviewState::Committed,
            Some("operator accepted".to_owned()),
            now,
        )
        .await?
        .expect("record");
    assert_eq!(
        committed.review_state,
        MemoryImportanceReviewState::Committed
    );

    let tags = store
        .list_committed_memory_importance_tags("workspace-1", std::slice::from_ref(&memory_id))
        .await?;
    assert_eq!(tags[0].tag, MemoryImportanceTag::High);
    Ok(())
}

#[tokio::test]
async fn deposition_candidate_importance_signal_round_trips() -> Result<()> {
    let store = InMemoryDepositionStore::default();
    let mut candidate = make_memory_deposition_candidate_for_test();
    candidate.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    let duplicate_key = candidate.duplicate_key.clone();

    store
        .persist_memory_deposition_candidate(candidate.clone())
        .await?;
    let found = store
        .get_memory_deposition_candidate_by_duplicate_key(&duplicate_key)
        .await?
        .expect("candidate by duplicate key");
    let latest = store
        .list_latest_memory_deposition_candidates("workspace-1", 10)
        .await?;

    assert_eq!(found.importance_signal, candidate.importance_signal);
    assert_eq!(latest[0].importance_signal, candidate.importance_signal);
    Ok(())
}

#[tokio::test]
async fn memory_deposition_store_port_lists_run_summaries() -> Result<()> {
    let store = InMemoryDepositionStore::default();
    let run = MemoryDepositionRunSummary::new(
        "workspace-1".to_owned(),
        "manual".to_owned(),
        1,
        3,
        1,
        1,
        0,
        OffsetDateTime::UNIX_EPOCH,
    )?;

    store.persist_memory_deposition_run(run.clone()).await?;
    let runs = store
        .list_latest_memory_deposition_runs("workspace-1", 10)
        .await?;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].run_id, run.run_id);
    Ok(())
}

fn make_memory_deposition_candidate_for_test() -> MemoryDepositionCandidate {
    MemoryDepositionCandidate::new(
        "workspace-1".to_owned(),
        MemoryScope::Workspace,
        MemoryDepositionKind::ToolRule,
        MemoryDepositionSource::ToolOutcome,
        "tool:native.fs.grep".to_owned(),
        "Use rg for repository searches.".to_owned(),
        "Repeated grep failures indicate rg is the stable search tool.".to_owned(),
        "high".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid deposition candidate")
}

// These fixtures intentionally exercise the explicit personal/local namespace.
fn local_vector_scope(workspace: &str) -> zen_agent_domain::MemoryVectorIndexScope {
    zen_agent_domain::MemoryVectorIndexScope::new(
        zen_agent_domain::UserId::local_single_user(),
        workspace.into(),
        vec![
            zen_agent_domain::MemoryScope::User,
            zen_agent_domain::MemoryScope::Workspace,
        ],
    )
    .expect("valid local fixture scope")
}

// This fixture uses the explicit local transport and its original policy.
fn local_vector_query_context() -> zen_agent_domain::MemoryVectorQueryContext {
    zen_agent_domain::MemoryVectorQueryContext {
        policy: Default::default(),
        remote: false,
        provider_boundary_ref: None,
    }
}
