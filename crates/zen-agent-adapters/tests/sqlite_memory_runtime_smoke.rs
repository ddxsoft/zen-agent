use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionRunSummary,
    MemoryDepositionSource, MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceIngestBatch,
    MemoryEvidenceLifecycleState, MemoryEvidenceProvenance, MemoryEvidenceQuery,
    MemoryEvidenceRetrievalScope, MemoryEvidenceReviewState, MemoryEvidenceSourceKind,
    MemoryEvidenceSourceLink, MemoryRecallQuery, MemoryRecallReason, MemoryRecord, MemoryScope,
    SessionId, SessionLifecycleState, SessionRecord, TaskId,
};
use zen_agent_ports::{
    MemoryDepositionStorePort, MemoryEvidenceStorePort, MemoryStorePort, SessionStorePort,
};

#[tokio::test]
async fn sqlite_store_persists_and_filters_memory_by_context() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-runtime");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first_session = make_idle_session();
    let second_session = make_idle_session();

    first.create_session(first_session.clone()).await?;
    first.create_session(second_session.clone()).await?;

    first
        .create_memory(make_user_memory("name", "ddxso"))
        .await?;
    first
        .create_memory(make_workspace_memory("default", "repo", "zen-agent"))
        .await?;
    first
        .create_memory(make_session_memory(
            "default",
            first_session.session_id.clone(),
            "focus",
            "p4-m1",
        ))
        .await?;
    first
        .create_memory(make_session_memory(
            "default",
            second_session.session_id.clone(),
            "focus",
            "other-session",
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let records = reopened
        .list_memories_for_context("default", Some(&first_session.session_id))
        .await?;

    assert_eq!(
        records
            .iter()
            .map(|item| item.scope.as_str())
            .collect::<Vec<_>>(),
        vec!["USER", "WORKSPACE", "SESSION"]
    );
    assert!(records.iter().all(|item| item.content != "other-session"));
    Ok(())
}

#[tokio::test]
async fn sqlite_store_rejects_invalid_scope_link_combinations() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-invalid");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let mut invalid = MemoryRecord::new_user("broken".to_owned(), "bad".to_owned(), now);
    invalid.workspace_id = Some("default".to_owned());

    let err = store
        .create_memory(invalid)
        .await
        .expect_err("invalid memory should be rejected");

    assert!(err.to_string().contains("USER memory"));
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_contract_returns_scored_bounded_results_in_m2() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-contract");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    store
        .create_memory(make_workspace_memory(
            "default",
            "output preference",
            "Prefer concise implementation plans.",
        ))
        .await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            prompt: "concise plans".to_owned(),
            limit: 1,
            char_budget: 512,
            min_score: None,
            now,
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].reason.as_str(), "content_term_match");
    assert!(results[0].score > 0);
    assert!(results[0].degraded_reason.is_none());
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_ranks_keyword_matches_and_excludes_unmatched_cross_scope_memory(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-keyword-matches");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    let user_memory = make_user_memory(
        "Output preference",
        "Prefer concise implementation plans with explicit verification steps.",
    );
    let workspace_memory = make_workspace_memory(
        &session.workspace_id,
        "Runtime policy",
        "Use service-owned context orchestration for prompt assembly.",
    );
    let unrelated_memory = make_workspace_memory(
        &session.workspace_id,
        "Travel note",
        "Favorite city is Paris.",
    );

    store.create_memory(user_memory.clone()).await?;
    store.create_memory(workspace_memory.clone()).await?;
    store.create_memory(unrelated_memory.clone()).await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            prompt: "concise implementation plans".to_owned(),
            limit: 4,
            char_budget: 4096,
            min_score: Some(1),
            now: OffsetDateTime::now_utc(),
        })
        .await?;

    let ids = results
        .iter()
        .map(|result| result.record.memory_id.clone())
        .collect::<Vec<_>>();
    assert!(ids.contains(&user_memory.memory_id));
    assert!(!ids.contains(&unrelated_memory.memory_id));
    assert!(results.iter().all(|result| result.score > 0));
    assert!(results
        .iter()
        .all(|result| result.degraded_reason.is_none()));
    assert!(results.iter().any(|result| matches!(
        result.reason,
        MemoryRecallReason::TitlePartial | MemoryRecallReason::ContentTermMatch
    )));

    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_preserves_current_session_memory_without_prompt_match() -> Result<()>
{
    let db_url = temp_sqlite_database_url("memory-recall-session-preserved");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    let other_session = make_idle_session();
    store.create_session(session.clone()).await?;
    store.create_session(other_session.clone()).await?;

    let current_memory = make_session_memory(
        &session.workspace_id,
        session.session_id.clone(),
        "Current focus",
        "The current conversation is preparing a release checklist.",
    );
    let other_memory = make_session_memory(
        &other_session.workspace_id,
        other_session.session_id.clone(),
        "Other focus",
        "Another session discussed unrelated rollout notes.",
    );

    store.create_memory(current_memory.clone()).await?;
    store.create_memory(other_memory.clone()).await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::Session],
            prompt: "totally unrelated prompt".to_owned(),
            limit: 8,
            char_budget: 4096,
            min_score: Some(1),
            now: OffsetDateTime::now_utc(),
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record.memory_id, current_memory.memory_id);
    assert!(results[0].score > 0);
    assert!(results[0].matched_terms.is_empty());

    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_applies_limit_and_min_score() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-limit-min-score");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    let strong = make_workspace_memory(
        &session.workspace_id,
        "Concise concise concise plan",
        "concise implementation plan verification",
    );
    let weak = make_workspace_memory(&session.workspace_id, "Plan", "implementation");

    store.create_memory(strong.clone()).await?;
    store.create_memory(weak).await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::Workspace],
            prompt: "concise implementation plan verification".to_owned(),
            limit: 1,
            char_budget: 4096,
            min_score: Some(20),
            now: OffsetDateTime::now_utc(),
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record.memory_id, strong.memory_id);

    Ok(())
}

