use super::*;

struct DiskFixture {
    _dir: tempfile::TempDir,
    url: String,
    store: SqliteRuntimeStateStore,
    raw: sqlx::SqlitePool,
    owner: RetrievalOwner,
}
async fn disk() -> Result<DiskFixture> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("feedback.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let scope = owner("workspace_a");
    store
        .record_use(&event(
            &scope,
            "search_a",
            KnowledgeUseKind::SearchCompleted,
        ))
        .await?;
    store
        .record_use(&event(&scope, "search_a", KnowledgeUseKind::FetchSucceeded))
        .await?;
    Ok(DiskFixture {
        _dir: dir,
        url,
        store,
        raw,
        owner: scope,
    })
}
async fn rows(raw: &sqlx::SqlitePool) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT row_count FROM knowledge_feedback_retention WHERE scope=''")
            .fetch_one(raw)
            .await?,
    )
}

#[tokio::test]
async fn concurrent_explicit_retries_return_one_receipt_and_one_sample() -> Result<()> {
    let f = disk().await?;
    let input = feedback("search_a", KnowledgeFeedbackLabel::Useful);
    let mut work = Vec::new();
    for _ in 0..12 {
        let store = f.store.clone();
        let owner = f.owner.clone();
        let input = input.clone();
        work.push(tokio::spawn(async move {
            store
                .record_feedback(&owner, KnowledgeFeedbackOrigin::UserFeedback, &input)
                .await
        }));
    }
    let mut receipts = Vec::new();
    for task in work {
        receipts.push(task.await??);
    }
    assert!(receipts.iter().all(|r| r == &receipts[0]));
    assert_eq!(report(&f.store, "workspace_a").await?.user_useful, 1);
    Ok(())
}

#[tokio::test]
async fn report_is_scoped_top_twenty_versioned_groups_and_bounded_json() -> Result<()> {
    let (store, scope) = prepared().await?;
    for n in 0..25 {
        let mut fetched = event(&scope, "search_a", KnowledgeUseKind::FetchSucceeded);
        fetched.source_id = Some(format!("source_{n:02}"));
        fetched.tool_call_id = format!("fetch_{n}");
        store.record_use(&fetched).await?;
    }
    let mut input = feedback("search_a", KnowledgeFeedbackLabel::Useful);
    input.source_id = Some("source_24".into());
    store
        .record_feedback(&scope, KnowledgeFeedbackOrigin::UserFeedback, &input)
        .await?;
    let r = report(&store, "workspace_a").await?;
    assert_eq!(r.sources.len(), 20);
    assert!(r.sources_truncated);
    assert_eq!(r.sources[0].source_id, "source_24");
    assert_eq!(r.sources[1].source_id, "source_00");
    assert!(serde_json::to_vec(&r)?.len() <= 16 * 1024);
    let other = report(&store, "workspace_b").await?;
    assert_eq!(other.sample_count, 0);
    assert!(other.sources.is_empty());
    for days in [0, 31] {
        assert!(store
            .usage(&KnowledgeUsageQuery {
                workspace_id: "workspace_a".into(),
                days
            })
            .await
            .is_err());
    }
    Ok(())
}

#[tokio::test]
async fn explicit_full_disk_fault_is_error_and_rolls_back_while_diagnostics_record_drop(
) -> Result<()> {
    let f = disk().await?;
    let before = rows(&f.raw).await?;
    sqlx::query("CREATE TRIGGER fixture_feedback_disk_full BEFORE INSERT ON knowledge_feedback BEGIN SELECT RAISE(ABORT,'database or disk is full private diagnostic'); END").execute(&f.raw).await?;
    let error = f
        .store
        .record_feedback(
            &f.owner,
            KnowledgeFeedbackOrigin::UserFeedback,
            &feedback("search_a", KnowledgeFeedbackLabel::Useful),
        )
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "knowledge.feedback_store_unavailable");
    assert_eq!(rows(&f.raw).await?, before);
    sqlx::query("CREATE TRIGGER fixture_use_disk_full BEFORE INSERT ON knowledge_use_events BEGIN SELECT RAISE(ABORT,'database or disk is full private diagnostic'); END").execute(&f.raw).await?;
    assert!(f
        .store
        .record_use(&event(
            &f.owner,
            "search_a",
            KnowledgeUseKind::ConsumedByModel
        ))
        .await
        .is_err());
    assert_eq!(report(&f.store, "workspace_a").await?.dropped_count, 1);
    assert_eq!(report(&f.store, "workspace_b").await?.dropped_count, 0);
    assert_eq!(rows(&f.raw).await?, before);
    Ok(())
}

