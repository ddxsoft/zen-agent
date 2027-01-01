use anyhow::Result;
use sqlx::Row;
use std::{path::PathBuf, time::Duration};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    MaintenanceJobRecord, MemoryDepositionCandidate, MemoryDepositionDegradedReason,
    MemoryDepositionKind, MemoryDepositionRunSummary, MemoryDepositionSource,
    MemoryDepositionState, MemoryEvidenceChunk, MemoryEvidenceChunkId, MemoryEvidenceIngestBatch,
    MemoryEvidenceLifecycleState, MemoryEvidenceProvenance, MemoryEvidenceQuery,
    MemoryEvidenceRetrievalScope, MemoryEvidenceReviewState, MemoryEvidenceSourceKind,
    MemoryEvidenceSourceLink, MemoryFtsBackfillStatus, MemoryImportanceRecord,
    MemoryImportanceReviewState, MemoryImportanceSignal, MemoryImportanceSource,
    MemoryImportanceTag, MemoryRecallQuery, MemoryRecallReason, MemoryRecord, MemoryScope,
    MemoryVectorIndexState, RecallChannel, RecallChannelDegradedReason, RecallChannelRequest,
    SessionId, SessionLifecycleState, SessionRecord, TaskId,
};
use zen_agent_ports::{
    MaintenanceJobStorePort, MemoryDepositionStorePort, MemoryEvidenceStorePort,
    MemoryFtsMaintenancePort, MemoryStorePort, MemoryVectorIndexPort, SessionStorePort,
};

#[tokio::test]
async fn raw_vector_recall_ignores_legacy_limits_and_preserves_revision() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-vector")).await?;
    for index in 0..40 {
        store
            .create_memory(make_workspace_memory(
                "default",
                &format!("signal {index:03}"),
                "shared signal content",
            ))
            .await?;
    }
    assert_eq!(
        store
            .rebuild_committed_memory_vectors(&local_vector_scope("default"))
            .await?,
        40
    );
    let request = RecallChannelRequest::for_query(raw_recall_query(1, u32::MAX));
    assert_eq!(request.hit_limit, 32);

    let first = store
        .load_vector_recall_channel(request.clone(), &local_vector_query_context())
        .await?;
    let second = store
        .load_vector_recall_channel(request.clone(), &local_vector_query_context())
        .await?;
    assert_eq!(first, second);
    assert_eq!(first.hits.len(), 32);
    assert!(first.truncated);
    first.validate_for(&request, RecallChannel::Vector)?;
    assert!(first.hits.iter().all(|hit| {
        hit.score.channel == RecallChannel::Vector && hit.score.index_revision == Some(1)
    }));
    assert!(first.hits.iter().all(|hit| hit.score.validate().is_ok()));
    Ok(())
}

#[tokio::test]
async fn raw_vector_recall_enforces_tenant_and_scope_isolation() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-vector-scope")).await?;
    let eligible = make_workspace_memory("default", "signal", "signal");
    let ineligible = make_workspace_memory("other", "signal", "signal");
    store.create_memory(eligible.clone()).await?;
    store.create_memory(ineligible.clone()).await?;
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;

    let batch = store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(raw_recall_query(4, u32::MAX)),
            &local_vector_query_context(),
        )
        .await?;
    assert_eq!(batch.hits.len(), 1);
    assert_eq!(batch.hits[0].identity.0, eligible.memory_id);
    assert_ne!(batch.hits[0].identity.0, ineligible.memory_id);
    Ok(())
}

#[tokio::test]
async fn raw_vector_recall_caps_at_128_and_reports_payload_limit() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-vector-caps")).await?;
    for index in 0..129 {
        store
            .create_memory(make_workspace_memory(
                "default",
                &format!("signal {index:03}"),
                "signal",
            ))
            .await?;
    }
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    let batch = store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(raw_recall_query(usize::MAX, u32::MAX)),
            &local_vector_query_context(),
        )
        .await?;
    assert_eq!(batch.hits.len(), 128);
    assert!(batch.truncated);

    let payload_store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-vector-payload-cap"))
            .await?;
    payload_store
        .create_memory(make_workspace_memory(
            "default",
            "signal",
            &format!("signal {}", "x".repeat(256 * 1024)),
        ))
        .await?;
    payload_store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    let batch = payload_store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(raw_recall_query(4, u32::MAX)),
            &local_vector_query_context(),
        )
        .await?;
    assert!(batch.truncated);
    assert_eq!(
        batch.degraded_reason,
        Some(RecallChannelDegradedReason::PayloadLimitExceeded)
    );
    Ok(())
}

#[tokio::test]
async fn raw_vector_recall_exclusive_lock_is_bounded_by_adapter_timeout() -> Result<()> {
    let db_url = temp_sqlite_database_url("raw-vector-timeout");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory("default", "signal", "signal"))
        .await?;
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    let lock_pool = sqlx::SqlitePool::connect(&db_url).await?;
    let mut lock = lock_pool.acquire().await?;
    sqlx::query("BEGIN EXCLUSIVE").execute(&mut *lock).await?;
    let blocked_store = store.clone();
    let blocked_writer = tokio::spawn(async move {
        blocked_store
            .create_memory(make_workspace_memory(
                "default",
                "blocked vector writer",
                "signal",
            ))
            .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let result = tokio::time::timeout(
        Duration::from_secs(3),
        store.load_vector_recall_channel(
            RecallChannelRequest::for_query(raw_recall_query(4, 1)),
            &local_vector_query_context(),
        ),
    )
    .await;
    sqlx::query("ROLLBACK").execute(&mut *lock).await?;
    tokio::time::timeout(Duration::from_secs(3), blocked_writer)
        .await
        .expect("blocked writer should resume after rollback")??;
    assert!(result.is_ok(), "adapter call exceeded three seconds");
    assert!(result.expect("bounded result").is_err());
    Ok(())
}

#[tokio::test]
async fn raw_recall_lexical_channels_ignore_legacy_limits_and_are_stable() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-lexical")).await?;
    for index in 0..40 {
        store
            .create_memory(make_workspace_memory(
                "default",
                &format!("signal {index:03}"),
                "shared signal content",
            ))
            .await?;
    }
    let request = RecallChannelRequest::for_query(raw_recall_query(1, u32::MAX));
    assert_eq!(request.hit_limit, 32);

    let fts_first = store.load_fts_recall_channel(request.clone()).await?;
    let fts_second = store.load_fts_recall_channel(request.clone()).await?;
    assert_eq!(fts_first, fts_second);
    assert_eq!(fts_first.hits.len(), 32);
    assert!(fts_first.truncated);
    fts_first.validate_for(&request, RecallChannel::Fts)?;

    let keyword_first = store.load_keyword_recall_channel(request.clone()).await?;
    let keyword_second = store.load_keyword_recall_channel(request.clone()).await?;
    assert_eq!(keyword_first, keyword_second);
    assert_eq!(keyword_first.hits.len(), 32);
    assert!(keyword_first.truncated);
    keyword_first.validate_for(&request, RecallChannel::Keyword)?;
    Ok(())
}

