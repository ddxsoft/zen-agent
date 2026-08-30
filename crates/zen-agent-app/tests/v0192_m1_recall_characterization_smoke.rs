use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    MemoryId, MemoryRecallAdapterPath, MemoryRecallDiagnostics, MemoryRecallOutcome,
    MemoryRecallQuery, MemoryRecallReason, MemoryRecallResult, MemoryRecord, MemoryScope,
    MemoryVectorCandidate, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{MemoryStorePort, SessionStorePort};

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
#[ignore = "v0.19.2 M2 switches production selection to normalized identity-first recall"]
fn production_recall_selects_each_identity_once() {
    let outcome = plan_legacy_fixture(
        recall_query(),
        vec![fts_hit(shared_id(), 100, 12), fts_hit(middle_id(), 500, 12)],
        vec![vector_hit(shared_id(), 900, 12)],
    );

    assert_eq!(count_identity(&outcome, &shared_id()), 1);
}

#[tokio::test]
#[ignore = "v0.19.2 M2 moves relevance gate ahead of scope boost"]
async fn unmatched_session_memory_does_not_cross_shared_relevance_gate() -> Result<()> {
    let (store, query, _) = sqlite_unmatched_session_fixture().await?;
    let outcome = store
        .recall_memories_for_context_with_diagnostics(query)
        .await?;

    assert!(outcome.results.is_empty());
    Ok(())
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
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        prompt: "release".to_owned(),
        limit: 8,
        char_budget: 1_024,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    }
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
        workspace_id: session.workspace_id,
        session_id: Some(session.session_id),
        scopes: vec![MemoryScope::Session],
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
    let mut path = PathBuf::from(std::env::temp_dir());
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