#[tokio::test]
async fn sqlite_memory_evidence_ingest_is_deterministic_and_dedupes_chunks() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-evidence-dedupe");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    let batch = make_memory_evidence_batch(
        "runtime:event-1",
        "stable fact",
        0,
        Some(session.session_id.clone()),
        Some("goal-1"),
    )?;

    let first = store.ingest_memory_evidence(batch.clone()).await?;
    let second = store.ingest_memory_evidence(batch).await?;

    assert_eq!(first.admitted_count, 1);
    assert_eq!(second.admitted_count, 0);
    assert_eq!(second.duplicate_count, 1);
    let loaded = store
        .get_memory_evidence_chunk(&first.chunk_ids[0])
        .await?
        .expect("chunk");
    assert_eq!(loaded.normalized_content, "stable fact");
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_evidence_duplicate_chunk_merges_source_links() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-evidence-source-links");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    let batch = make_memory_evidence_batch(
        "runtime:event-1",
        "stable fact",
        0,
        Some(session.session_id.clone()),
        Some("goal-1"),
    )?;
    let receipt = store.ingest_memory_evidence(batch.clone()).await?;

    let mut duplicate = batch.clone();
    duplicate.source_links.push(MemoryEvidenceSourceLink {
        chunk_id: duplicate.chunks[0].chunk_id.clone(),
        source_kind: MemoryEvidenceSourceKind::Manual,
        source_identity: "manual:operator-note".to_owned(),
        source_detail_json: "{\"note\":\"merged\"}".to_owned(),
        created_at: OffsetDateTime::UNIX_EPOCH,
    });
    store.ingest_memory_evidence(duplicate).await?;

    let links = store
        .list_memory_evidence_source_links(&receipt.chunk_ids[0])
        .await?;
    assert_eq!(links.len(), 2);
    assert!(links
        .iter()
        .any(|link| link.source_identity == "runtime:event-1"));
    assert!(links
        .iter()
        .any(|link| link.source_identity == "manual:operator-note"));
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_evidence_reopens_with_provenance() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-evidence-reopen");
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    let receipt = first
        .ingest_memory_evidence(make_memory_evidence_batch(
            "runtime:event-1",
            "stable fact",
            0,
            Some(session.session_id.clone()),
            Some("goal-1"),
        )?)
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_memory_evidence_chunk(&receipt.chunk_ids[0])
        .await?
        .expect("chunk");

    assert_eq!(loaded.provenance.source_identity, "runtime:event-1");
    assert_eq!(loaded.provenance.source_kind.as_str(), "RUNTIME_EVENT");
    assert_eq!(loaded.provenance.source_goal_id.as_deref(), Some("goal-1"));
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_evidence_goal_session_workspace_views_are_scoped() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-evidence-scopes");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first_session = make_idle_session();
    let second_session = make_idle_session();
    store.create_session(first_session.clone()).await?;
    store.create_session(second_session.clone()).await?;

    store
        .ingest_memory_evidence(make_memory_evidence_batch(
            "runtime:goal",
            "goal scoped fact",
            0,
            Some(first_session.session_id.clone()),
            Some("goal-1"),
        )?)
        .await?;
    store
        .ingest_memory_evidence(make_memory_evidence_batch(
            "runtime:session",
            "session scoped fact",
            0,
            Some(first_session.session_id.clone()),
            None,
        )?)
        .await?;
    store
        .ingest_memory_evidence(make_memory_evidence_batch(
            "runtime:workspace",
            "workspace scoped fact",
            0,
            None,
            None,
        )?)
        .await?;
    store
        .ingest_memory_evidence(make_memory_evidence_batch(
            "runtime:other-session",
            "other session fact",
            0,
            Some(second_session.session_id.clone()),
            None,
        )?)
        .await?;

    let goal = store
        .list_memory_evidence(MemoryEvidenceQuery {
            workspace_id: "default".to_owned(),
            scope: MemoryEvidenceRetrievalScope::Goal,
            goal_id: Some("goal-1".to_owned()),
            session_id: None,
            include_lifecycle_states: None,
            include_review_states: None,
            limit: 10,
        })
        .await?;
    let session = store
        .list_memory_evidence(MemoryEvidenceQuery {
            workspace_id: "default".to_owned(),
            scope: MemoryEvidenceRetrievalScope::Session,
            goal_id: None,
            session_id: Some(first_session.session_id.clone()),
            include_lifecycle_states: None,
            include_review_states: None,
            limit: 10,
        })
        .await?;
    let workspace = store
        .list_memory_evidence(MemoryEvidenceQuery {
            workspace_id: "default".to_owned(),
            scope: MemoryEvidenceRetrievalScope::Workspace,
            goal_id: None,
            session_id: None,
            include_lifecycle_states: None,
            include_review_states: None,
            limit: 10,
        })
        .await?;

    assert_eq!(goal.len(), 1);
    assert_eq!(goal[0].normalized_content, "goal scoped fact");
    assert_eq!(session.len(), 2);
    assert!(session
        .iter()
        .all(|chunk| chunk.normalized_content != "other session fact"));
    assert_eq!(workspace.len(), 4);
    Ok(())
}