#[tokio::test]
async fn raw_recall_lexical_channels_enforce_scope_and_exclude_scope_boost() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-scope")).await?;
    let session = make_idle_session();
    let session_id = session.session_id.clone();
    store.create_session(session).await?;
    let other_session = make_idle_session();
    let other_session_id = other_session.session_id.clone();
    store.create_session(other_session).await?;
    let eligible = [
        make_user_memory("signal", "shared signal content"),
        make_workspace_memory("default", "signal", "shared signal content"),
        make_session_memory(
            "default",
            session_id.clone(),
            "signal",
            "shared signal content",
        ),
    ];
    for memory in eligible.iter().cloned() {
        store.create_memory(memory).await?;
    }
    store
        .create_memory(make_workspace_memory(
            "other",
            "signal",
            "shared signal content",
        ))
        .await?;
    store
        .create_memory(make_session_memory(
            "default",
            other_session_id,
            "signal",
            "shared signal content",
        ))
        .await?;

    let mut query = raw_recall_query(8, u32::MAX);
    query.session_id = Some(session_id);
    query.scopes = vec![
        MemoryScope::User,
        MemoryScope::Workspace,
        MemoryScope::Session,
    ];
    let request = RecallChannelRequest::for_query(query);
    let keyword = store.load_keyword_recall_channel(request.clone()).await?;
    assert_eq!(keyword.hits.len(), 3);
    assert!(keyword
        .hits
        .windows(2)
        .all(|pair| pair[0].score.native_score_micros == pair[1].score.native_score_micros));
    let eligible_ids = eligible
        .iter()
        .map(|memory| memory.memory_id.clone())
        .collect::<std::collections::HashSet<_>>();
    assert!(keyword
        .hits
        .iter()
        .all(|hit| eligible_ids.contains(&hit.identity.0)));

    let fts = store.load_fts_recall_channel(request).await?;
    assert_eq!(fts.hits.len(), 3);
    assert!(fts
        .hits
        .iter()
        .all(|hit| eligible_ids.contains(&hit.identity.0)));
    Ok(())
}

#[tokio::test]
async fn memory_external_scope_isolates_all_recall_channels_and_listing() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("external-scope")).await?;
    let mut unscoped = make_workspace_memory("default", "scope signal", "scope signal shared body");
    unscoped.authority_level = zen_agent_domain::MemoryAuthorityLevel::AdvisoryPreference;
    let mut project_a = make_workspace_memory("default", "scope alpha", "scope signal shared body");
    project_a.authority_level = zen_agent_domain::MemoryAuthorityLevel::VerifiedSnapshot;
    project_a.external_scope = Some("project:a".to_owned());
    let mut project_b = make_workspace_memory("default", "scope beta", "scope signal shared body");
    project_b.authority_level = zen_agent_domain::MemoryAuthorityLevel::VerifiedSnapshot;
    project_b.external_scope = Some("project:b".to_owned());
    for memory in [&unscoped, &project_a, &project_b] {
        store.create_memory(memory.clone()).await?;
    }

    let mut query = raw_recall_query(16, 0);
    query.prompt = "scope signal".to_owned();

    let mut unscoped_query = query.clone();
    unscoped_query.external_scope = None;
    let unscoped_request = RecallChannelRequest::for_query(unscoped_query.clone());
    let unscoped_keyword = store
        .load_keyword_recall_channel(unscoped_request.clone())
        .await?;
    assert_eq!(unscoped_keyword.hits.len(), 1);
    assert_eq!(unscoped_keyword.hits[0].identity.0, unscoped.memory_id);
    let unscoped_fts = store.load_fts_recall_channel(unscoped_request).await?;
    assert_eq!(unscoped_fts.hits.len(), 1);
    assert_eq!(unscoped_fts.hits[0].identity.0, unscoped.memory_id);
    let unscoped_recall = store
        .recall_memories_for_context(unscoped_query.clone())
        .await?;
    assert_eq!(unscoped_recall.len(), 1);
    assert_eq!(unscoped_recall[0].record.memory_id, unscoped.memory_id);
    let unscoped_listed = store
        .list_memories_for_context_scoped("default", None, None)
        .await?;
    assert_eq!(unscoped_listed.len(), 1);
    assert_eq!(unscoped_listed[0].memory_id, unscoped.memory_id);
    let default_listed = store.list_memories_for_context("default", None).await?;
    assert_eq!(default_listed.len(), 1);
    assert_eq!(default_listed[0].memory_id, unscoped.memory_id);

    let mut scoped_query = query;
    scoped_query.external_scope = Some("project:a".to_owned());
    let scoped_request = RecallChannelRequest::for_query(scoped_query.clone());
    let scoped_keyword = store
        .load_keyword_recall_channel(scoped_request.clone())
        .await?;
    let mut keyword_ids: Vec<_> = scoped_keyword
        .hits
        .iter()
        .map(|hit| hit.identity.0 .0.to_string())
        .collect();
    keyword_ids.sort();
    let mut expected_ids = vec![
        unscoped.memory_id.0.to_string(),
        project_a.memory_id.0.to_string(),
    ];
    expected_ids.sort();
    assert_eq!(keyword_ids, expected_ids);
    let scoped_fts = store.load_fts_recall_channel(scoped_request).await?;
    let mut fts_ids: Vec<_> = scoped_fts
        .hits
        .iter()
        .map(|hit| hit.identity.0 .0.to_string())
        .collect();
    fts_ids.sort();
    assert_eq!(fts_ids, expected_ids);
    let scoped_recall = store
        .recall_memories_for_context(scoped_query.clone())
        .await?;
    let mut recall_ids: Vec<_> = scoped_recall
        .iter()
        .map(|result| result.record.memory_id.0.to_string())
        .collect();
    recall_ids.sort();
    assert_eq!(recall_ids, expected_ids);
    let scoped_listed = store
        .list_memories_for_context_scoped("default", None, Some("project:a"))
        .await?;
    let mut listed_ids: Vec<_> = scoped_listed
        .iter()
        .map(|record| record.memory_id.0.to_string())
        .collect();
    listed_ids.sort();
    assert_eq!(listed_ids, expected_ids);
    assert!(!listed_ids.contains(&project_b.memory_id.0.to_string()));
    let identities = vec![
        zen_agent_domain::MemoryIdentity(unscoped.memory_id.clone()),
        zen_agent_domain::MemoryIdentity(project_a.memory_id.clone()),
        zen_agent_domain::MemoryIdentity(project_b.memory_id.clone()),
    ];
    let resolved = store
        .resolve_recall_records(&scoped_query, &identities)
        .await?;
    let mut resolved_ids: Vec<_> = resolved
        .iter()
        .map(|record| record.memory_id.0.to_string())
        .collect();
    resolved_ids.sort();
    assert_eq!(resolved_ids, expected_ids);
    assert_eq!(store.count_memories_for_recall(&unscoped_query).await?, 1);
    assert_eq!(store.count_memories_for_recall(&scoped_query).await?, 2);

    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    let unscoped_vector = store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(unscoped_query.clone()),
            &local_vector_query_context(),
        )
        .await?;
    assert_eq!(unscoped_vector.hits.len(), 1);
    assert_eq!(unscoped_vector.hits[0].identity.0, unscoped.memory_id);
    let scoped_vector = store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(scoped_query.clone()),
            &local_vector_query_context(),
        )
        .await?;
    let mut vector_ids: Vec<_> = scoped_vector
        .hits
        .iter()
        .map(|hit| hit.identity.0 .0.to_string())
        .collect();
    vector_ids.sort();
    assert_eq!(vector_ids, expected_ids);
    Ok(())
}

