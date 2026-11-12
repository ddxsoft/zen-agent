use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{MemoryDepositionStorePort, MemoryStorePort};

#[tokio::test]
async fn archivist_pending_restart_and_competing_commits_do_not_lose_events() -> Result<()> {
    use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("pages.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::now_utc();
    let session_id = SessionId(uuid::Uuid::new_v4());
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "a".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut items = vec![];
    for text in ["First new fact", "Second new fact"] {
        let event = store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: "{}".to_owned(),
                recorded_at: now,
            })
            .await?;
        let mut c = candidate("a", MemoryScope::Workspace);
        c.content_preview = text.to_owned();
        c.duplicate_key =
            derive_memory_deposition_duplicate_key_v2("a", &c.scope, c.kind, "", text)?;
        c.source_sequence_start = Some(event.sequence_no);
        c.source_sequence_end = Some(event.sequence_no);
        c.source_event_ids = vec![event.event_id.0.to_string()];
        items.push(MemoryArchivistPageItem {
            sequence_no: event.sequence_no,
            admission: Some(MemoryDepositionAdmission {
                candidate: c,
                accepted_memory: None,
            }),
        });
    }
    let mut page = MemoryArchivistPageCommit {
        workspace_id: "a".to_owned(),
        session_id: session_id.clone(),
        expected_revision: None,
        pending_through_sequence: 2,
        items,
        max_source_events: 64,
        max_candidates: 1,
        run: MemoryDepositionRunSummary::new(
            "a".to_owned(),
            "explicit".to_owned(),
            0,
            0,
            0,
            0,
            0,
            now,
        )?,
    };
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TRIGGER fail_page_run BEFORE INSERT ON memory_deposition_runs BEGIN SELECT RAISE(ABORT,'synthetic run failure'); END").execute(&raw).await?;
    assert!(store
        .commit_memory_archivist_page(page.clone())
        .await
        .is_err());
    assert!(store
        .get_memory_archivist_progress("a", &session_id)
        .await?
        .is_none());
    assert!(store
        .list_latest_memory_deposition_candidates("a", 10)
        .await?
        .is_empty());
    sqlx::query("DROP TRIGGER fail_page_run")
        .execute(&raw)
        .await?;
    let MemoryArchivistPageCommitOutcome::Committed { progress, run } =
        store.commit_memory_archivist_page(page.clone()).await?
    else {
        panic!("expected commit")
    };
    assert_eq!(progress.scanned_through_sequence, 1);
    assert_eq!(progress.pending_through_sequence, Some(2));
    assert_eq!(run.source_sequence_end, Some(1));
    let restarted = SqliteRuntimeStateStore::connect(&url).await?;
    assert_eq!(
        restarted
            .get_memory_archivist_progress("a", &session_id)
            .await?,
        Some(progress.clone())
    );
    page.expected_revision = Some(progress.revision);
    page.items.remove(0);
    page.run.run_id = MemoryDepositionRunId(uuid::Uuid::new_v4());
    sqlx::query("CREATE TRIGGER fail_page_candidate BEFORE INSERT ON memory_deposition_candidates BEGIN SELECT RAISE(ABORT,'synthetic candidate failure'); END").execute(&raw).await?;
    assert!(restarted
        .commit_memory_archivist_page(page.clone())
        .await
        .is_err());
    assert_eq!(
        restarted
            .get_memory_archivist_progress("a", &session_id)
            .await?,
        Some(progress)
    );
    assert_eq!(
        restarted
            .list_latest_memory_deposition_candidates("a", 10)
            .await?
            .len(),
        1
    );
    sqlx::query("DROP TRIGGER fail_page_candidate")
        .execute(&raw)
        .await?;
    let (a, b) = tokio::join!(
        store.commit_memory_archivist_page(page.clone()),
        restarted.commit_memory_archivist_page(page)
    );
    let outcomes = [a?, b?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(o, MemoryArchivistPageCommitOutcome::Committed { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(o, MemoryArchivistPageCommitOutcome::Conflict))
            .count(),
        1
    );
    let progress = restarted
        .get_memory_archivist_progress("a", &session_id)
        .await?
        .unwrap();
    assert_eq!(progress.scanned_through_sequence, 2);
    assert_eq!(progress.pending_through_sequence, None);
    assert_eq!(
        restarted
            .list_latest_memory_deposition_candidates("a", 10)
            .await?
            .len(),
        2
    );
    for (kind, payload) in [
        (RuntimeEventKind::AssistantTurnCompleted, "你好"),
        (RuntimeEventKind::ToolCallCompleted, "{}"),
    ] {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 0,
                event_kind: kind,
                payload_json: payload.to_owned(),
                recorded_at: now,
            })
            .await?;
    }
    let metrics = store
        .summarize_memory_archivist_window(&session_id, 2, 4)
        .await?;
    assert_eq!(metrics.payload_utf8_bytes, 8);
    assert_eq!(metrics.completed_turns, 1);
    assert_eq!(metrics.completed_tool_calls, 1);
    Ok(())
}

