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
async fn old_database_v2_backfill_is_paged_restart_safe_and_optional() -> Result<()> {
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
    assert_eq!(store.memory_lexical_revision().await?, 1);
    assert_eq!(
        store
            .load_fts_recall_channel(request("signal"))
            .await?
            .hits
            .len(),
        3
    );
    let first = store.backfill_memory_fts(1).await?;
    assert_eq!(first.inserted_count, 1);
    assert!(!first.ready);
    let reopened = SqliteRuntimeStateStore::connect(&url).await?;
    assert_eq!(reopened.memory_lexical_revision().await?, 1);
    assert!(!reopened.backfill_memory_fts(1).await?.ready);
    assert!(reopened.backfill_memory_fts(1).await?.ready);
    assert_eq!(reopened.memory_lexical_revision().await?, 2);
    assert_eq!(reopened.backfill_memory_fts(1).await?.inserted_count, 0);
    sqlx::query("DELETE FROM memory_fts_v2_metadata")
        .execute(&pool)
        .await?;
    assert_eq!(reopened.memory_lexical_revision().await?, 1);
    assert_eq!(
        reopened
            .load_fts_recall_channel(request("signal"))
            .await?
            .hits
            .len(),
        3
    );
    sqlx::query("DROP TABLE memory_fts_v2")
        .execute(&pool)
        .await?;
    // A failed optional projection must leave the original FTS path available.
    assert_eq!(
        reopened
            .load_fts_recall_channel(request("signal"))
            .await?
            .hits
            .len(),
        3
    );
    sqlx::query("DROP TABLE memory_fts").execute(&pool).await?;
    assert!(reopened
        .load_fts_recall_channel(request("signal"))
        .await
        .is_err());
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
    assert_eq!(store.memory_lexical_revision().await?, 1);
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