#[tokio::test]
async fn memory_title_prefix_working_query_excludes_external_scoped_records() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("working-scope")).await?;
    let unscoped = make_user_memory("wm:unscoped", "shared preference");
    let mut scoped = make_user_memory("wm:scoped", "project preference");
    scoped.external_scope = Some("project:a".to_owned());
    store.create_memory(unscoped.clone()).await?;
    store.create_memory(scoped).await?;
    let records = store
        .list_user_memories_by_title_prefix("default", None, "wm:")
        .await?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].memory_id, unscoped.memory_id);
    Ok(())
}

#[tokio::test]
async fn raw_recall_keyword_reports_payload_cap_and_fts_caps_at_128() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-caps")).await?;
    for index in 0..129 {
        store
            .create_memory(make_workspace_memory(
                "default",
                &format!("signal {index:03}"),
                "signal",
            ))
            .await?;
    }
    let request = RecallChannelRequest::for_query(raw_recall_query(usize::MAX, u32::MAX));
    let fts = store.load_fts_recall_channel(request).await?;
    assert_eq!(fts.hits.len(), 128);
    assert!(fts.truncated);

    let payload_store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-payload-cap")).await?;
    payload_store
        .create_memory(make_workspace_memory(
            "default",
            "signal",
            &format!("signal {}", "x".repeat(256 * 1024)),
        ))
        .await?;
    let keyword = payload_store
        .load_keyword_recall_channel(RecallChannelRequest::for_query(raw_recall_query(
            4,
            u32::MAX,
        )))
        .await?;
    assert!(keyword.truncated);
    assert_eq!(
        keyword.degraded_reason,
        Some(RecallChannelDegradedReason::PayloadLimitExceeded)
    );
    Ok(())
}

#[tokio::test]
async fn raw_recall_authoritative_resolution_reads_current_store_content() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("raw-resolve")).await?;
    let mut memory = make_workspace_memory("default", "signal", "current store content");
    store.create_memory(memory.clone()).await?;
    memory.content = "updated authoritative content".to_owned();
    store.update_memory(memory.clone()).await?;
    let identity = zen_agent_domain::MemoryIdentity(memory.memory_id.clone());
    let records = store
        .resolve_recall_records(
            &raw_recall_query(4, u32::MAX),
            &[identity.clone(), identity],
        )
        .await?;
    assert_eq!(records, vec![memory]);
    Ok(())
}

#[tokio::test]
async fn raw_recall_exclusive_lock_is_bounded_by_adapter_timeout() -> Result<()> {
    let db_url = temp_sqlite_database_url("raw-timeout");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory("default", "signal", "signal"))
        .await?;
    let lock_pool = sqlx::SqlitePool::connect(&db_url).await?;
    let mut lock = lock_pool.acquire().await?;
    sqlx::query("BEGIN EXCLUSIVE").execute(&mut *lock).await?;
    let blocked_store = store.clone();
    let blocked_writer = tokio::spawn(async move {
        blocked_store
            .create_memory(make_workspace_memory("default", "blocked writer", "signal"))
            .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let result = tokio::time::timeout(
        Duration::from_secs(3),
        store.load_keyword_recall_channel(RecallChannelRequest::for_query(raw_recall_query(4, 1))),
    )
    .await;
    sqlx::query("ROLLBACK").execute(&mut *lock).await?;
    tokio::time::timeout(Duration::from_secs(3), blocked_writer)
        .await
        .expect("blocked writer should resume after rollback")??;
    assert!(result.is_ok(), "adapter call exceeded three seconds");
    assert!(result.expect("bounded result").is_err());
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_fts_schema_installs_only_v2() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-schema");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    drop(store);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let fts_sql = sqlx::query("SELECT sql FROM sqlite_master WHERE name = 'memory_fts_v2'")
        .fetch_one(&pool)
        .await?
        .get::<String, _>("sql");
    let revision: i64 = sqlx::query_scalar(
        "SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton = 1",
    )
    .fetch_one(&pool)
    .await?;
    let legacy_objects: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('memory_fts', 'memory_fts_metadata')",
    )
    .fetch_one(&pool)
    .await?;

    assert!(fts_sql.contains("VIRTUAL TABLE memory_fts_v2"));
    assert!(fts_sql.contains("fts5"));
    assert_eq!(revision, 2);
    assert_eq!(legacy_objects, 0);
    Ok(())
}

