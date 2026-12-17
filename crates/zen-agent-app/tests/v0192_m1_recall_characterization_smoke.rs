use anyhow::Result;
use async_trait::async_trait;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    MemoryId, MemoryIdentity, MemoryRecallAdapterPath, MemoryRecallDiagnostics,
    MemoryRecallOutcome, MemoryRecallQuery, MemoryRecallReason, MemoryRecallResult, MemoryRecord,
    MemoryScope, MemoryVectorCandidate, MemoryVectorIndexState, RecallChannel, RecallChannelBatch,
    RecallChannelHit, RecallChannelRequest, RecallChannelScore, RecallDecisionReason,
    RecallScoringPolicyV1, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    MemoryQualityRecallEvent, MemoryStorePort, MemoryVectorIndexPort, SessionStorePort,
};

#[tokio::test]
async fn shadow_execution_is_fault_isolated_without_mutating_production() {
    let production = production_fixture();

    let one_channel_fault = RawRecallFake::new(4).with_fts_failure();
    let execution = zen_agent_app::execute_recall_fusion_shadow(
        &one_channel_fault,
        Some(&one_channel_fault),
        recall_query(),
        true,
        production.clone(),
        &local_vector_query_context(),
    )
    .await;
    assert_eq!(execution.production, production);
    assert_eq!(
        serde_json::to_vec(&execution.production).expect("serialize shadow production"),
        serde_json::to_vec(&production).expect("serialize frozen production")
    );
    assert_eq!(
        execution
            .production
            .results
            .iter()
            .map(|result| result.record.memory_id.clone())
            .collect::<Vec<_>>(),
        production
            .results
            .iter()
            .map(|result| result.record.memory_id.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(execution.production.diagnostics, production.diagnostics);
    assert_eq!(execution.shadow.candidates.len(), 4);
    one_channel_fault.assert_single_attempts(true);

    let all_channel_faults = RawRecallFake::new(4).with_all_channel_failures();
    let execution = zen_agent_app::execute_recall_fusion_shadow(
        &all_channel_faults,
        Some(&all_channel_faults),
        recall_query(),
        true,
        production.clone(),
        &local_vector_query_context(),
    )
    .await;
    assert_eq!(execution.production, production);
    assert!(execution.shadow.candidates.is_empty());
    all_channel_faults.assert_single_attempts(true);

    let authoritative_fault = RawRecallFake::new(4).with_authoritative_failure();
    let execution = zen_agent_app::execute_recall_fusion_shadow(
        &authoritative_fault,
        Some(&authoritative_fault),
        recall_query(),
        true,
        production.clone(),
        &local_vector_query_context(),
    )
    .await;
    assert_eq!(execution.production, production);
    assert!(execution.shadow.candidates.is_empty());
    assert_eq!(
        shadow_reason_count(
            &execution.shadow,
            RecallDecisionReason::AuthoritativeStoreDegraded
        ),
        4
    );
    authoritative_fault.assert_single_attempts(true);

    let vector_denied = RawRecallFake::new(4);
    let execution = zen_agent_app::execute_recall_fusion_shadow(
        &vector_denied,
        Some(&vector_denied),
        recall_query(),
        false,
        production.clone(),
        &local_vector_query_context(),
    )
    .await;
    assert_eq!(execution.production, production);
    vector_denied.assert_single_attempts(false);
}

#[tokio::test]
async fn shadow_execution_characterizes_bounded_latency_without_retries() {
    for hit_count in [1usize, 32, 128] {
        for _ in 0..20 {
            let fake = RawRecallFake::new(hit_count);
            let _ = zen_agent_app::execute_recall_fusion_shadow(
                &fake,
                Some(&fake),
                recall_query_for_raw_hits(hit_count),
                true,
                production_fixture(),
                &local_vector_query_context(),
            )
            .await;
        }
        let mut elapsed = Vec::with_capacity(100);
        for _ in 0..100 {
            let fake = RawRecallFake::new(hit_count);
            let started = Instant::now();
            let execution = zen_agent_app::execute_recall_fusion_shadow(
                &fake,
                Some(&fake),
                recall_query_for_raw_hits(hit_count),
                true,
                production_fixture(),
                &local_vector_query_context(),
            )
            .await;
            elapsed.push(started.elapsed().as_micros());
            assert_eq!(execution.shadow.candidates.len(), hit_count);
            fake.assert_single_attempts(true);
        }
        elapsed.sort_unstable();
        eprintln!(
            "shadow hits_per_channel={hit_count} p50_us={} p95_us={}",
            elapsed[49], elapsed[94]
        );
    }
}

#[test]
fn legacy_hybrid_can_select_non_adjacent_duplicate_identity() {
    let outcome = plan_legacy_fixture(
        recall_query(),
        vec![fts_hit(shared_id(), 100, 12), fts_hit(middle_id(), 500, 12)],
        vec![vector_hit(shared_id(), 900, 12)],
    );

    assert_eq!(count_identity(&outcome, &shared_id()), 2);
    assert_eq!(outcome.results[0].record.content, "vvvvvvvvvvvv");
    assert_eq!(outcome.results[2].record.content, "ffffffffffff");
}

#[test]
fn legacy_vector_applies_min_score_before_cross_channel_merge() {
    let mut query = recall_query();
    query.min_score = Some(700);
    let outcome = plan_legacy_fixture(
        query,
        vec![fts_hit(shared_id(), 800, 12)],
        vec![vector_hit(shared_id(), 699, 12)],
    );

    assert_eq!(outcome.results.len(), 1);
    assert_eq!(outcome.results[0].score, 800);
}

#[test]
fn legacy_duplicate_rows_can_consume_char_budget_before_tail_identity() {
    let mut query = recall_query();
    query.char_budget = 36;
    let outcome = plan_legacy_fixture(
        query,
        vec![
            fts_hit(middle_id(), 800, 12),
            fts_hit(shared_id(), 700, 12),
            fts_hit(tail_id(), 600, 12),
        ],
        vec![vector_hit(shared_id(), 900, 12)],
    );

    assert_eq!(count_identity(&outcome, &shared_id()), 2);
    assert!(!outcome
        .results
        .iter()
        .any(|result| result.record.memory_id == tail_id()));
}

#[tokio::test]
async fn legacy_sqlite_session_scope_can_survive_without_term_match() -> Result<()> {
    let (store, query, unmatched_session_id) = sqlite_unmatched_session_fixture().await?;
    let outcome = store
        .recall_memories_for_context_with_diagnostics(query)
        .await?;

    assert!(outcome.results.iter().any(|result| {
        result.record.memory_id == unmatched_session_id && result.matched_terms.is_empty()
    }));
    Ok(())
}

#[test]
fn production_recall_selects_each_identity_once() {
    let outcome = plan_normalized_fixture(
        recall_query(),
        vec![fts_hit(shared_id(), 100, 12), fts_hit(middle_id(), 500, 12)],
        vec![vector_hit(shared_id(), 900, 12)],
    );

    assert_eq!(count_identity(&outcome, &shared_id()), 1);
}

#[tokio::test]
async fn unmatched_session_memory_does_not_cross_shared_relevance_gate() -> Result<()> {
    let (store, query, _) = sqlite_unmatched_session_fixture().await?;
    let fusion = zen_agent_app::execute_recall_fusion(
        &store,
        None,
        query.clone(),
        false,
        &local_vector_query_context(),
    )
    .await;
    let outcome = zen_agent_app::plan_normalized_memory_recall(
        &query,
        fusion,
        &[],
        &[],
        &RecallScoringPolicyV1::release_default(),
    )?;

    assert!(outcome.results.is_empty());
    Ok(())
}

fn plan_normalized_fixture(
    query: MemoryRecallQuery,
    fts_results: Vec<MemoryRecallResult>,
    vector_fixtures: Vec<(MemoryVectorCandidate, MemoryRecord)>,
) -> MemoryRecallOutcome {
    let request = RecallChannelRequest::for_query(query.clone());
    let fts_hits = fts_results
        .iter()
        .map(|result| RecallChannelHit {
            identity: MemoryIdentity(result.record.memory_id.clone()),
            score: RecallChannelScore {
                channel: RecallChannel::Fts,
                native_score_micros: i64::from(result.score) * 1_000,
                score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
                matched_terms: result.matched_terms.clone(),
                index_revision: None,
                source_digest: None,
            },
        })
        .collect::<Vec<_>>();
    let vector_hits = vector_fixtures
        .iter()
        .map(|(candidate, record)| RecallChannelHit {
            identity: MemoryIdentity(record.memory_id.clone()),
            score: RecallChannelScore {
                channel: RecallChannel::Vector,
                native_score_micros: i64::from(candidate.score) * 1_000,
                score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
                matched_terms: Vec::new(),
                index_revision: Some(1),
                source_digest: Some(zen_agent_domain::memory_vector_source_digest(record)),
            },
        })
        .collect::<Vec<_>>();
    let authoritative_records = fts_results
        .into_iter()
        .map(|result| result.record)
        .chain(vector_fixtures.into_iter().map(|(_, record)| record))
        .collect();
    let fusion =
        zen_agent_app::merge_recall_fusion_shadow(zen_agent_app::RecallFusionShadowInput {
            request,
            batches: vec![
                RecallChannelBatch {
                    channel: RecallChannel::Fts,
                    scanned_count: fts_hits.len() as u32,
                    hits: fts_hits,
                    truncated: false,
                    degraded_reason: None,
                },
                RecallChannelBatch {
                    channel: RecallChannel::Vector,
                    scanned_count: vector_hits.len() as u32,
                    hits: vector_hits,
                    truncated: false,
                    degraded_reason: None,
                },
            ],
            authoritative_records,
            authoritative_store_degraded: false,
        });
    zen_agent_app::plan_normalized_memory_recall(
        &query,
        fusion,
        &[],
        &[],
        &RecallScoringPolicyV1::release_default(),
    )
    .expect("normalized fixture is valid")
}

fn plan_legacy_fixture(
    query: MemoryRecallQuery,
    fts_results: Vec<MemoryRecallResult>,
    vector_fixtures: Vec<(MemoryVectorCandidate, MemoryRecord)>,
) -> MemoryRecallOutcome {
    let candidate_records = vector_fixtures
        .iter()
        .map(|(_, record)| record.clone())
        .collect::<Vec<_>>();
    let vector_candidates = vector_fixtures
        .into_iter()
        .map(|(candidate, _)| candidate)
        .collect::<Vec<_>>();
    let count = fts_results.len() as u32;

    zen_agent_app::plan_hybrid_memory_recall_for_test(zen_agent_app::HybridRecallPlannerInput {
        query,
        gate: zen_agent_app::HybridRecallGateDecision {
            allowed: true,
            adapter_path_when_degraded: None,
            degraded_reason: None,
            evidence_ref: Some("memory-quality:default:fixture".to_owned()),
            readiness_state: "candidate_ready".to_owned(),
            policy_state: "enabled".to_owned(),
            privacy_state: "allowed".to_owned(),
            index_state: "available".to_owned(),
        },
        fts_outcome: MemoryRecallOutcome {
            results: fts_results,
            diagnostics: MemoryRecallDiagnostics {
                active_channels: Vec::new(),
                execution_status: None,
                adapter_path: MemoryRecallAdapterPath::Fts,
                candidate_count: count,
                scored_count: count,
                post_min_score_count: count,
                selected_count: count,
                zero_match_bucket: None,
                degraded_reason: None,
            },
        },
        vector_candidates: Some(Ok(vector_candidates)),
        candidate_records,
    })
}

fn fts_hit(memory_id: MemoryId, score: u32, content_bytes: usize) -> MemoryRecallResult {
    MemoryRecallResult {
        record: workspace_record(memory_id, 'f', content_bytes),
        score,
        reason: MemoryRecallReason::ContentTermMatch,
        matched_terms: vec!["release".to_owned()],
        degraded_reason: None,
        score_breakdown: None,
    }
}

fn vector_hit(
    memory_id: MemoryId,
    score: u32,
    content_bytes: usize,
) -> (MemoryVectorCandidate, MemoryRecord) {
    (
        MemoryVectorCandidate {
            memory_id: memory_id.clone(),
            score,
            index_revision: 1,
            source_digest: Some(zen_agent_domain::memory_vector_source_digest(
                &workspace_record(memory_id.clone(), 'v', content_bytes),
            )),
        },
        workspace_record(memory_id, 'v', content_bytes),
    )
}

fn workspace_record(memory_id: MemoryId, fill: char, content_bytes: usize) -> MemoryRecord {
    let mut record = MemoryRecord::new_workspace(
        "default".to_owned(),
        String::new(),
        fill.to_string().repeat(content_bytes),
        OffsetDateTime::UNIX_EPOCH,
    );
    record.memory_id = memory_id;
    record
}

fn recall_query() -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "release".to_owned(),
        limit: 8,
        char_budget: 1_024,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

fn recall_query_for_raw_hits(hit_count: usize) -> MemoryRecallQuery {
    let mut query = recall_query();
    query.limit = hit_count.div_ceil(4).max(1);
    query
}

async fn sqlite_unmatched_session_fixture(
) -> Result<(SqliteRuntimeStateStore, MemoryRecallQuery, MemoryId)> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("v0192-m1-session")).await?;
    let session = idle_session();
    store.create_session(session.clone()).await?;
    let memory = store
        .create_memory(MemoryRecord::new_session(
            session.workspace_id.clone(),
            session.session_id.clone(),
            None,
            "current focus".to_owned(),
            "unrelated continuity".to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: session.workspace_id,
        session_id: Some(session.session_id),
        scopes: vec![MemoryScope::Session],
        external_scope: None,
        prompt: "release".to_owned(),
        limit: 8,
        char_budget: 1_024,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    };
    Ok((store, query, memory.memory_id))
}

fn idle_session() -> SessionRecord {
    SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn count_identity(outcome: &MemoryRecallOutcome, memory_id: &MemoryId) -> usize {
    outcome
        .results
        .iter()
        .filter(|result| &result.record.memory_id == memory_id)
        .count()
}

fn shared_id() -> MemoryId {
    MemoryId(Uuid::from_u128(1))
}

fn middle_id() -> MemoryId {
    MemoryId(Uuid::from_u128(2))
}

fn tail_id() -> MemoryId {
    MemoryId(Uuid::from_u128(3))
}

struct RawRecallFake {
    hit_count: usize,
    fail_fts: bool,
    fail_keyword: bool,
    fail_vector: bool,
    fail_authoritative: bool,
    fts_calls: AtomicUsize,
    keyword_calls: AtomicUsize,
    vector_calls: AtomicUsize,
    authoritative_calls: AtomicUsize,
}

impl RawRecallFake {
    fn new(hit_count: usize) -> Self {
        Self {
            hit_count,
            fail_fts: false,
            fail_keyword: false,
            fail_vector: false,
            fail_authoritative: false,
            fts_calls: AtomicUsize::new(0),
            keyword_calls: AtomicUsize::new(0),
            vector_calls: AtomicUsize::new(0),
            authoritative_calls: AtomicUsize::new(0),
        }
    }

    fn with_fts_failure(mut self) -> Self {
        self.fail_fts = true;
        self
    }

    fn with_all_channel_failures(mut self) -> Self {
        self.fail_fts = true;
        self.fail_keyword = true;
        self.fail_vector = true;
        self
    }

    fn with_authoritative_failure(mut self) -> Self {
        self.fail_authoritative = true;
        self
    }

    fn batch(&self, channel: RecallChannel) -> RecallChannelBatch {
        RecallChannelBatch {
            channel,
            hits: (0..self.hit_count)
                .map(|index| {
                    let identity = MemoryIdentity(MemoryId(Uuid::from_u128(index as u128 + 100)));
                    RecallChannelHit {
                        identity,
                        score: RecallChannelScore {
                            channel,
                            native_score_micros: 100,
                            score_revision: zen_agent_domain::RECALL_NATIVE_SCORE_REVISION_V1,
                            matched_terms: vec!["release".to_owned()],
                            index_revision: (channel == RecallChannel::Vector).then_some(1),
                            source_digest: None,
                        },
                    }
                })
                .collect(),
            scanned_count: self.hit_count as u32,
            truncated: false,
            degraded_reason: None,
        }
    }

    fn assert_single_attempts(&self, include_vector: bool) {
        assert_eq!(self.fts_calls.load(Ordering::SeqCst), 1);
        assert_eq!(self.keyword_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            self.vector_calls.load(Ordering::SeqCst),
            usize::from(include_vector)
        );
        assert_eq!(self.authoritative_calls.load(Ordering::SeqCst), 1);
    }
}

#[async_trait]
impl MemoryStorePort for RawRecallFake {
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
        _request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        self.fts_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_fts {
            anyhow::bail!("fts fault")
        }
        Ok(self.batch(RecallChannel::Fts))
    }

    async fn load_keyword_recall_channel(
        &self,
        _request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        self.keyword_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_keyword {
            anyhow::bail!("keyword fault")
        }
        Ok(self.batch(RecallChannel::Keyword))
    }

    async fn resolve_recall_records(
        &self,
        _query: &MemoryRecallQuery,
        identities: &[MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>> {
        self.authoritative_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_authoritative {
            anyhow::bail!("authoritative fault")
        }
        Ok(identities
            .iter()
            .cloned()
            .map(|identity| {
                let mut record = MemoryRecord::new_workspace(
                    "default".to_owned(),
                    "authoritative".to_owned(),
                    "authoritative content".to_owned(),
                    OffsetDateTime::UNIX_EPOCH,
                );
                record.memory_id = identity.0;
                record
            })
            .collect())
    }

    async fn recall_memories_for_context(
        &self,
        _query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        Ok(Vec::new())
    }

    async fn recall_memories_for_context_with_diagnostics(
        &self,
        _query: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome> {
        Ok(production_fixture())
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
impl MemoryVectorIndexPort for RawRecallFake {
    async fn inspect_memory_vector_index(
        &self,
        _workspace_id: &zen_agent_domain::MemoryVectorIndexScope,
    ) -> Result<MemoryVectorIndexState> {
        Ok(MemoryVectorIndexState::Ready)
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
        _request: RecallChannelRequest,
        _context: &zen_agent_domain::MemoryVectorQueryContext,
    ) -> Result<RecallChannelBatch> {
        self.vector_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_vector {
            anyhow::bail!("vector fault")
        }
        Ok(self.batch(RecallChannel::Vector))
    }

    async fn delete_memory_vector_index(
        &self,
        _workspace_id: &zen_agent_domain::MemoryVectorIndexScope,
    ) -> Result<u32> {
        Ok(0)
    }
}

fn production_fixture() -> MemoryRecallOutcome {
    MemoryRecallOutcome {
        results: vec![fts_hit(shared_id(), 100, 12)],
        diagnostics: MemoryRecallDiagnostics {
            active_channels: Vec::new(),
            execution_status: None,
            adapter_path: MemoryRecallAdapterPath::Fts,
            candidate_count: 1,
            scored_count: 1,
            post_min_score_count: 1,
            selected_count: 1,
            zero_match_bucket: None,
            degraded_reason: None,
        },
    }
}

fn shadow_reason_count(
    output: &zen_agent_app::RecallFusionShadowOutput,
    reason: RecallDecisionReason,
) -> u32 {
    output
        .report
        .reason_counts
        .iter()
        .find(|count| count.reason == reason)
        .map(|count| count.count)
        .unwrap_or_default()
}

// This fixture uses the explicit local transport and its original policy.
fn local_vector_query_context() -> zen_agent_domain::MemoryVectorQueryContext {
    zen_agent_domain::MemoryVectorQueryContext {
        policy: Default::default(),
        remote: false,
        provider_boundary_ref: None,
    }
}