#[tokio::test]
async fn archivist_page_deduplicates_before_budget_and_is_session_scoped() -> Result<()> {
    use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let session_id = SessionId(uuid::Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "a".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut items = vec![];
    for index in 0..9 {
        let event = store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: "{}".to_owned(),
                recorded_at: now,
            })
            .await?;
        let mut c = candidate("a", MemoryScope::Workspace);
        if index == 8 {
            c.content_preview = "A new ninth fact".to_owned();
            c.duplicate_key = derive_memory_deposition_duplicate_key_v2(
                "a",
                &c.scope,
                c.kind,
                "",
                &c.content_preview,
            )?;
        }
        c.source_sequence_start = Some(event.sequence_no);
        c.source_sequence_end = Some(event.sequence_no);
        c.source_event_ids = vec![event.event_id.0.to_string()];
        items.push(MemoryArchivistPageItem {
            sequence_no: event.sequence_no,
            admission: Some(MemoryDepositionAdmission {
                candidate: c,
                accepted_memory: None,
            }),
        });
    }
    let page = MemoryArchivistPageCommit {
        workspace_id: "a".to_owned(),
        session_id: session_id.clone(),
        expected_revision: None,
        pending_through_sequence: 9,
        items,
        max_source_events: 64,
        max_candidates: 8,
        run: MemoryDepositionRunSummary::new(
            "a".to_owned(),
            "explicit".to_owned(),
            0,
            0,
            0,
            0,
            0,
            now,
        )?,
    };
    let outcome = store.commit_memory_archivist_page(page.clone()).await?;
    let MemoryArchivistPageCommitOutcome::Committed { progress, run } = outcome else {
        panic!("expected commit")
    };
    assert_eq!(progress.scanned_through_sequence, 9);
    assert_eq!(progress.pending_through_sequence, None);
    assert_eq!(run.proposed_count, 2);
    assert_eq!(run.duplicate_count, 7);
    assert_eq!(run.session_id, Some(session_id.clone()));
    assert!(matches!(
        store.commit_memory_archivist_page(page).await?,
        MemoryArchivistPageCommitOutcome::Conflict
    ));
    assert!(store
        .get_memory_archivist_progress("a", &SessionId(uuid::Uuid::new_v4()))
        .await?
        .is_none());
    Ok(())
}

fn candidate(workspace: &str, scope: MemoryScope) -> MemoryDepositionCandidate {
    MemoryDepositionCandidate::new(
        workspace.to_owned(),
        scope,
        MemoryDepositionKind::Decision,
        MemoryDepositionSource::RuntimeEventRange,
        String::new(),
        "decision".to_owned(),
        "Use consistent transactions".to_owned(),
        "high".to_owned(),
        OffsetDateTime::now_utc(),
    )
    .unwrap()
}