#[tokio::test]
async fn sqlite_reopen_removes_obsolete_fts_objects_and_keeps_memory() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let memory = store
        .create_memory(make_workspace_memory("default", "signal", "content"))
        .await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(
        "CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(memory_id UNINDEXED, title, content);
         CREATE TABLE IF NOT EXISTS memory_fts_metadata (singleton INTEGER PRIMARY KEY);",
    )
    .execute(&pool)
    .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    let legacy_objects: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('memory_fts', 'memory_fts_metadata')",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(legacy_objects, 0);
    assert_eq!(reopened.get_memory(&memory.memory_id).await?, Some(memory));
    let batch = reopened
        .load_fts_recall_channel(RecallChannelRequest::for_query(raw_recall_query(8, 1)))
        .await?;
    assert_eq!(batch.hits.len(), 1);
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_fts_can_be_disabled_for_recall() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-disabled");
    let store = SqliteRuntimeStateStore::connect_with_fts_recall_enabled(&db_url, false).await?;

    assert!(!store.is_fts_recall_enabled_for_test());
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_vector_index_is_rebuildable_and_deletable_without_memory_migration(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-vector-index");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Empty
    );

    let workspace = store
        .create_memory(make_workspace_memory(
            "default",
            "Vector release plan",
            "hybrid recall candidate",
        ))
        .await?;
    let user = store
        .create_memory(make_user_memory("User preference", "concise plans"))
        .await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    store
        .create_memory(make_session_memory(
            &session.workspace_id,
            session.session_id,
            "Current session",
            "uncommitted replay should not be vector indexed",
        ))
        .await?;

    assert_eq!(
        store
            .rebuild_committed_memory_vectors(&local_vector_scope("default"))
            .await?,
        2
    );
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Ready
    );
    let candidates = store
        .query_memory_vector_candidates(
            MemoryRecallQuery {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                workspace_id: "default".to_owned(),
                session_id: None,
                scopes: vec![MemoryScope::User, MemoryScope::Workspace],
                external_scope: None,
                prompt: "hybrid release concise".to_owned(),
                limit: 8,
                char_budget: 1024,
                min_score: Some(1),
                now: OffsetDateTime::UNIX_EPOCH,
            },
            &local_vector_query_context(),
        )
        .await?;
    let ids = candidates
        .iter()
        .map(|candidate| candidate.memory_id.clone())
        .collect::<Vec<_>>();
    assert!(ids.contains(&workspace.memory_id));
    assert!(ids.contains(&user.memory_id));

    assert_eq!(
        store
            .delete_memory_vector_index(&local_vector_scope("default"))
            .await?,
        2
    );
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    assert!(store.get_memory(&workspace.memory_id).await?.is_some());
    assert!(store.get_memory(&user.memory_id).await?.is_some());
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_vector_index_schema_excludes_raw_embeddings_and_external_provider_columns(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-vector-index-privacy-schema");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    drop(store);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let columns =
        sqlx::query("SELECT name FROM pragma_table_info('memory_vector_index') ORDER BY cid")
            .fetch_all(&pool)
            .await?
            .into_iter()
            .map(|row| row.get::<String, _>("name"))
            .collect::<Vec<_>>();

    assert_eq!(
        columns,
        vec![
            "memory_id",
            "workspace_id",
            "scope",
            "index_revision",
            "content_terms",
            "updated_at",
            "source_digest"
        ]
    );
    let rendered = columns.join(",");
    for forbidden in [
        "raw_memory",
        "raw_prompt",
        "embedding_vector",
        "query_vector",
        "provider",
        "external_vector",
    ] {
        assert!(!rendered.contains(forbidden), "forbidden={forbidden}");
    }
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_importance_schema_is_created() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-importance-schema");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    drop(store);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let row = sqlx::query("SELECT sql FROM sqlite_master WHERE name = 'memory_importance_records'")
        .fetch_one(&pool)
        .await?;
    let sql = row.get::<String, _>("sql");
    assert!(sql.contains("memory_id"));
    assert!(sql.contains("review_state"));
    assert!(
        sql.contains("PRIMARY KEY (workspace_id, memory_id)")
            || sql.contains("UNIQUE(workspace_id, memory_id)")
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_store_persists_maintenance_jobs_without_task_or_session() -> Result<()> {
    let db_url = temp_sqlite_database_url("maintenance-jobs");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let job = MaintenanceJobRecord::pending(
        "memory_fts.backfill".to_owned(),
        r#"{"batch_size":100}"#.to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    );

    let created = store.create_maintenance_job(job).await?;
    let runnable = store
        .list_runnable_maintenance_jobs(OffsetDateTime::UNIX_EPOCH, 10)
        .await?;

    assert_eq!(runnable, vec![created]);
    Ok(())
}

#[tokio::test]
async fn sqlite_persists_committed_memory_importance_tags_without_inline_memory() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-importance-persistence");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let memory = store
        .create_memory(MemoryRecord::new_workspace(
            "workspace-1".to_owned(),
            "Decision".to_owned(),
            "Use FTS first".to_owned(),
            now,
        ))
        .await?;
    let proposal = MemoryImportanceRecord::new_proposal(
        "workspace-1".to_owned(),
        memory.memory_id.clone(),
        MemoryImportanceTag::High,
        MemoryImportanceSignal::ExplicitUserEdict,
        MemoryImportanceSource::HeuristicExtract,
        now,
    )?;

    store.persist_memory_importance_record(proposal).await?;
    assert!(store
        .list_committed_memory_importance_tags(
            "workspace-1",
            std::slice::from_ref(&memory.memory_id),
        )
        .await?
        .is_empty());

    store
        .review_memory_importance_tag(
            "workspace-1",
            &memory.memory_id,
            MemoryImportanceReviewState::Committed,
            Some("accept".to_owned()),
            now,
        )
        .await?;

    let tags = store
        .list_committed_memory_importance_tags(
            "workspace-1",
            std::slice::from_ref(&memory.memory_id),
        )
        .await?;
    assert_eq!(tags[0].tag, MemoryImportanceTag::High);
    assert_eq!(tags[0].source, MemoryImportanceSource::HeuristicExtract);
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_quality_counts_committed_tags_and_deposition_metadata() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-quality-counts");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let workspace_id = "quality-workspace";
    let now = OffsetDateTime::UNIX_EPOCH;

    let memory = store
        .create_memory(MemoryRecord::new_workspace(
            workspace_id.to_owned(),
            "quality title".to_owned(),
            "raw-quality-secret must not be surfaced".to_owned(),
            now,
        ))
        .await?;
    store
        .persist_memory_importance_record(MemoryImportanceRecord::new_proposal(
            workspace_id.to_owned(),
            memory.memory_id.clone(),
            MemoryImportanceTag::High,
            MemoryImportanceSignal::ExplicitUserEdict,
            MemoryImportanceSource::OperatorOverride,
            now,
        )?)
        .await?;
    store
        .review_memory_importance_tag(
            workspace_id,
            &memory.memory_id,
            MemoryImportanceReviewState::Committed,
            Some("operator".to_owned()),
            now,
        )
        .await?;

    assert_eq!(store.count_committed_memories(workspace_id).await?, 1);
    assert_eq!(
        store
            .count_committed_memory_importance_tags(workspace_id)
            .await?,
        1
    );
    let rendered = format!(
        "{:?}",
        store
            .count_committed_memory_importance_tags(workspace_id)
            .await?
    );
    assert!(!rendered.contains("raw-quality-secret"));
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_fts_backfill_requires_full_coverage() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-backfill");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory("default", "first", "first content"))
        .await?;
    store
        .create_memory(make_workspace_memory("default", "second", "second content"))
        .await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&sqlx::SqlitePool::connect(&db_url).await?)
        .await?;

    let first: MemoryFtsBackfillStatus = store.backfill_memory_fts(1).await?;
    assert_eq!(first.inserted_count, 1);
    assert!(!first.ready);

    let second = store.backfill_memory_fts(1).await?;
    assert_eq!(second.inserted_count, 1);
    assert!(second.ready);
    Ok(())
}

#[tokio::test]
async fn sqlite_maintenance_scheduler_runs_fts_backfill_without_task_state() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-maintenance-scheduler");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory("default", "title", "content"))
        .await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&sqlx::SqlitePool::connect(&db_url).await?)
        .await?;
    let job = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".to_owned(),
            r#"{"batch_size":100}"#.to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;

    assert_eq!(
        store
            .run_due_maintenance_jobs_once(OffsetDateTime::UNIX_EPOCH)
            .await?,
        1
    );
    let completed = store
        .get_maintenance_job(&job.maintenance_job_id)
        .await?
        .expect("maintenance job");
    assert_eq!(completed.lifecycle_state.as_str(), "SUCCEEDED");
    assert_eq!(store.backfill_memory_fts(1).await?.inserted_count, 0);
    Ok(())
}

#[tokio::test]
async fn sqlite_maintenance_scheduler_requeues_incomplete_fts_backfill() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-maintenance-requeue");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory("default", "first", "content"))
        .await?;
    store
        .create_memory(make_workspace_memory("default", "second", "content"))
        .await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&sqlx::SqlitePool::connect(&db_url).await?)
        .await?;
    let job = store
        .create_maintenance_job(MaintenanceJobRecord::pending(
            "memory_fts.backfill".to_owned(),
            r#"{"batch_size":1}"#.to_owned(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;

    let successful = store
        .run_due_maintenance_jobs_once(OffsetDateTime::UNIX_EPOCH)
        .await?;
    assert_eq!(successful, 0, "an incomplete index is not a successful job");
    let segment = store
        .get_maintenance_job(&job.maintenance_job_id)
        .await?
        .unwrap();
    assert_eq!(segment.lifecycle_state.as_str(), "CONTINUED");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(segment.output_json.as_deref().unwrap())?
            ["ready"],
        false
    );

    let runnable = store
        .list_runnable_maintenance_jobs(OffsetDateTime::UNIX_EPOCH, 10)
        .await?;
    assert_eq!(runnable.len(), 1);
    assert_eq!(runnable[0].job_type, "memory_fts.backfill");
    Ok(())
}

