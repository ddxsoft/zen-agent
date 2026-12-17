use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{MemoryFtsMaintenancePort, MemoryStorePort};

fn request(text: &str) -> RecallChannelRequest {
    RecallChannelRequest::for_query(MemoryRecallQuery {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        workspace_id: "eval".into(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: text.into(),
        limit: 5,
        char_budget: 4096,
        min_score: Some(1),
        now: OffsetDateTime::UNIX_EPOCH,
    })
}

#[tokio::test]
async fn cjk_fts_matches_inside_sentences_and_rejects_spaced_phrase() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        temp.path().join("state.sqlite").display()
    ))
    .await?;
    let good = MemoryRecord::new_workspace(
        "eval".into(),
        "说明".into(),
        "本地知识库支持检索".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    let bad = MemoryRecord::new_workspace(
        "eval".into(),
        "说明".into(),
        "本地知 识 库说明".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    store.create_memory(good.clone()).await?;
    store.create_memory(bad.clone()).await?;
    let batch = store.load_fts_recall_channel(request("知识库")).await?;
    assert!(batch.hits.iter().any(|h| h.identity.0 == good.memory_id));
    assert!(!batch.hits.iter().any(|h| h.identity.0 == bad.memory_id));
    assert!(!store
        .load_fts_recall_channel(request("库"))
        .await?
        .hits
        .is_empty());
    assert_eq!(
        store
            .recall_memories_for_context(request("知识库").query)
            .await?[0]
            .record
            .memory_id,
        good.memory_id
    );
    Ok(())
}

#[tokio::test]
async fn v2_backfill_is_paged_restart_safe_with_keyword_fallback() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    for _ in 0..3 {
        store
            .create_memory(MemoryRecord::new_workspace(
                "eval".into(),
                "signal".into(),
                "本地知识库 signal".into(),
                OffsetDateTime::UNIX_EPOCH,
            ))
            .await?;
    }
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&pool)
        .await?;
    assert!(!store.memory_fts_is_ready().await?);
    let batch = store.load_fts_recall_channel(request("signal")).await?;
    assert!(batch.hits.is_empty());
    assert_eq!(
        batch.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );
    let fallback = store
        .recall_memories_for_context_with_diagnostics(request("signal").query)
        .await?;
    assert_eq!(
        fallback.diagnostics.adapter_path,
        MemoryRecallAdapterPath::KeywordFallback
    );
    assert_eq!(
        fallback.diagnostics.degraded_reason,
        Some(MemoryRecallDegradedReason::FtsUnavailable)
    );
    assert_eq!(fallback.results.len(), 3);
    let first = store.backfill_memory_fts(1).await?;
    assert_eq!(first.inserted_count, 1);
    assert!(!first.ready);
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(!reopened.memory_fts_is_ready().await?);
    assert!(!reopened.backfill_memory_fts(1).await?.ready);
    assert!(reopened.backfill_memory_fts(1).await?.ready);
    assert!(reopened.memory_fts_is_ready().await?);
    assert_eq!(reopened.backfill_memory_fts(1).await?.inserted_count, 0);
    assert_eq!(
        reopened
            .load_fts_recall_channel(request("知识库"))
            .await?
            .hits
            .len(),
        3
    );
    sqlx::query("DELETE FROM memory_fts_v2_metadata")
        .execute(&pool)
        .await?;
    assert!(!reopened.memory_fts_is_ready().await?);
    drop(reopened);
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(
        !reopened.memory_fts_is_ready().await?,
        "reopen cannot certify indexed rows whose revision is missing"
    );
    let recovered = reopened.backfill_memory_fts(128).await?;
    assert!(recovered.ready);
    assert_eq!(recovered.inserted_count, 3);
    sqlx::query("DROP TABLE memory_fts_v2")
        .execute(&pool)
        .await?;
    let batch = reopened.load_fts_recall_channel(request("signal")).await?;
    assert!(batch.hits.is_empty());
    assert_eq!(
        batch.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );
    assert_eq!(
        reopened
            .load_keyword_recall_channel(request("signal"))
            .await?
            .hits
            .len(),
        3
    );
    assert_eq!(
        reopened
            .recall_memories_for_context(request("signal").query)
            .await?
            .len(),
        3
    );
    Ok(())
}