#[tokio::test]
async fn sqlite_persists_memory_deposition_candidates_and_runs_additively() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-deposition-candidates");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let candidate = make_memory_deposition_candidate_for_test("workspace-1");
    let duplicate_key = candidate.duplicate_key.clone();
    store
        .persist_memory_deposition_candidate(candidate.clone())
        .await?;

    let found = store
        .get_memory_deposition_candidate_by_duplicate_key(&duplicate_key)
        .await?
        .expect("candidate by duplicate key");
    assert_eq!(found.candidate_id, candidate.candidate_id);
    assert_eq!(found.rule_sub_key, candidate.rule_sub_key);
    assert!(!found.content_preview.contains("sk-"));

    let run = MemoryDepositionRunSummary::new(
        "workspace-1".to_owned(),
        "manual".to_owned(),
        1,
        4,
        1,
        0,
        0,
        OffsetDateTime::UNIX_EPOCH,
    )?;
    store.persist_memory_deposition_run(run.clone()).await?;

    let candidates = store
        .list_latest_memory_deposition_candidates("workspace-1", 10)
        .await?;
    let runs = store
        .list_latest_memory_deposition_runs("workspace-1", 10)
        .await?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].run_id, run.run_id);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_user_memory(title: &str, content: &str) -> MemoryRecord {
    MemoryRecord::new_user(
        title.to_owned(),
        content.to_owned(),
        OffsetDateTime::now_utc(),
    )
}

fn make_session_memory(
    workspace_id: &str,
    session_id: SessionId,
    title: &str,
    content: &str,
) -> MemoryRecord {
    MemoryRecord::new_session(
        workspace_id.to_owned(),
        session_id,
        None,
        title.to_owned(),
        content.to_owned(),
        OffsetDateTime::now_utc(),
    )
}

fn make_workspace_memory(workspace_id: &str, title: &str, content: &str) -> MemoryRecord {
    MemoryRecord::new_workspace(
        workspace_id.to_owned(),
        title.to_owned(),
        content.to_owned(),
        OffsetDateTime::now_utc(),
    )
}

fn make_memory_deposition_candidate_for_test(workspace_id: &str) -> MemoryDepositionCandidate {
    MemoryDepositionCandidate::new(
        workspace_id.to_owned(),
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

fn make_memory_evidence_batch(
    source_identity: &str,
    content: &str,
    chunk_index: u32,
    session_id: Option<SessionId>,
    goal_id: Option<&str>,
) -> Result<MemoryEvidenceIngestBatch> {
    let provenance = MemoryEvidenceProvenance {
        source_kind: MemoryEvidenceSourceKind::RuntimeEvent,
        source_identity: source_identity.to_owned(),
        source_session_id: session_id.clone(),
        source_task_id: Some(TaskId(Uuid::from_u128(10))),
        source_goal_id: goal_id.map(str::to_owned),
        source_tool_call_id: None,
        source_channel_id: None,
        source_runtime_event_id: Some(source_identity.to_owned()),
        captured_at: OffsetDateTime::UNIX_EPOCH,
        normalization_version: "v0.5.3-m3-norm-v1".to_owned(),
    };
    let chunk_id = MemoryEvidenceChunkId::from_content_address(
        content,
        provenance.source_kind.as_str(),
        &provenance.source_identity,
        chunk_index,
        &provenance.normalization_version,
    );
    Ok(MemoryEvidenceIngestBatch {
        workspace_id: "default".to_owned(),
        chunks: vec![MemoryEvidenceChunk::new(
            chunk_id.clone(),
            "default",
            content,
            chunk_index,
            80,
            MemoryEvidenceLifecycleState::Admitted,
            MemoryEvidenceReviewState::Accepted,
            provenance,
            OffsetDateTime::UNIX_EPOCH,
        )?],
        source_links: vec![MemoryEvidenceSourceLink {
            chunk_id,
            source_kind: MemoryEvidenceSourceKind::RuntimeEvent,
            source_identity: source_identity.to_owned(),
            source_detail_json: format!("{{\"source\":\"{source_identity}\"}}"),
            created_at: OffsetDateTime::UNIX_EPOCH,
        }],
        created_at: OffsetDateTime::UNIX_EPOCH,
    })
}