#[tokio::test]
async fn sqlite_connect_queues_fts_backfill_when_coverage_is_incomplete() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-connect-queue");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory("default", "title", "content"))
        .await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&pool)
        .await?;
    drop(store);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runnable = reopened
        .list_runnable_maintenance_jobs(OffsetDateTime::now_utc(), 10)
        .await?;
    assert_eq!(runnable.len(), 1);
    assert_eq!(runnable[0].job_type, "memory_fts.backfill");
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_fts_recall_scores_ready_scope_filtered_matches() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-recall");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    let matched = make_workspace_memory(&session.workspace_id, "Release plan", "FTS candidate");
    store.create_memory(matched.clone()).await?;
    store
        .create_memory(make_workspace_memory(
            "other",
            "Release plan",
            "wrong workspace",
        ))
        .await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id),
            scopes: vec![MemoryScope::Workspace],
            external_scope: None,
            prompt: "release".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record.memory_id, matched.memory_id);
    assert!(results[0].score > 0);
    assert_eq!(results[0].matched_terms, vec!["release"]);
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_outcome_reports_fts_path_and_breakdown() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-outcome-fts");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    store
        .create_memory(make_workspace_memory(
            &session.workspace_id,
            "Release plan",
            "candidate",
        ))
        .await?;
    let outcome = store
        .recall_memories_for_context_with_diagnostics(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id,
            session_id: Some(session.session_id),
            scopes: vec![MemoryScope::Workspace],
            external_scope: None,
            prompt: "release".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    assert_eq!(outcome.diagnostics.adapter_path.as_str(), "fts");
    assert_eq!(outcome.diagnostics.candidate_count, 1);
    assert_eq!(outcome.diagnostics.scored_count, 1);
    assert_eq!(outcome.diagnostics.post_min_score_count, 1);
    let breakdown = outcome.results[0].score_breakdown.as_ref().unwrap();
    assert_eq!(breakdown.scoring_version, 1);
    assert!(breakdown.fts_rank_component.unwrap_or_default() > 0);
    assert_eq!(breakdown.scope_boost, 6);
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_outcome_reports_store_empty_without_results() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-outcome-empty");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let outcome = store
        .recall_memories_for_context_with_diagnostics(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: None,
            scopes: vec![MemoryScope::User],
            external_scope: None,
            prompt: "release".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    assert!(outcome.results.is_empty());
    assert_eq!(outcome.diagnostics.candidate_count, 0);
    assert_eq!(
        outcome.diagnostics.zero_match_bucket.unwrap().as_str(),
        "store_empty"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_outcome_reports_no_terms() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-outcome-no-terms");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory(
            "default",
            "Release plan",
            "candidate",
        ))
        .await?;
    let outcome = store
        .recall_memories_for_context_with_diagnostics(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: None,
            scopes: vec![MemoryScope::Workspace],
            external_scope: None,
            prompt: "!!!".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    assert!(outcome.results.is_empty());
    assert_eq!(outcome.diagnostics.candidate_count, 1);
    assert_eq!(outcome.diagnostics.scored_count, 1);
    assert_eq!(outcome.diagnostics.post_min_score_count, 0);
    assert_eq!(
        outcome.diagnostics.zero_match_bucket.unwrap().as_str(),
        "no_terms"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_outcome_reports_below_min_score() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-recall-outcome-min-score");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    store
        .create_memory(make_workspace_memory(
            "default",
            "Release plan",
            "candidate",
        ))
        .await?;
    let outcome = store
        .recall_memories_for_context_with_diagnostics(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: None,
            scopes: vec![MemoryScope::Workspace],
            external_scope: None,
            prompt: "release".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(10_000),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    assert!(outcome.results.is_empty());
    assert_eq!(outcome.diagnostics.candidate_count, 1);
    assert_eq!(outcome.diagnostics.scored_count, 1);
    assert_eq!(outcome.diagnostics.post_min_score_count, 0);
    assert_eq!(
        outcome.diagnostics.zero_match_bucket.unwrap().as_str(),
        "below_min_score"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_recall_falls_back_when_fts_query_fails() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-query-fallback");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    let memory = make_workspace_memory(&session.workspace_id, "Release plan", "fallback content");
    store.create_memory(memory.clone()).await?;
    sqlx::query("DROP TABLE memory_fts_v2")
        .execute(&sqlx::SqlitePool::connect(&db_url).await?)
        .await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id,
            session_id: Some(session.session_id),
            scopes: vec![MemoryScope::Workspace],
            external_scope: None,
            prompt: "release".to_owned(),
            limit: 4,
            char_budget: 1024,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record.memory_id, memory.memory_id);
    assert_eq!(
        results[0]
            .degraded_reason
            .as_ref()
            .map(|value| value.as_str()),
        Some("keyword_fallback")
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_fts_recall_preserves_unmatched_current_session_memory() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-session-continuity");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;
    let workspace = make_workspace_memory(&session.workspace_id, "Release plan", "matched");
    let current = make_session_memory(
        &session.workspace_id,
        session.session_id.clone(),
        "Current focus",
        "unrelated continuity",
    );
    store.create_memory(workspace.clone()).await?;
    store.create_memory(current.clone()).await?;

    let results = store
        .recall_memories_for_context(MemoryRecallQuery {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id,
            session_id: Some(session.session_id),
            scopes: vec![MemoryScope::Workspace, MemoryScope::Session],
            external_scope: None,
            prompt: "release".to_owned(),
            limit: 8,
            char_budget: 1024,
            min_score: Some(1),
            now: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;

    let ids = results
        .iter()
        .map(|result| result.record.memory_id.clone())
        .collect::<Vec<_>>();
    assert!(ids.contains(&workspace.memory_id));
    assert!(ids.contains(&current.memory_id));
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_write_syncs_fts_transactionally() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-write-sync");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let memory = make_workspace_memory("default", "FTS title", "FTS content");

    store.create_memory(memory.clone()).await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let row = sqlx::query("SELECT title, content FROM memory_fts_v2 WHERE memory_id = ?1")
        .bind(memory.memory_id.0.to_string())
        .fetch_one(&pool)
        .await?;
    assert_eq!(row.get::<String, _>("title"), "fts title");
    assert_eq!(row.get::<String, _>("content"), "content fts");
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_update_replaces_fts_row() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-update-sync");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut memory = make_workspace_memory("default", "Old title", "Old content");
    store.create_memory(memory.clone()).await?;

    memory.title = "New title".to_owned();
    memory.content = "New content".to_owned();
    memory.updated_at = OffsetDateTime::now_utc();
    store.update_memory(memory.clone()).await?;

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let rows = sqlx::query("SELECT title, content FROM memory_fts_v2 WHERE memory_id = ?1")
        .bind(memory.memory_id.0.to_string())
        .fetch_all(&pool)
        .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get::<String, _>("title"), "new title");
    assert_eq!(rows[0].get::<String, _>("content"), "content new");
    Ok(())
}

#[tokio::test]
async fn sqlite_memory_fts_failure_rolls_back_base_write() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-fts-write-rollback");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query("DROP TABLE memory_fts_v2")
        .execute(&pool)
        .await?;
    let memory = make_workspace_memory("default", "FTS title", "FTS content");

    let error = store
        .create_memory(memory.clone())
        .await
        .expect_err("missing FTS table should fail the memory write");

    assert!(error.to_string().contains("memory_fts_v2"));
    assert!(store.get_memory(&memory.memory_id).await?.is_none());
    Ok(())
}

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
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            external_scope: None,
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
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::User, MemoryScope::Workspace],
            external_scope: None,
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
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::Session],
            external_scope: None,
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
            owner_id: zen_agent_domain::UserId::local_single_user(),
            workspace_id: session.workspace_id.clone(),
            session_id: Some(session.session_id.clone()),
            scopes: vec![MemoryScope::Workspace],
            external_scope: None,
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

    let mut run = MemoryDepositionRunSummary::new(
        "workspace-1".to_owned(),
        "manual".to_owned(),
        1,
        4,
        1,
        0,
        0,
        OffsetDateTime::UNIX_EPOCH,
    )?;
    run.degraded_count = 1;
    run.degraded_reason = Some(MemoryDepositionDegradedReason::Timeout);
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
    assert_eq!(
        runs[0].degraded_reason,
        Some(MemoryDepositionDegradedReason::Timeout)
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_reads_only_accepted_importance_annotations() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-accepted-importance");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let target = store
        .create_memory(make_workspace_memory(
            "workspace-1",
            "target",
            "accepted target",
        ))
        .await?;
    let rejected_memory = store
        .create_memory(make_workspace_memory(
            "workspace-1",
            "rejected",
            "rejected target",
        ))
        .await?;

    let mut accepted = make_memory_deposition_candidate_for_test("workspace-1");
    accepted.state = MemoryDepositionState::Accepted;
    accepted.accepted_memory_id = Some(target.memory_id.clone());
    accepted.importance_signal = Some(MemoryImportanceSignal::StableWorkspaceDecision);
    accepted.updated_at = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1);
    store.persist_memory_deposition_candidate(accepted).await?;

    let mut older_duplicate = make_memory_deposition_candidate_for_test("workspace-1");
    older_duplicate.duplicate_key = "WORKSPACE:tool_rule:older-duplicate:test".to_owned();
    older_duplicate.state = MemoryDepositionState::Accepted;
    older_duplicate.accepted_memory_id = Some(target.memory_id.clone());
    older_duplicate.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    older_duplicate.updated_at = OffsetDateTime::UNIX_EPOCH;
    store
        .persist_memory_deposition_candidate(older_duplicate)
        .await?;

    let mut proposed = make_memory_deposition_candidate_for_test("workspace-1");
    proposed.duplicate_key = "WORKSPACE:tool_rule:proposed:test".to_owned();
    proposed.accepted_memory_id = Some(rejected_memory.memory_id.clone());
    proposed.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    store.persist_memory_deposition_candidate(proposed).await?;

    let mut rejected = make_memory_deposition_candidate_for_test("workspace-1");
    rejected.duplicate_key = "WORKSPACE:tool_rule:rejected:test".to_owned();
    rejected.state = MemoryDepositionState::Rejected;
    rejected.accepted_memory_id = Some(rejected_memory.memory_id.clone());
    rejected.importance_signal = Some(MemoryImportanceSignal::RepeatedToolFailure);
    store.persist_memory_deposition_candidate(rejected).await?;

    let mut accepted_without_memory = make_memory_deposition_candidate_for_test("workspace-1");
    accepted_without_memory.duplicate_key = "WORKSPACE:tool_rule:no-memory:test".to_owned();
    accepted_without_memory.state = MemoryDepositionState::Accepted;
    accepted_without_memory.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
    store
        .persist_memory_deposition_candidate(accepted_without_memory)
        .await?;

    let mut confidence_only = make_memory_deposition_candidate_for_test("workspace-1");
    confidence_only.duplicate_key = "WORKSPACE:tool_rule:confidence-only:test".to_owned();
    confidence_only.state = MemoryDepositionState::Accepted;
    confidence_only.accepted_memory_id = Some(rejected_memory.memory_id.clone());
    confidence_only.confidence_label = "high".to_owned();
    confidence_only.importance_signal = None;
    store
        .persist_memory_deposition_candidate(confidence_only)
        .await?;

    let annotations = store
        .list_accepted_memory_importance(
            "workspace-1",
            &[target.memory_id.clone(), rejected_memory.memory_id.clone()],
        )
        .await?;
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].memory_id, target.memory_id);
    assert_eq!(annotations[0].scope, MemoryScope::Workspace);
    assert_eq!(
        annotations[0].importance_signal,
        MemoryImportanceSignal::StableWorkspaceDecision
    );

    let empty = store
        .list_accepted_memory_importance("workspace-1", &[])
        .await?;
    assert!(empty.is_empty());
    Ok(())
}