#[tokio::test]
async fn keyword_whole_word_and_fullwidth_normalization_agree() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        temp.path().join("state.sqlite").display()
    ))
    .await?;
    let good = MemoryRecord::new_workspace(
        "eval".into(),
        "ＲＵＳＴ".into(),
        "source_digest 约定".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    let bad = MemoryRecord::new_workspace(
        "eval".into(),
        "trust".into(),
        "source_digests 约定".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    store.create_memory(good.clone()).await?;
    store.create_memory(bad.clone()).await?;
    for query in ["rust", "source_digest"] {
        let batch = store.load_keyword_recall_channel(request(query)).await?;
        assert!(batch.hits.iter().any(|h| h.identity.0 == good.memory_id));
        assert!(!batch.hits.iter().any(|h| h.identity.0 == bad.memory_id));
    }
    let status = store.backfill_memory_fts(1).await?;
    assert!(status.ready);
    Ok(())
}

#[tokio::test]
async fn fts_readiness_check_shares_the_two_second_io_budget() -> Result<()> {
    use std::time::Duration;
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let mut lock = pool.acquire().await?;
    sqlx::query("BEGIN EXCLUSIVE").execute(&mut *lock).await?;
    let writer_store = store.clone();
    let writer = tokio::spawn(async move {
        writer_store
            .create_memory(MemoryRecord::new_workspace(
                "eval".into(),
                "signal".into(),
                "signal".into(),
                OffsetDateTime::UNIX_EPOCH,
            ))
            .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let bounded = tokio::time::timeout(
        Duration::from_secs(3),
        store.load_fts_recall_channel(request("signal")),
    )
    .await;
    sqlx::query("ROLLBACK").execute(&mut *lock).await?;
    writer.await??;
    assert!(bounded.is_ok(), "readiness escaped the adapter deadline");
    assert!(bounded.unwrap().is_err());
    Ok(())
}

#[tokio::test]
async fn v2_projection_tracks_edits_invalidates_raw_updates_and_hides_other_workspaces(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("state.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let mut good = MemoryRecord::new_workspace(
        "eval".into(),
        "original".into(),
        "old signal".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    let foreign = MemoryRecord::new_workspace(
        "other".into(),
        "signal".into(),
        "foreign".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    store.create_memory(good.clone()).await?;
    store.create_memory(foreign).await?;
    good.content = "new replacement".into();
    store.update_memory(good.clone()).await?;
    assert!(store
        .load_fts_recall_channel(request("signal"))
        .await?
        .hits
        .is_empty());
    assert_eq!(
        store
            .load_fts_recall_channel(request("replacement"))
            .await?
            .hits
            .len(),
        1
    );
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE memories SET content='edited' WHERE memory_id=?1")
        .bind(good.memory_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(!store.memory_fts_is_ready().await?);
    assert!(store.backfill_memory_fts(128).await?.ready);
    assert_eq!(
        store
            .load_fts_recall_channel(request("edited"))
            .await?
            .hits
            .len(),
        1
    );
    sqlx::query("DELETE FROM memories WHERE memory_id=?1")
        .bind(good.memory_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(store
        .load_fts_recall_channel(request("edited"))
        .await?
        .hits
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn fts_external_invalidation_prototype_covers_data_version_pool_swap_interleaving_reopen_and_rollback(
) -> Result<()> {
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("proto.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let mem = MemoryRecord::new_workspace(
        "eval".into(),
        "proto_title".into(),
        "proto_needle body".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    store.create_memory(mem.clone()).await?;

    // Open two independent single-connection pools to test physical connection stamp + PRAGMA data_version.
    let opts = SqliteConnectOptions::from_str(&url)?;
    let reader_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts.clone())
        .await?;
    let ext_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts.clone())
        .await?;

    // 1. Fresh physical connection starts with temp.user_version == 0; stamping persists on same conn.
    let mut tx1 = reader_pool.begin().await?;
    let _rev: i64 =
        sqlx::query_scalar("SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton=1")
            .fetch_one(&mut *tx1)
            .await?;
    let initial_stamp: i64 = sqlx::query_scalar("PRAGMA temp.user_version")
        .fetch_one(&mut *tx1)
        .await?;
    assert_eq!(initial_stamp, 0);
    sqlx::query("PRAGMA temp.user_version = 4242")
        .execute(&mut *tx1)
        .await?;
    let dv1: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut *tx1)
        .await?;
    tx1.commit().await?;

    // 2. Repeated read on same connection preserves stamp and data_version.
    let mut tx2 = reader_pool.begin().await?;
    let _rev: i64 =
        sqlx::query_scalar("SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton=1")
            .fetch_one(&mut *tx2)
            .await?;
    let stamp2: i64 = sqlx::query_scalar("PRAGMA temp.user_version")
        .fetch_one(&mut *tx2)
        .await?;
    let dv2: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut *tx2)
        .await?;
    assert_eq!(stamp2, 4242);
    assert_eq!(dv2, dv1);

    // 3. Interleaved external commit while tx2 holds its WAL read snapshot:
    //    tx2 still sees consistent pre-commit snapshot (unchanged data_version & intact FTS row),
    //    while the NEXT transaction (tx3) immediately sees incremented data_version.
    sqlx::query("DELETE FROM memory_fts_v2")
        .execute(&ext_pool)
        .await?;
    let dv2_during: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut *tx2)
        .await?;
    let count_in_tx2: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_fts_v2")
        .fetch_one(&mut *tx2)
        .await?;
    assert_eq!(dv2_during, dv1);
    assert_eq!(count_in_tx2, 1);
    tx2.commit().await?;

    let mut tx3 = reader_pool.begin().await?;
    let _rev: i64 =
        sqlx::query_scalar("SELECT lexical_revision FROM memory_fts_v2_metadata WHERE singleton=1")
            .fetch_one(&mut *tx3)
            .await?;
    let dv3: i64 = sqlx::query_scalar("PRAGMA data_version")
        .fetch_one(&mut *tx3)
        .await?;
    let count_in_tx3: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_fts_v2")
        .fetch_one(&mut *tx3)
        .await?;
    assert_ne!(
        dv3, dv1,
        "external FTS write with unchanged metadata must bump PRAGMA data_version"
    );
    assert_eq!(count_in_tx3, 0);
    tx3.commit().await?;

    // 4. Rolled-back external transaction does NOT publish invalidation or mutate FTS.
    let mut rb_tx = ext_pool.begin().await?;
    sqlx::query("INSERT INTO memory_fts_v2(memory_id,title,content) VALUES('orphan','x','y')")
        .execute(&mut *rb_tx)
        .await?;
    rb_tx.rollback().await?;
    let count_after_rb: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM memory_fts_v2")
        .fetch_one(&reader_pool)
        .await?;
    assert_eq!(count_after_rb, 0);

    // 5. Swapped / reopened physical connection starts with temp.user_version == 0 (never matches 4242).
    let swapped_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await?;
    let swapped_stamp: i64 = sqlx::query_scalar("PRAGMA temp.user_version")
        .fetch_one(&swapped_pool)
        .await?;
    assert_eq!(swapped_stamp, 0);
    assert_ne!(swapped_stamp, stamp2);
    Ok(())
}

#[tokio::test]
async fn external_fts_corruption_with_unchanged_metadata_triggers_invalidation_and_safe_fallback(
) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("corrupt.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let m1 = MemoryRecord::new_workspace(
        "eval".into(),
        "alpha_doc".into(),
        "alpha_unique_token content".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    let m2 = MemoryRecord::new_workspace(
        "eval".into(),
        "beta_doc".into(),
        "beta_unique_token content".into(),
        OffsetDateTime::UNIX_EPOCH,
    );
    store.create_memory(m1.clone()).await?;
    store.create_memory(m2.clone()).await?;

    // Warm trusted generation on v2.
    assert!(store.memory_fts_is_ready().await?);
    assert_eq!(
        store
            .load_fts_recall_channel(request("alpha_unique_token"))
            .await?
            .hits
            .len(),
        1
    );

    let ext = sqlx::SqlitePool::connect(&url).await?;

    // Case A: External connection deletes m1 from memory_fts_v2 (metadata untouched).
    sqlx::query("DELETE FROM memory_fts_v2 WHERE memory_id = ?1")
        .bind(m1.memory_id.0.to_string())
        .execute(&ext)
        .await?;
    assert!(!store.memory_fts_is_ready().await?);
    let batch_a = store
        .load_fts_recall_channel(request("alpha_unique_token"))
        .await?;
    assert_eq!(
        batch_a.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );
    assert!(batch_a.hits.is_empty());

    // Repair via backfill.
    assert!(store.backfill_memory_fts(128).await?.ready);
    assert!(store.memory_fts_is_ready().await?);

    // Case B: External connection inserts an orphan row into memory_fts_v2 (metadata untouched).
    sqlx::query("INSERT INTO memory_fts_v2(memory_id,title,content) VALUES('orphan-id','o','o')")
        .execute(&ext)
        .await?;
    assert!(!store.memory_fts_is_ready().await?);
    assert!(store.backfill_memory_fts(128).await?.ready);
    assert!(store.memory_fts_is_ready().await?);

    // Case C: External connection deletes m1 AND duplicates m2 in memory_fts_v2
    //         so COUNT(*) == total (2 == 2) AND metadata untouched!
    sqlx::query("DELETE FROM memory_fts_v2 WHERE memory_id = ?1")
        .bind(m1.memory_id.0.to_string())
        .execute(&ext)
        .await?;
    sqlx::query(
        "INSERT INTO memory_fts_v2(memory_id,title,content) VALUES(?1,'beta_doc','beta_unique_token')",
    )
    .bind(m2.memory_id.0.to_string())
    .execute(&ext)
    .await?;
    assert!(!store.memory_fts_is_ready().await?);
    let batch_c = store
        .load_fts_recall_channel(request("alpha_unique_token"))
        .await?;
    assert!(batch_c.hits.is_empty());
    assert_eq!(
        batch_c.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );
    let fallback_results = store
        .recall_memories_for_context(request("alpha_unique_token").query)
        .await?;
    assert_eq!(fallback_results.len(), 1);
    assert_eq!(fallback_results[0].record.memory_id, m1.memory_id);

    // Reopening store on corrupted DB starts unverified and still detects corruption.
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    assert!(!reopened.memory_fts_is_ready().await?);
    let batch_reopened = reopened
        .load_fts_recall_channel(request("alpha_unique_token"))
        .await?;
    assert_eq!(
        batch_reopened.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );

    // Repair via backfill restores v2 ready.
    assert!(reopened.backfill_memory_fts(128).await?.ready);
    assert!(reopened.memory_fts_is_ready().await?);
    let repaired = reopened
        .load_fts_recall_channel(request("alpha_unique_token"))
        .await?;
    assert_eq!(repaired.hits.len(), 1);
    assert_eq!(repaired.hits[0].identity.0, m1.memory_id);
    Ok(())
}

#[tokio::test]
async fn controlled_update_restores_lexical_v2_after_a_cached_negative() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("repair.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let memory = store
        .create_memory(MemoryRecord::new_workspace(
            "eval".into(),
            "本地知识库".into(),
            "支持检索".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    assert!(store.memory_fts_is_ready().await?);

    let external = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DELETE FROM memory_fts_v2 WHERE memory_id = ?1")
        .bind(memory.memory_id.0.to_string())
        .execute(&external)
        .await?;
    assert!(!store.memory_fts_is_ready().await?);

    let mut updated = memory.clone();
    updated.content = "支持全文检索".into();
    store.update_memory(updated).await?;
    let batch = store.load_fts_recall_channel(request("知识库")).await?;
    assert_eq!(
        batch.hits.len(),
        1,
        "the same connection must see the repair"
    );
    assert_eq!(batch.hits[0].identity.0, memory.memory_id);
    assert!(store.memory_fts_is_ready().await?);
    external.close().await;
    Ok(())
}

#[tokio::test]
async fn backfill_rebuilds_an_unsupported_v2_revision_before_reporting_ready() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("schema.sqlite").display());
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store
        .create_memory(MemoryRecord::new_workspace(
            "eval".into(),
            "needle".into(),
            "body".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    store
        .create_memory(MemoryRecord::new_workspace(
            "eval".into(),
            "another needle".into(),
            "body".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let external = sqlx::SqlitePool::connect(&url).await?;
    sqlx::raw_sql(
        "UPDATE memory_fts_v2_metadata SET lexical_revision = 99;
         UPDATE memory_fts_v2 SET title = 'obsolete';",
    )
    .execute(&external)
    .await?;
    let batch = store.load_fts_recall_channel(request("needle")).await?;
    assert_eq!(
        batch.degraded_reason,
        Some(RecallChannelDegradedReason::FtsIndexNotReady)
    );
    assert!(batch.hits.is_empty());
    let first = store.backfill_memory_fts(1).await?;
    assert_eq!(first.total_memory_count, 2);
    assert_eq!(first.covered_memory_count, 1);
    assert_eq!(first.inserted_count, 1);
    assert!(!first.ready);
    let second = store.backfill_memory_fts(1).await?;
    assert_eq!(second.inserted_count, 1);
    assert!(second.ready);
    assert_eq!(
        store
            .load_fts_recall_channel(request("needle"))
            .await?
            .hits
            .len(),
        2
    );
    external.close().await;
    Ok(())
}

#[tokio::test]
async fn working_memory_sql_prefix_matches_rust_with_nul_and_unicode() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    for title in ["知识\0库一", "知识\0集二", "知识库三", "知识ASCII", ""] {
        store
            .create_memory(MemoryRecord::new_user(
                title.into(),
                "body".into(),
                OffsetDateTime::UNIX_EPOCH,
            ))
            .await?;
    }
    let all = store.list_memories_for_context("eval", None).await?;
    for prefix in ["知识\0库", "知识\0", "知识", ""] {
        let expected: Vec<_> = all
            .iter()
            .filter(|record| record.title.starts_with(prefix))
            .map(|record| &record.memory_id)
            .collect();
        let actual = store
            .list_user_memories_by_title_prefix("eval", None, prefix)
            .await?;
        assert_eq!(
            actual
                .iter()
                .map(|record| &record.memory_id)
                .collect::<Vec<_>>(),
            expected,
            "prefix {prefix:?}",
        );
    }
    Ok(())
}

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len().saturating_sub(1)) as f64 * p).round() as usize;
    samples[idx.min(samples.len().saturating_sub(1))]
}

async fn seed_memories_bulk(url: &str, count: usize) -> Result<()> {
    let pool = sqlx::SqlitePool::connect(url).await?;
    let mut tx = pool.begin().await?;
    let owner = zen_agent_domain::UserId::local_single_user().0.to_string();
    let ts = "2026-01-01T00:00:00Z";
    for i in 0..count {
        let id = uuid::Uuid::new_v4().to_string();
        let title = if i == count / 2 {
            "target_alpha_needle".to_string()
        } else {
            format!("doc_title_{i}")
        };
        let content = if i == count / 2 {
            "target_alpha_needle canonical benchmark memory record".to_string()
        } else {
            format!("background filler memory content number {i} for lexical scan benchmark")
        };
        sqlx::query(
            "INSERT INTO memories(memory_id,workspace_id,scope,session_id,source_task_id,title,content,created_at,updated_at,owner_id) VALUES(?1,'eval','WORKSPACE',NULL,NULL,?2,?3,?4,?4,?5)",
        )
        .bind(&id)
        .bind(&title)
        .bind(&content)
        .bind(ts)
        .bind(&owner)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO memory_fts_v2(memory_id,title,content) VALUES(?1,?2,?3)")
            .bind(&id)
            .bind(retrieval_terms(&title).join(" "))
            .bind(retrieval_terms(&content).join(" "))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    pool.close().await;
    Ok(())
}

#[tokio::test]
async fn trusted_generation_recall_eliminates_per_recall_full_table_scans_on_1k_and_10k_datasets(
) -> Result<()> {
    for count in [1_000usize, 10_000usize] {
        let temp = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            temp.path().join(format!("bench_{count}.sqlite")).display()
        );
        // Initialize schema, then bulk seed via external connection, then reopen cleanly.
        let init = SqliteRuntimeStateStore::connect(&url).await?;
        drop(init);
        seed_memories_bulk(&url, count).await?;

        let store = SqliteRuntimeStateStore::connect(&url).await?;
        store.reset_fts_readiness_counters();

        // Scenario 1: 20 repeated stable lexical recalls.
        let mut stable_ms = Vec::with_capacity(20);
        for _ in 0..20 {
            let started = std::time::Instant::now();
            let batch = store
                .load_fts_recall_channel(request("target_alpha_needle"))
                .await?;
            stable_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(batch.hits.len(), 1);
        }
        let stable_counters = store.fts_readiness_counters();
        let stable_p50 = percentile_ms(&mut stable_ms, 0.50);
        let stable_p95 = percentile_ms(&mut stable_ms, 0.95);

        // Scenario 2: 5 controlled writes followed by recalls.
        store.reset_fts_readiness_counters();
        let mut write_read_ms = Vec::with_capacity(5);
        for i in 0..5 {
            let started = std::time::Instant::now();
            store
                .create_memory(MemoryRecord::new_workspace(
                    "eval".into(),
                    format!("controlled_write_{i}"),
                    format!("controlled_token_{i} body"),
                    OffsetDateTime::UNIX_EPOCH,
                ))
                .await?;
            let batch = store
                .load_fts_recall_channel(request(&format!("controlled_token_{i}")))
                .await?;
            write_read_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(batch.hits.len(), 1);
        }
        let controlled_counters = store.fts_readiness_counters();
        let write_read_p50 = percentile_ms(&mut write_read_ms, 0.50);
        let write_read_p95 = percentile_ms(&mut write_read_ms, 0.95);

        // Scenario 3: External write invalidation triggers cold full re-verification.
        store.reset_fts_readiness_counters();
        let ext = sqlx::SqlitePool::connect(&url).await?;
        sqlx::query(
            "INSERT INTO memory_fts_v2(memory_id,title,content) VALUES('ext-orphan','orphan','orphan')",
        )
        .execute(&ext)
        .await?;
        let started = std::time::Instant::now();
        let degraded = store
            .load_fts_recall_channel(request("target_alpha_needle"))
            .await?;
        let external_ms = started.elapsed().as_secs_f64() * 1000.0;
        let ext_counters = store.fts_readiness_counters();
        assert!(degraded.hits.is_empty());
        assert_eq!(
            degraded.degraded_reason,
            Some(RecallChannelDegradedReason::FtsIndexNotReady)
        );
        ext.close().await;

        eprintln!(
            "[M3-T2.1 BENCH n={count}] stable20: full_v2={} fast_v2={} p50={:.3}ms p95={:.3}ms | controlled5: full_v2={} fast_v2={} p50={:.3}ms p95={:.3}ms | ext_inval: inval={} full_v2={} latency={:.3}ms",
            stable_counters.full_v2_scans,
            stable_counters.fast_v2_hits,
            stable_p50,
            stable_p95,
            controlled_counters.full_v2_scans,
            controlled_counters.fast_v2_hits,
            write_read_p50,
            write_read_p95,
            ext_counters.external_invalidations,
            ext_counters.full_v2_scans,
            external_ms
        );

        assert!(
            stable_counters.full_v2_scans <= 1,
            "expected at most 1 cold full v2 readiness scan across 20 stable recalls (n={count}), got {}",
            stable_counters.full_v2_scans
        );
        assert!(
            stable_counters.fast_v2_hits >= 19,
            "expected >= 19 fast-path v2 hits across 20 stable recalls (n={count}), got {}",
            stable_counters.fast_v2_hits
        );
        assert_eq!(
            controlled_counters.full_v2_scans, 0,
            "controlled writes inside verified generation must not trigger full v2 readiness scans (n={count})"
        );
        assert!(
            ext_counters.external_invalidations >= 1 && ext_counters.full_v2_scans >= 1,
            "external FTS write must invalidate cache and run cold full verification (n={count})"
        );
    }
    Ok(())
}