#[tokio::test]
async fn interrupted_prune_rolls_back_then_resumes_at_most_500_total_rows() -> Result<()> {
    let f = disk().await?;
    let now = OffsetDateTime::now_utc();
    sqlx::query("WITH RECURSIVE n(x) AS(SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<600) INSERT INTO knowledge_feedback(feedback_id,idempotency_key,fingerprint,search_id,request_id,origin,label,recorded_at,expires_at) SELECT 'feedback_'||x,'key_'||x,'fingerprint','search_a','request_'||x,'UserFeedback','useful',?1,?2 FROM n")
        .bind((now-time::Duration::days(31)).unix_timestamp()).bind((now-time::Duration::days(1)).unix_timestamp()).execute(&f.raw).await?;
    let before = rows(&f.raw).await?;
    sqlx::query("CREATE TRIGGER fixture_prune_fault BEFORE DELETE ON knowledge_feedback WHEN OLD.feedback_id='feedback_2' BEGIN SELECT RAISE(ABORT,'private interruption'); END").execute(&f.raw).await?;
    assert!(f.store.prune(now, 500).await.is_err());
    assert_eq!(rows(&f.raw).await?, before);
    sqlx::query("DROP TRIGGER fixture_prune_fault")
        .execute(&f.raw)
        .await?;
    assert_eq!(f.store.prune(now, 500).await?, 500);
    assert_eq!(rows(&f.raw).await?, before - 500);
    assert_eq!(f.store.prune(now, 500).await?, 100);
    assert_eq!(report(&f.store, "workspace_a").await?.user_useful, 0);
    for limit in [0, 501] {
        assert!(f.store.prune(now, limit).await.is_err());
    }
    Ok(())
}

#[tokio::test]
async fn actual_profile_capacity_rejects_diagnostics_counts_drops_and_preserves_explicit_error(
) -> Result<()> {
    let f = disk().await?;
    let before = rows(&f.raw).await?;
    // Real rows, not a forged capacity counter. Keep all live so pruning cannot
    // evict old user labels merely to make new diagnostic writes succeed.
    let fill = 100000 - before;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    sqlx::query("WITH RECURSIVE n(x) AS(SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<?1) INSERT INTO knowledge_feedback(feedback_id,idempotency_key,fingerprint,search_id,request_id,origin,label,recorded_at,expires_at) SELECT 'feedback_'||x,'key_'||x,'fingerprint','search_a','request_'||x,'UserFeedback','useful',?2,?3 FROM n")
        .bind(fill).bind(now).bind(now+86400*30).execute(&f.raw).await?;
    assert_eq!(rows(&f.raw).await?, 100000);
    let actual:i64=sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM knowledge_search_runs)+(SELECT COUNT(*) FROM knowledge_source_bindings)+(SELECT COUNT(*) FROM knowledge_use_events)+(SELECT COUNT(*) FROM knowledge_feedback)+(SELECT COUNT(*) FROM knowledge_feedback_retention WHERE scope<>'')").fetch_one(&f.raw).await?;
    assert_eq!(actual, 100000);
    let input = feedback("search_a", KnowledgeFeedbackLabel::Useful);
    assert_eq!(
        f.store
            .record_feedback(&f.owner, KnowledgeFeedbackOrigin::UserFeedback, &input)
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_capacity_exceeded"
    );
    assert_eq!(
        f.store
            .record_use(&event(
                &f.owner,
                "search_a",
                KnowledgeUseKind::ConsumedByModel
            ))
            .await
            .unwrap_err()
            .to_string(),
        "knowledge.feedback_capacity_exceeded"
    );
    assert_eq!(report(&f.store, "workspace_a").await?.dropped_count, 1);
    // Existing diagnostic retries still succeed at full capacity.
    let profile_drops: i64 =
        sqlx::query_scalar("SELECT dropped_count FROM knowledge_feedback_retention WHERE scope=''")
            .fetch_one(&f.raw)
            .await?;
    assert_eq!(
        profile_drops, 1,
        "profile fallback must count drops independently of workspace counter allocation"
    );
    let unseen = owner("workspace_unseen");
    assert!(f
        .store
        .record_use(&event(
            &unseen,
            "search_unseen",
            KnowledgeUseKind::SearchCompleted
        ))
        .await
        .is_err());
    let profile_drops: i64 =
        sqlx::query_scalar("SELECT dropped_count FROM knowledge_feedback_retention WHERE scope=''")
            .fetch_one(&f.raw)
            .await?;
    assert_eq!(profile_drops, 2);
    assert!(
        !report(&f.store, "workspace_unseen")
            .await?
            .dropped_count_complete
    );
    assert_eq!(report(&f.store, "workspace_unseen").await?.dropped_count, 0);
    f.store
        .record_use(&event(
            &f.owner,
            "search_a",
            KnowledgeUseKind::FetchSucceeded,
        ))
        .await?;
    // Expired data is reclaimed first, independently of a later admission.
    sqlx::query("UPDATE knowledge_feedback SET expires_at=? WHERE feedback_id='feedback_1'")
        .bind(now - 1)
        .execute(&f.raw)
        .await?;
    let receipt = f
        .store
        .record_feedback(&f.owner, KnowledgeFeedbackOrigin::UserFeedback, &input)
        .await?;
    assert!(receipt.stored);
    assert_eq!(rows(&f.raw).await?, 100000);
    assert_eq!(
        f.store
            .record_feedback(&f.owner, KnowledgeFeedbackOrigin::UserFeedback, &input)
            .await?,
        receipt
    );
    Ok(())
}