#[tokio::test]
async fn sqlite_lists_only_accepted_workspace_tool_rules() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-tool-rules");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let newest = store
        .create_memory(make_workspace_memory(
            "workspace-1",
            "newest",
            "newest rule",
        ))
        .await?;
    let oldest = store
        .create_memory(make_workspace_memory(
            "workspace-1",
            "oldest",
            "oldest rule",
        ))
        .await?;
    let user_rule = store
        .create_memory(make_user_memory("user", "user rule"))
        .await?;
    let other_workspace = store
        .create_memory(make_workspace_memory("workspace-2", "other", "other rule"))
        .await?;

    let mut first = make_memory_deposition_candidate_for_test("workspace-1");
    first.state = MemoryDepositionState::Accepted;
    first.accepted_memory_id = Some(oldest.memory_id.clone());
    first.updated_at = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1);
    store.persist_memory_deposition_candidate(first).await?;

    let mut second = make_memory_deposition_candidate_for_test("workspace-1");
    second.duplicate_key = "WORKSPACE:tool_rule:second:test".to_owned();
    second.state = MemoryDepositionState::Accepted;
    second.accepted_memory_id = Some(newest.memory_id.clone());
    second.updated_at = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(2);
    store.persist_memory_deposition_candidate(second).await?;

    let mut duplicate_second = make_memory_deposition_candidate_for_test("workspace-1");
    duplicate_second.duplicate_key = "WORKSPACE:tool_rule:duplicate-second:test".to_owned();
    duplicate_second.state = MemoryDepositionState::Accepted;
    duplicate_second.accepted_memory_id = Some(newest.memory_id.clone());
    duplicate_second.updated_at = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(3);
    store
        .persist_memory_deposition_candidate(duplicate_second)
        .await?;

    let mut non_workspace = make_memory_deposition_candidate_for_test("workspace-1");
    non_workspace.duplicate_key = "USER:tool_rule:user:test".to_owned();
    non_workspace.scope = MemoryScope::User;
    non_workspace.state = MemoryDepositionState::Accepted;
    non_workspace.accepted_memory_id = Some(user_rule.memory_id);
    store
        .persist_memory_deposition_candidate(non_workspace)
        .await?;

    let mut other = make_memory_deposition_candidate_for_test("workspace-2");
    other.duplicate_key = "WORKSPACE:tool_rule:other-workspace:test".to_owned();
    other.state = MemoryDepositionState::Accepted;
    other.accepted_memory_id = Some(other_workspace.memory_id);
    store.persist_memory_deposition_candidate(other).await?;

    let ids = store
        .list_accepted_workspace_tool_rule_memory_ids("workspace-1", 1)
        .await?;
    assert_eq!(ids, vec![newest.memory_id.clone()]);

    let ids = store
        .list_accepted_workspace_tool_rule_memory_ids("workspace-1", 10)
        .await?;
    assert_eq!(
        ids,
        vec![newest.memory_id.clone(), oldest.memory_id.clone()]
    );

    // A newer Team rule and an external rule must not take the local slot.
    use zen_agent_domain::{OrgRole, TeamUser, UserId};
    use zen_agent_ports::TeamIdentityStorePort;
    let team = TeamUser {
        user_id: UserId(Uuid::new_v4()),
        display_name: "tool scope".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&team).await?;
    let team_rule = store
        .create_memory_for_owner(
            &team.user_id,
            make_workspace_memory("workspace-1", "team", "team rule"),
        )
        .await?;
    let mut external = make_workspace_memory("workspace-1", "channel", "channel rule");
    external.external_scope = Some("channel-a".into());
    let external = store.create_memory(external).await?;
    for record in [&team_rule, &external] {
        let mut candidate = make_memory_deposition_candidate_for_test("workspace-1");
        candidate.duplicate_key = format!("WORKSPACE:tool_rule:{}:test", record.memory_id.0);
        candidate.state = MemoryDepositionState::Accepted;
        candidate.accepted_memory_id = Some(record.memory_id.clone());
        candidate.updated_at = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(4);
        store.persist_memory_deposition_candidate(candidate).await?;
    }
    let owner = UserId::local_single_user();
    let recalled = [
        oldest.memory_id.clone(),
        team_rule.memory_id.clone(),
        external.memory_id,
    ];
    assert_eq!(
        store
            .list_tool_rule_ids_for_prompt(&owner, "workspace-1", 1, &[])
            .await?,
        vec![newest.memory_id.clone()]
    );
    assert_eq!(
        store
            .list_tool_rule_ids_for_prompt(&owner, "workspace-1", 1, &recalled)
            .await?,
        vec![newest.memory_id.clone(), oldest.memory_id.clone()]
    );
    assert_eq!(
        store
            .list_tool_rule_ids_for_prompt(&team.user_id, "workspace-1", 1, &recalled)
            .await?,
        vec![team_rule.memory_id]
    );
    assert_eq!(
        store
            .list_tool_rule_ids_for_prompt(&owner, "workspace-1", 2, &[])
            .await?,
        vec![newest.memory_id, oldest.memory_id.clone()]
    );

    // RFC 3339 drops trailing zeros. A fractional timestamp must sort after
    // the whole second even when the text comparison would reverse them.
    let mut latest = make_memory_deposition_candidate_for_test("workspace-1");
    latest.duplicate_key = "WORKSPACE:tool_rule:subsecond:test".to_owned();
    latest.state = MemoryDepositionState::Accepted;
    latest.accepted_memory_id = Some(oldest.memory_id.clone());
    latest.updated_at = OffsetDateTime::UNIX_EPOCH + time::Duration::nanoseconds(3_000_000_001);
    store.persist_memory_deposition_candidate(latest).await?;
    assert_eq!(
        store
            .list_tool_rule_ids_for_prompt(&owner, "workspace-1", 1, &[])
            .await?,
        vec![oldest.memory_id]
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_deposition_candidate_importance_signal_round_trips() -> Result<()> {
    let db_url = temp_sqlite_database_url("memory-candidate-importance-round-trip");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut candidate = make_memory_deposition_candidate_for_test("workspace-1");
    candidate.importance_signal = Some(MemoryImportanceSignal::RepeatedToolFailure);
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

    sqlx::query(
        "UPDATE memory_deposition_candidates SET importance_signal = NULL WHERE candidate_id = ?1",
    )
    .bind(candidate.candidate_id.0.to_string())
    .execute(&sqlx::SqlitePool::connect(&db_url).await?)
    .await?;
    let historical = store
        .get_memory_deposition_candidate_by_duplicate_key(&duplicate_key)
        .await?
        .expect("historical candidate");
    assert_eq!(historical.importance_signal, None);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn raw_recall_query(limit: usize, min_score: u32) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "default".to_owned(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "signal".to_owned(),
        limit,
        char_budget: 1,
        min_score: Some(min_score),
        now: OffsetDateTime::UNIX_EPOCH,
    }
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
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

#[tokio::test]
async fn v0201_raw_fts_respects_disable_flag() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect_with_fts_recall_enabled(
        &temp_sqlite_database_url("v0201-fts-off"),
        false,
    )
    .await?;
    store
        .create_memory(make_workspace_memory("default", "signal", "signal"))
        .await?;
    let batch = store
        .load_fts_recall_channel(RecallChannelRequest::for_query(raw_recall_query(8, 1)))
        .await?;
    assert!(batch.hits.is_empty());
    assert_eq!(
        batch.degraded_reason.map(|r| r.as_str()),
        Some("fts_disabled")
    );
    assert!(!store
        .load_keyword_recall_channel(RecallChannelRequest::for_query(raw_recall_query(8, 1)))
        .await?
        .hits
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn v0201_vector_update_invalidates_ready_index() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("v0201-vector-stale")).await?;
    let mut record = store
        .create_memory(make_workspace_memory("default", "alpha", "alpha"))
        .await?;
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Ready
    );
    record.title = "beta".into();
    record.content = "beta".into();
    store.update_memory(record).await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    Ok(())
}