fn review_query(prompt: &str) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "b".into(),
        session_id: None,
        scopes: vec![MemoryScope::User, MemoryScope::Workspace],
        prompt: prompt.into(),
        limit: 8,
        char_budget: 4096,
        min_score: Some(1),
        now: OffsetDateTime::now_utc(),
    }
}

#[tokio::test]
async fn review_legacy_zero_matches_distinguish_query_store_and_gate() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let empty = store
        .recall_memories_for_context_with_diagnostics(review_query("!? "))
        .await?;
    assert_eq!(
        empty.diagnostics.zero_match_bucket,
        Some(MemoryRecallZeroMatchBucket::NoTerms)
    );
    let empty = store
        .recall_memories_for_context_with_diagnostics(review_query("signal"))
        .await?;
    assert_eq!(
        empty.diagnostics.zero_match_bucket,
        Some(MemoryRecallZeroMatchBucket::StoreEmpty)
    );
    store
        .create_memory(MemoryRecord::new_user(
            "signal".into(),
            "signal fact".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let unrelated = store
        .recall_memories_for_context_with_diagnostics(review_query("unrelated"))
        .await?;
    assert_eq!(unrelated.diagnostics.scored_count, 0);
    assert_eq!(unrelated.diagnostics.zero_match_bucket, None);
    let mut gated_query = review_query("signal");
    gated_query.min_score = Some(u32::MAX);
    let gated = store
        .recall_memories_for_context_with_diagnostics(gated_query)
        .await?;
    assert!(gated.diagnostics.scored_count > 0);
    assert_eq!(
        gated.diagnostics.zero_match_bucket,
        Some(MemoryRecallZeroMatchBucket::BelowMinScore)
    );
    Ok(())
}

#[tokio::test]
async fn review_user_accepted_importance_is_global_but_workspace_importance_is_scoped() -> Result<()>
{
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let mut ids = Vec::new();
    for scope in [MemoryScope::User, MemoryScope::Workspace] {
        let mut c = candidate("a", scope.clone());
        let m = if scope == MemoryScope::User {
            MemoryRecord::new_user(
                c.title_preview.clone(),
                c.content_preview.clone(),
                OffsetDateTime::now_utc(),
            )
        } else {
            MemoryRecord::new_workspace(
                "a".into(),
                c.title_preview.clone(),
                c.content_preview.clone(),
                OffsetDateTime::now_utc(),
            )
        };
        c.state = MemoryDepositionState::Accepted;
        c.accepted_memory_id = Some(m.memory_id.clone());
        c.importance_signal = Some(MemoryImportanceSignal::ExplicitUserEdict);
        ids.push(m.memory_id.clone());
        store
            .admit_memory_deposition(MemoryDepositionAdmission {
                candidate: c,
                accepted_memory: Some(m),
            })
            .await?;
    }
    assert_eq!(
        store
            .list_accepted_memory_importance("a", &ids)
            .await?
            .len(),
        2
    );
    let global = store.list_accepted_memory_importance("b", &ids).await?;
    assert_eq!(global.len(), 1);
    assert_eq!(global[0].memory_id, ids[0]);
    assert_eq!(
        global[0].importance_signal,
        MemoryImportanceSignal::ExplicitUserEdict
    );
    Ok(())
}

#[tokio::test]
async fn review_fts_count_parity_does_not_hide_missing_and_orphaned_identity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("fts.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let m = store
        .create_memory(MemoryRecord::new_user(
            "signal".into(),
            "signal fact".into(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    store
        .run_due_maintenance_jobs_once(OffsetDateTime::now_utc())
        .await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE memory_fts SET memory_id = 'orphan'")
        .execute(&raw)
        .await?;
    // A healthy v2 index remains usable when only the legacy index is damaged.
    let healthy_v2 = store
        .load_fts_recall_channel(RecallChannelRequest::for_query(review_query("signal")))
        .await?;
    assert_eq!(healthy_v2.degraded_reason, None);
    assert_eq!(healthy_v2.hits[0].identity.0, m.memory_id);
    sqlx::query("UPDATE memory_fts_v2 SET memory_id = 'orphan'")
        .execute(&raw)
        .await?;
    let batch = store
        .load_fts_recall_channel(RecallChannelRequest::for_query(review_query("signal")))
        .await?;
    assert_eq!(
        batch.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(
        reopened
            .run_due_maintenance_jobs_once(OffsetDateTime::now_utc())
            .await?
            > 0
    );
    let batch = reopened
        .load_fts_recall_channel(RecallChannelRequest::for_query(review_query("signal")))
        .await?;
    assert_eq!(batch.degraded_reason, None);
    assert_eq!(batch.hits[0].identity.0, m.memory_id);
    let orphan_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM memory_fts WHERE memory_id = 'orphan'")
            .fetch_one(&raw)
            .await?;
    assert_eq!(orphan_count, 0);
    let v2_orphans: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM memory_fts_v2 WHERE memory_id = 'orphan'")
            .fetch_one(&raw)
            .await?;
    assert_eq!(v2_orphans, 0);
    Ok(())
}

#[tokio::test]
async fn migration_backs_up_legacy_rows_and_preserves_identity() -> Result<()> {
    use sqlx::Row;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("legacy.sqlite");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let c = candidate("a", MemoryScope::Workspace);
    store.persist_memory_deposition_candidate(c.clone()).await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP TABLE IF EXISTS memory_reliability_metadata")
        .execute(&raw)
        .await?;
    let old_key =
        derive_memory_deposition_duplicate_key(&c.scope, c.kind, "none", &c.content_preview);
    sqlx::query("UPDATE memory_deposition_candidates SET duplicate_key=?1")
        .bind(&old_key)
        .execute(&raw)
        .await?;
    let upgraded = SqliteRuntimeStateStore::connect(&url).await?;
    let restored = upgraded
        .list_latest_memory_deposition_candidates("a", 10)
        .await?;
    assert_eq!(restored[0].candidate_id, c.candidate_id);
    assert_eq!(restored[0].duplicate_key, c.duplicate_key);
    let row = sqlx::query(
        "SELECT schema_revision, backup_path FROM memory_reliability_metadata WHERE singleton=1",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(row.get::<i64, _>("schema_revision"), 1);
    let backup = row.get::<String, _>("backup_path");
    let backup_pool =
        sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=ro", backup.replace('\\', "/")))
            .await?;
    let backup_key: String =
        sqlx::query_scalar("SELECT duplicate_key FROM memory_deposition_candidates")
            .fetch_one(&backup_pool)
            .await?;
    assert_eq!(backup_key, old_key);
    Ok(())
}

#[tokio::test]
async fn migration_refuses_collisions_without_changing_rows() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("collision.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let mut a = candidate("a", MemoryScope::User);
    a.duplicate_key = "legacy:a".to_owned();
    let mut b = candidate("b", MemoryScope::User);
    b.duplicate_key = "legacy:b".to_owned();
    store.persist_memory_deposition_candidate(a).await?;
    store.persist_memory_deposition_candidate(b).await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP TABLE IF EXISTS memory_reliability_metadata")
        .execute(&raw)
        .await?;
    assert!(SqliteRuntimeStateStore::connect(&url).await.is_err());
    let keys: Vec<String> = sqlx::query_scalar(
        "SELECT duplicate_key FROM memory_deposition_candidates ORDER BY duplicate_key",
    )
    .fetch_all(&raw)
    .await?;
    assert_eq!(keys, vec!["legacy:a", "legacy:b"]);
    Ok(())
}

#[test]
fn duplicate_keys_respect_scope_namespace_and_full_digest() {
    let a = candidate("a", MemoryScope::Workspace);
    let b = candidate("b", MemoryScope::Workspace);
    assert_ne!(a.duplicate_key, b.duplicate_key);
    assert_eq!(
        candidate("a", MemoryScope::User).duplicate_key,
        candidate("b", MemoryScope::User).duplicate_key
    );
    assert!(a.duplicate_key.starts_with("v2:"));
    assert_eq!(a.duplicate_key.len(), 67);
}

#[tokio::test]
async fn duplicate_submission_preserves_accepted_canonical_record() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let memory = store
        .create_memory(MemoryRecord::new_workspace(
            "a".to_owned(),
            "decision".to_owned(),
            "Use consistent transactions".to_owned(),
            OffsetDateTime::now_utc(),
        ))
        .await?;
    let mut accepted = candidate("a", MemoryScope::Workspace);
    accepted.state = MemoryDepositionState::Accepted;
    accepted.accepted_memory_id = Some(memory.memory_id);
    let stored = store
        .persist_memory_deposition_candidate(accepted.clone())
        .await?;
    let mut duplicate = candidate("a", MemoryScope::Workspace);
    duplicate.state = MemoryDepositionState::Skipped;
    duplicate.skip_reason = Some(MemoryDepositionSkipReason::Duplicate);
    let returned = store.persist_memory_deposition_candidate(duplicate).await?;
    assert_eq!(returned, stored);
    assert_eq!(
        store
            .list_latest_memory_deposition_candidates("a", 10)
            .await?,
        vec![accepted]
    );
    Ok(())
}

#[tokio::test]
async fn atomic_acceptance_rolls_back_and_concurrent_duplicates_have_one_memory() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("atomic.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let first = SqliteRuntimeStateStore::connect(&url).await?;
    let second = SqliteRuntimeStateStore::connect(&url).await?;
    let prepare = || {
        let mut c = candidate("a", MemoryScope::Workspace);
        let m = MemoryRecord::new_workspace(
            "a".to_owned(),
            c.title_preview.clone(),
            c.content_preview.clone(),
            OffsetDateTime::now_utc(),
        );
        c.state = MemoryDepositionState::Accepted;
        c.accepted_memory_id = Some(m.memory_id.clone());
        (c, m)
    };
    let (a, ma) = prepare();
    let mut invalid = ma.clone();
    invalid.title.clear();
    assert!(first
        .admit_memory_deposition(MemoryDepositionAdmission {
            candidate: a,
            accepted_memory: Some(invalid)
        })
        .await
        .is_err());
    assert!(first
        .list_latest_memory_deposition_candidates("a", 10)
        .await?
        .is_empty());
    assert!(first.get_memory(&ma.memory_id).await?.is_none());
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("CREATE TRIGGER fail_link BEFORE UPDATE OF state ON memory_deposition_candidates WHEN NEW.state='accepted' BEGIN SELECT RAISE(ABORT,'synthetic linkage failure'); END")
        .execute(&raw).await?;
    let (c, m) = prepare();
    assert!(first
        .admit_memory_deposition(MemoryDepositionAdmission {
            candidate: c,
            accepted_memory: Some(m.clone())
        })
        .await
        .is_err());
    assert!(first.get_memory(&m.memory_id).await?.is_none());
    assert!(first
        .list_latest_memory_deposition_candidates("a", 10)
        .await?
        .is_empty());
    let indexed: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_fts")
        .fetch_one(&raw)
        .await?;
    assert_eq!(indexed, 0);
    let changes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_changes")
        .fetch_one(&raw)
        .await?;
    assert_eq!(
        changes, 0,
        "failed admission must roll back semantic revisions"
    );
    sqlx::query("DROP TRIGGER fail_link").execute(&raw).await?;
    let (a, ma) = prepare();
    let (b, mb) = prepare();
    let (ra, rb) = tokio::join!(
        first.admit_memory_deposition(MemoryDepositionAdmission {
            candidate: a,
            accepted_memory: Some(ma.clone())
        }),
        second.admit_memory_deposition(MemoryDepositionAdmission {
            candidate: b,
            accepted_memory: Some(mb.clone())
        })
    );
    let ra = ra?;
    let rb = rb?;
    assert_ne!(ra.inserted, rb.inserted);
    assert_eq!(ra.candidate, rb.candidate);
    let count = usize::from(first.get_memory(&ma.memory_id).await?.is_some())
        + usize::from(first.get_memory(&mb.memory_id).await?.is_some());
    assert_eq!(count, 1);
    let revisions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM semantic_memory_row_revisions WHERE partition_key='WORKSPACE:a'",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(
        revisions, 1,
        "only the accepted fact enters the semantic snapshot"
    );
    Ok(())
}

#[tokio::test]
async fn migration_rejects_future_schema_and_legacy_replace() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        directory
            .path()
            .join("fence.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let c = candidate("a", MemoryScope::Workspace);
    store.persist_memory_deposition_candidate(c.clone()).await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    // Simulate the old SQL, which omits the v2 writer column.
    assert!(sqlx::query("INSERT OR REPLACE INTO memory_deposition_candidates (candidate_id,workspace_id,scope,kind,state,source,duplicate_key,title_preview,content_preview,confidence_label,reason,source_event_ids_json,created_at,updated_at) SELECT 'old-writer',workspace_id,scope,kind,'skipped',source,duplicate_key,title_preview,content_preview,confidence_label,reason,source_event_ids_json,created_at,updated_at FROM memory_deposition_candidates")
        .execute(&raw).await.is_err());
    assert_eq!(
        store
            .list_latest_memory_deposition_candidates("a", 10)
            .await?,
        vec![c]
    );
    sqlx::query("UPDATE memory_reliability_metadata SET schema_revision=99")
        .execute(&raw)
        .await?;
    assert!(SqliteRuntimeStateStore::connect(&url).await.is_err());
    Ok(())
}

#[tokio::test]
async fn recall_count_respects_global_workspace_and_session_scopes() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let a = SessionId(uuid::Uuid::from_u128(1));
    let b = SessionId(uuid::Uuid::from_u128(2));
    for id in [a.clone(), b.clone()] {
        zen_agent_ports::SessionStorePort::create_session(
            &store,
            SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: id,
                workspace_id: "a".into(),
                authorization_root: std::env::temp_dir(),
                working_directory: std::env::temp_dir(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            },
        )
        .await?;
    }
    for record in [
        MemoryRecord::new_user("user".into(), "fact".into(), now),
        MemoryRecord::new_workspace("a".into(), "workspace".into(), "fact".into(), now),
        MemoryRecord::new_workspace("b".into(), "other".into(), "fact".into(), now),
        MemoryRecord::new_session(
            "a".into(),
            a.clone(),
            None,
            "session".into(),
            "fact".into(),
            now,
        ),
        MemoryRecord::new_session(
            "a".into(),
            b,
            None,
            "other-session".into(),
            "fact".into(),
            now,
        ),
    ] {
        store.create_memory(record).await?;
    }
    let mut query = MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "a".into(),
        session_id: Some(a),
        scopes: vec![
            MemoryScope::User,
            MemoryScope::Workspace,
            MemoryScope::Session,
        ],
        prompt: "unrelated".into(),
        limit: 8,
        char_budget: 4096,
        min_score: Some(1),
        now,
    };
    assert_eq!(store.count_memories_for_recall(&query).await?, 3);
    query.session_id = None;
    assert_eq!(store.count_memories_for_recall(&query).await?, 2);
    query.scopes = vec![MemoryScope::Session];
    assert_eq!(store.count_memories_for_recall(&query).await?, 0);
    query.workspace_id = "b".into();
    query.scopes = vec![MemoryScope::User, MemoryScope::Workspace];
    assert_eq!(store.count_memories_for_recall(&query).await?, 2);
    Ok(())
}