#[tokio::test]
async fn ttl_bounds_reopen_and_shorter_retention_apply_to_existing_records() -> Result<()> {
    let f = disk().await?;
    let input = feedback("search_a", KnowledgeFeedbackLabel::Useful);
    f.store
        .record_feedback(&f.owner, KnowledgeFeedbackOrigin::UserFeedback, &input)
        .await?;
    for days in [0, 31] {
        assert!(f.store.set_retention_days(days).await.is_err());
    }
    f.store.set_retention_days(1).await?;
    let old = (OffsetDateTime::now_utc() - time::Duration::days(2)).unix_timestamp();
    sqlx::query("UPDATE knowledge_feedback SET recorded_at=?")
        .bind(old)
        .execute(&f.raw)
        .await?;
    assert_eq!(f.store.prune(OffsetDateTime::now_utc(), 500).await?, 1);
    let reopened = SqliteRuntimeStateStore::connect(&f.url).await?;
    assert_eq!(report(&reopened, "workspace_a").await?.searches, 1);
    assert_eq!(report(&reopened, "workspace_a").await?.user_useful, 0);
    Ok(())
}

#[tokio::test]
async fn raw_queries_notes_and_absolute_paths_are_rejected_before_storage() -> Result<()> {
    let (store, scope) = prepared().await?;
    let before = report(&store, "workspace_a").await?.sample_count;
    let mut invalid = event(&scope, "search_a", KnowledgeUseKind::FetchFailed);
    invalid.reason_code = Some("query text private human note".into());
    assert!(store.record_use(&invalid).await.is_err());
    invalid.reason_code = Some("knowledge.fetch_failed".into());
    invalid.source_id = Some("E:/private/document.txt".into());
    assert!(store.record_use(&invalid).await.is_err());
    for field in ["origin", "workspace_id", "note", "query", "body"] {
        let mut input = serde_json::to_value(feedback("search_a", KnowledgeFeedbackLabel::Useful))?;
        input[field] = serde_json::json!("private");
        assert!(serde_json::from_value::<KnowledgeFeedbackInput>(input).is_err());
    }
    assert_eq!(report(&store, "workspace_a").await?.sample_count, before);
    Ok(())
}