#[tokio::test]
async fn v0201_fts_title_has_greater_weight_than_body() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("v0201-fts-weight")).await?;
    let a = store
        .create_memory(make_workspace_memory(
            "default",
            "signal filler",
            "filler filler",
        ))
        .await?;
    let b = store
        .create_memory(make_workspace_memory(
            "default",
            "filler filler",
            "signal filler",
        ))
        .await?;
    let batch = store
        .load_fts_recall_channel(RecallChannelRequest::for_query(raw_recall_query(8, 1)))
        .await?;
    let score = |id: &zen_agent_domain::MemoryId| {
        batch
            .hits
            .iter()
            .find(|h| &h.identity.0 == id)
            .unwrap()
            .score
            .native_score_micros
    };
    assert!(score(&a.memory_id) > score(&b.memory_id));
    Ok(())
}

#[tokio::test]
async fn v0201_vector_coverage_global_updates_moves_and_rebuild_rollback() -> Result<()> {
    let url = temp_sqlite_database_url("v0201-vector-coverage");
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let mut user = store
        .create_memory(MemoryRecord::new_user(
            "alpha".into(),
            "alpha".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let mut a = store
        .create_memory(make_workspace_memory("default", "alpha", "alpha"))
        .await?;
    let mut b = store
        .create_memory(make_workspace_memory("other", "alpha", "alpha"))
        .await?;
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("other"))
        .await?;
    let mut alpha_query = raw_recall_query(8, 1);
    alpha_query.prompt = "alpha".into();
    alpha_query.scopes.push(MemoryScope::User);
    let batch = store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(alpha_query),
            &local_vector_query_context(),
        )
        .await?;
    assert!(batch
        .hits
        .iter()
        .any(|h| h.identity.0 == user.memory_id && h.score.index_revision == Some(2)));
    user.content = "beta".into();
    store.update_memory(user).await?;
    for workspace in ["default", "other"] {
        assert_eq!(
            store
                .inspect_memory_vector_index(&local_vector_scope(workspace))
                .await?,
            MemoryVectorIndexState::Stale
        );
    }
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("default"))
        .await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Ready
    );
    a.workspace_id = Some("other".into());
    store.update_memory(a).await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("other"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    b.content = "beta".into();
    store.update_memory(b).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TRIGGER reject_vector BEFORE INSERT ON memory_vector_index BEGIN SELECT RAISE(ABORT, 'fault'); END").execute(&pool).await?;
    let revision: i64 = sqlx::query_scalar(
        "SELECT rebuild_revision FROM memory_vector_index_metadata WHERE partition_key = 'USER'",
    )
    .fetch_one(&pool)
    .await?;
    assert!(store
        .rebuild_committed_memory_vectors(&local_vector_scope("other"))
        .await
        .is_err());
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT rebuild_revision FROM memory_vector_index_metadata WHERE partition_key = 'USER'").fetch_one(&pool).await?, revision);
    sqlx::query("DROP TRIGGER reject_vector")
        .execute(&pool)
        .await?;
    store
        .rebuild_committed_memory_vectors(&local_vector_scope("other"))
        .await?;
    store
        .create_memory(make_workspace_memory("default", "beta", "beta"))
        .await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("default"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    sqlx::query("UPDATE memory_vector_index SET source_digest = NULL")
        .execute(&pool)
        .await?;
    assert_eq!(
        store
            .inspect_memory_vector_index(&local_vector_scope("other"))
            .await?,
        MemoryVectorIndexState::Stale
    );
    assert!(store
        .load_vector_recall_channel(
            RecallChannelRequest::for_query(raw_recall_query(8, 1)),
            &local_vector_query_context()
        )
        .await?
        .hits
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn v0201_partial_fts_coverage_keeps_keyword_and_does_not_backfill() -> Result<()> {
    let url = temp_sqlite_database_url("v0201-partial-fts");
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store
        .create_memory(make_workspace_memory("default", "signal", "signal"))
        .await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&pool)
        .await?;
    let batch = store
        .load_fts_recall_channel(RecallChannelRequest::for_query(raw_recall_query(8, 1)))
        .await?;
    assert!(batch.hits.is_empty());
    assert_eq!(
        batch.degraded_reason.map(|r| r.as_str()),
        Some("fts_index_not_ready")
    );
    assert!(!store
        .load_keyword_recall_channel(RecallChannelRequest::for_query(raw_recall_query(8, 1)))
        .await?
        .hits
        .is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memory_fts_v2")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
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

#[tokio::test]
async fn m3_t22_sqlite_batch_lookup_and_working_memory_pushdown_benchmark() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        temp.path().join("t22_bench.sqlite").display()
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let session_id = SessionId(Uuid::new_v4());
    let base = OffsetDateTime::UNIX_EPOCH;

    // Seed 16 tool-rule workspace memories + 980 background workspace/session memories + 4 working-memory USER records (including `_` and `%` literals).
    let mut rule_ids = Vec::with_capacity(16);
    for idx in 0..16usize {
        let record = MemoryRecord::new_workspace(
            "ws-bench".to_string(),
            format!("tool_rule_{idx:02}"),
            format!("Tool rule content {idx}"),
            base + time::Duration::seconds(idx as i64),
        );
        rule_ids.push(record.memory_id.clone());
        store.create_memory(record).await?;
    }
    let wm_match_old = MemoryRecord::new_user(
        "wm_100%:goal".to_string(),
        "older".to_string(),
        base + time::Duration::seconds(10),
    );
    let wm_match_new = MemoryRecord::new_user(
        "wm_100%:goal".to_string(),
        "newer".to_string(),
        base + time::Duration::seconds(20),
    );
    let wm_wildcard_trap = MemoryRecord::new_user(
        "wmX100ZZ:trap".to_string(),
        "must not match literal underscore/percent prefix".to_string(),
        base + time::Duration::seconds(30),
    );
    let wm_ws_same_prefix = MemoryRecord::new_workspace(
        "ws-bench".to_string(),
        "wm_100%:workspace_noise".to_string(),
        "workspace scope must be excluded".to_string(),
        base + time::Duration::seconds(40),
    );
    for r in [
        &wm_match_old,
        &wm_match_new,
        &wm_wildcard_trap,
        &wm_ws_same_prefix,
    ] {
        store.create_memory(r.clone()).await?;
    }

    // Bulk insert 980 extra workspace memories directly via SQL for realistic 1k dataset.
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let mut tx = pool.begin().await?;
    let owner = zen_agent_domain::UserId::local_single_user().0.to_string();
    for i in 0..980usize {
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO memories(memory_id,workspace_id,scope,session_id,source_task_id,title,content,created_at,updated_at,owner_id) VALUES(?1,'ws-bench','WORKSPACE',NULL,NULL,?2,?3,'2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',?4)",
        )
        .bind(&id)
        .bind(format!("filler_{i}"))
        .bind("x".repeat(256))
        .bind(&owner)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    pool.close().await;

    // 1. Verify get_memories_by_ids order preservation, deduplication, and batch vs N+1 latency.
    let mut query_ids = rule_ids.clone();
    query_ids.reverse();
    query_ids.push(rule_ids[0].clone()); // duplicate
    let t_n1 = std::time::Instant::now();
    let mut n1_out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for id in &query_ids {
        if seen.insert(id.clone()) {
            if let Some(m) = store.get_memory(id).await? {
                n1_out.push(m);
            }
        }
    }
    let n1_ms = t_n1.elapsed().as_secs_f64() * 1000.0;

    let t_batch = std::time::Instant::now();
    let batch_out = store.get_memories_by_ids(&query_ids).await?;
    let batch_ms = t_batch.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(batch_out.len(), 16);
    assert_eq!(
        batch_out.iter().map(|m| &m.memory_id).collect::<Vec<_>>(),
        n1_out.iter().map(|m| &m.memory_id).collect::<Vec<_>>()
    );

    // 2. Verify list_user_memories_by_title_prefix pushdown vs full list_memories_for_context.
    let t_full = std::time::Instant::now();
    let all_context = store
        .list_memories_for_context("ws-bench", Some(&session_id))
        .await?;
    let full_ms = t_full.elapsed().as_secs_f64() * 1000.0;

    let t_push = std::time::Instant::now();
    let pushed = store
        .list_user_memories_by_title_prefix("ws-bench", Some(&session_id), "wm_100%:")
        .await?;
    let push_ms = t_push.elapsed().as_secs_f64() * 1000.0;

    assert_eq!(all_context.len(), 1000);
    assert_eq!(pushed.len(), 2);
    assert_eq!(pushed[0].memory_id, wm_match_new.memory_id);
    assert_eq!(pushed[1].memory_id, wm_match_old.memory_id);

    eprintln!(
        "[M3-T2.2 BENCH n=1000] tool_rule_16: n+1(16 queries)={:.3}ms vs batch(1 query)={:.3}ms | working_memory: full_load(1000 rows)={:.3}ms vs pushdown(2 rows)={:.3}ms",
        n1_ms, batch_ms, full_ms, push_ms
    );
    Ok(())
}
