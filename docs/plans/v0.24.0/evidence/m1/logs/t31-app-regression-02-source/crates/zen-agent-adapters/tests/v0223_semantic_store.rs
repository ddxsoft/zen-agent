use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{MemoryStorePort, SemanticMemoryStorePort};
fn identity() -> EmbeddingIdentity {
    EmbeddingIdentity {
        model_id: "test/local".into(),
        model_revision: "a".repeat(40),
        weights_sha256: "a".repeat(64),
        tokenizer_sha256: "b".repeat(64),
        dimensions: 384,
        preprocessing_revision: 1,
        chunk_revision: 1,
        pooling_revision: 1,
        runtime_revision: "test-1".into(),
    }
}
fn memory(workspace: &str) -> MemoryRecord {
    MemoryRecord::new_workspace(
        workspace.into(),
        "title".into(),
        "正文可以回读".into(),
        OffsetDateTime::UNIX_EPOCH,
    )
}
fn vector(source: &SemanticSource) -> SemanticVectorRow {
    let mut vector = vec![0.; 384];
    vector[0] = 1.;
    SemanticVectorRow {
        memory_id: source.memory.memory_id.clone(),
        chunk_no: 0,
        source_revision: source.source_revision,
        source_digest: source.source_digest.clone(),
        start_byte: 0,
        end_byte: source.memory.content.len() as u32,
        vector,
    }
}
async fn connect() -> Result<(tempfile::TempDir, SqliteRuntimeStateStore)> {
    let dir = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        dir.path().join("state.sqlite").display()
    ))
    .await?;
    Ok((dir, store))
}

#[tokio::test]
async fn semantic_source_snapshot_and_generation_are_partitioned() -> Result<()> {
    let (_dir, store) = connect().await?;
    let own = memory("own");
    store.create_memory(own.clone()).await?;
    store.create_memory(memory("other")).await?;
    store
        .create_memory(MemoryRecord::new_user(
            "preference".into(),
            "本地偏好".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let build = store
        .begin_build(&SemanticPartition::workspace("own")?, &identity(), 0)
        .await?;
    let page = store.source_page(&build, None, 128).await?;
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].memory.memory_id, own.memory_id);
    assert!(page.complete);
    store
        .stage_vectors(&build, &[vector(&page.rows[0])])
        .await?;
    assert_eq!(store.publish(&build).await?, SemanticPublish::Activated);
    let active = store.active(&build.partition).await?.expect("published");
    assert_eq!(active.vector_count, 1);
    let rows = store.vector_page(&active, None, 128).await?;
    assert_eq!(rows.rows.len(), 1);
    validate_vector(&rows.rows[0].vector, 384)?;
    assert!(store
        .active(&SemanticPartition::workspace("other")?)
        .await?
        .is_none());
    Ok(())
}
#[tokio::test]
async fn semantic_publish_rechecks_source_changes_in_original_transaction() -> Result<()> {
    let (_dir, store) = connect().await?;
    let mut original = memory("own");
    store.create_memory(original.clone()).await?;
    let build = store
        .begin_build(&SemanticPartition::workspace("own")?, &identity(), 0)
        .await?;
    let page = store.source_page(&build, None, 128).await?;
    // A snapshot must contain the source before it can be staged.
    assert_eq!(page.rows.len(), 1);
    store
        .stage_vectors(&build, &[vector(&page.rows[0])])
        .await?;
    original.content = "新正文".into();
    store.update_memory(original).await?;
    assert_eq!(store.publish(&build).await?, SemanticPublish::SourceChanged);
    assert!(store.active(&build.partition).await?.is_none());
    Ok(())
}
#[tokio::test]
async fn semantic_store_rejects_invalid_vectors_and_incomplete_coverage() -> Result<()> {
    let (_dir, store) = connect().await?;
    store.create_memory(memory("own")).await?;
    let build = store
        .begin_build(&SemanticPartition::workspace("own")?, &identity(), 0)
        .await?;
    assert!(store.publish(&build).await.is_err());
    let page = store.source_page(&build, None, 128).await?;
    assert_eq!(page.rows.len(), 1);
    let mut bad = vector(&page.rows[0]);
    bad.vector[0] = f32::NAN;
    assert!(store.stage_vectors(&build, &[bad]).await.is_err());
    let exclusion = SemanticPrivacyExclusion {
        memory_id: page.rows[0].memory.memory_id.clone(),
        source_revision: page.rows[0].source_revision,
        source_digest: page.rows[0].source_digest.clone(),
    };
    store.stage_privacy_exclusions(&build, &[exclusion]).await?;
    assert!(store
        .stage_vectors(&build, &[vector(&page.rows[0])])
        .await
        .is_err());
    assert_eq!(store.publish(&build).await?, SemanticPublish::Activated);
    assert_eq!(
        store
            .active(&build.partition)
            .await?
            .unwrap()
            .privacy_excluded_count,
        1
    );
    Ok(())
}

async fn publish_all(
    store: &SqliteRuntimeStateStore,
    partition: &SemanticPartition,
    nonce: u64,
) -> Result<SemanticBuild> {
    let build = store.begin_build(partition, &identity(), nonce).await?;
    let mut cursor = None;
    loop {
        let page = store.source_page(&build, cursor.as_deref(), 128).await?;
        assert!(page.complete);
        if !page.rows.is_empty() {
            store
                .stage_vectors(&build, &page.rows.iter().map(vector).collect::<Vec<_>>())
                .await?;
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(store.publish(&build).await?, SemanticPublish::Activated);
    Ok(build)
}
async fn raw(dir: &tempfile::TempDir) -> Result<sqlx::SqlitePool> {
    Ok(sqlx::SqlitePool::connect(&format!(
        "sqlite://{}",
        dir.path().join("state.sqlite").display()
    ))
    .await?)
}

#[tokio::test]
async fn semantic_keyset_pages_include_source_513_without_copying_fact_text() -> Result<()> {
    let (_dir, store) = connect().await?;
    for n in 1..=513 {
        let mut record = memory("own");
        record.memory_id = MemoryId(uuid::Uuid::from_u128(n));
        store.create_memory(record).await?;
    }
    let partition = SemanticPartition::workspace("own")?;
    publish_all(&store, &partition, 0).await?;
    let active = store
        .lease_active(&store.active(&partition).await?.unwrap())
        .await?;
    assert_eq!(active.vector_count, 513);
    let mut cursor = None;
    let mut ids = Vec::new();
    loop {
        let page = store.vector_page(&active, cursor.as_deref(), 128).await?;
        assert!(page.rows.len() <= 128);
        ids.extend(page.rows.iter().map(|r| r.memory_id.0.as_u128()));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 513);
    assert_eq!(ids.last(), Some(&513));
    store
        .release_lease(active.lease_id.as_ref().unwrap())
        .await?;
    Ok(())
}

#[tokio::test]
async fn semantic_raw_update_delete_and_rollback_share_fact_transactions() -> Result<()> {
    let (dir, store) = connect().await?;
    let original = memory("own");
    store.create_memory(original.clone()).await?;
    let partition = SemanticPartition::workspace("own")?;
    publish_all(&store, &partition, 0).await?;
    let active = store.active(&partition).await?.unwrap();
    let pool = raw(&dir).await?;
    let before: i64 = sqlx::query_scalar(
        "SELECT revision FROM semantic_memory_revisions WHERE partition_key='WORKSPACE:own'",
    )
    .fetch_one(&pool)
    .await?;
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE memories SET content='new' WHERE memory_id=?1")
        .bind(original.memory_id.0.to_string())
        .execute(&mut *tx)
        .await?;
    let changed:i64=sqlx::query_scalar("SELECT COUNT(*) FROM semantic_memory_changes WHERE partition_key='WORKSPACE:own' AND revision>?1").bind(before).fetch_one(&mut *tx).await?;
    assert!(changed > 0);
    tx.rollback().await?;
    assert!(store.active(&partition).await?.unwrap().complete);
    assert_eq!(
        store.get_memory(&original.memory_id).await?.unwrap(),
        original
    );
    sqlx::query("DELETE FROM memories WHERE memory_id=?1")
        .bind(original.memory_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(!store.active(&partition).await?.unwrap().complete);
    assert!(store.vector_page(&active, None, 128).await.is_err());
    let tombstones: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM semantic_memory_changes WHERE memory_id=?1 AND kind='DELETE'",
    )
    .bind(original.memory_id.0.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(tombstones, 1);
    Ok(())
}

#[tokio::test]
async fn semantic_scope_move_invalidates_old_partition_and_indexes_user_once() -> Result<()> {
    let (_dir, store) = connect().await?;
    let mut original = memory("own");
    store.create_memory(original.clone()).await?;
    let partition = SemanticPartition::workspace("own")?;
    publish_all(&store, &partition, 0).await?;
    original.scope = MemoryScope::User;
    original.workspace_id = None;
    store.update_memory(original.clone()).await?;
    assert!(!store.active(&partition).await?.unwrap().complete);
    let user = SemanticPartition::parse("USER")?;
    let build = store.begin_build(&user, &identity(), 0).await?;
    let page = store.source_page(&build, None, 128).await?;
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].memory.memory_id, original.memory_id);
    Ok(())
}

#[tokio::test]
async fn semantic_corrupt_blob_is_rejected_without_losing_authoritative_fact() -> Result<()> {
    let (dir, store) = connect().await?;
    let original = memory("own");
    store.create_memory(original.clone()).await?;
    let partition = SemanticPartition::workspace("own")?;
    publish_all(&store, &partition, 0).await?;
    let active = store.active(&partition).await?.unwrap();
    let pool = raw(&dir).await?;
    sqlx::query("UPDATE semantic_memory_vectors SET vector_f32le=zeroblob(1536)")
        .execute(&pool)
        .await?;
    assert!(store.vector_page(&active, None, 128).await.is_err());
    assert_eq!(
        store.get_memory(&original.memory_id).await?.unwrap(),
        original
    );
    Ok(())
}

#[tokio::test]
async fn semantic_read_lease_blocks_retirement_until_release_and_cleanup_is_bounded() -> Result<()>
{
    let (_dir, store) = connect().await?;
    store.create_memory(memory("own")).await?;
    let partition = SemanticPartition::workspace("own")?;
    publish_all(&store, &partition, 0).await?;
    let leased = store
        .lease_active(&store.active(&partition).await?.unwrap())
        .await?;
    publish_all(&store, &partition, 1).await?;
    assert_eq!(store.vector_page(&leased, None, 128).await?.rows.len(), 1);
    let next = store.begin_build(&partition, &identity(), 2).await?;
    let page = store.source_page(&next, None, 128).await?;
    store.stage_vectors(&next, &[vector(&page.rows[0])]).await?;
    assert_eq!(
        store.publish(&next).await?,
        SemanticPublish::GenerationConflict
    );
    store
        .release_lease(leased.lease_id.as_ref().unwrap())
        .await?;
    assert_eq!(store.publish(&next).await?, SemanticPublish::Activated);
    assert!(store.vector_page(&leased, None, 128).await.is_err());
    assert!(store.cleanup_inactive().await? <= 500);
    assert_eq!(
        store.active(&partition).await?.unwrap().build.desired_nonce,
        2
    );
    Ok(())
}

#[tokio::test]
async fn semantic_source_pages_obey_byte_budget_and_reject_oversized_source() -> Result<()> {
    let (_dir, store) = connect().await?;
    for _ in 0..20 {
        let mut record = memory("own");
        record.content = "a".repeat(60000);
        store.create_memory(record).await?;
    }
    let partition = SemanticPartition::workspace("own")?;
    let build = store.begin_build(&partition, &identity(), 0).await?;
    let page = store.source_page(&build, None, 128).await?;
    assert_eq!(page.rows.len(), 8);
    assert!(page.next_cursor.is_some());
    assert!(
        page.rows
            .iter()
            .map(|s| s.memory.content.len() + s.memory.title.len())
            .sum::<usize>()
            <= 512 * 1024
    );
    let mut huge = memory("huge");
    huge.content = "a".repeat(65537);
    store.create_memory(huge).await?;
    let huge_build = store
        .begin_build(&SemanticPartition::workspace("huge")?, &identity(), 0)
        .await?;
    assert!(store.source_page(&huge_build, None, 128).await.is_err());
    Ok(())
}

#[tokio::test]
async fn semantic_publish_rejects_missing_snapshot_source() -> Result<()> {
    let (dir, store) = connect().await?;
    for _ in 0..2 {
        store.create_memory(memory("own")).await?;
    }
    let build = store
        .begin_build(&SemanticPartition::workspace("own")?, &identity(), 0)
        .await?;
    let page = store.source_page(&build, None, 128).await?;
    store
        .stage_vectors(&build, &page.rows.iter().map(vector).collect::<Vec<_>>())
        .await?;
    let pool = raw(&dir).await?;
    let id = page.rows[0].memory.memory_id.0.to_string();
    sqlx::query("DELETE FROM semantic_memory_vectors WHERE memory_id=?1")
        .bind(&id)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM semantic_memory_sources WHERE memory_id=?1")
        .bind(&id)
        .execute(&pool)
        .await?;
    assert!(store.publish(&build).await.is_err());
    assert!(store.active(&build.partition).await?.is_none());
    Ok(())
}

#[tokio::test]
async fn semantic_restart_recovers_abandoned_staging_and_preserves_active() -> Result<()> {
    let (dir, store) = connect().await?;
    store.create_memory(memory("own")).await?;
    let partition = SemanticPartition::workspace("own")?;
    let original = publish_all(&store, &partition, 0).await?;
    let abandoned = store.begin_build(&partition, &identity(), 1).await?;
    let source = store.source_page(&abandoned, None, 128).await?;
    store
        .stage_vectors(&abandoned, &[vector(&source.rows[0])])
        .await?;
    let reopened = SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        dir.path().join("state.sqlite").display()
    ))
    .await?;
    assert_eq!(reopened.recover_staging().await?, 1);
    assert!(reopened.cleanup_inactive().await? <= 500);
    assert!(reopened.publish(&abandoned).await.is_err());
    assert_eq!(
        reopened.active(&partition).await?.unwrap().build.generation,
        original.generation
    );
    Ok(())
}

#[tokio::test]
async fn semantic_active_rejects_missing_vectors_and_replace_invalidation() -> Result<()> {
    let (dir, store) = connect().await?;
    let source = store.create_memory(memory("own")).await?;
    let part = SemanticPartition::workspace("own")?;
    publish_all(&store, &part, 0).await?;
    let pool = raw(&dir).await?;
    sqlx::query("DELETE FROM semantic_memory_vectors")
        .execute(&pool)
        .await?;
    assert!(!store.active(&part).await?.unwrap().complete);
    publish_all(&store, &part, 1).await?;
    sqlx::query("INSERT OR REPLACE INTO memories (memory_id,workspace_id,scope,session_id,source_task_id,title,content,created_at,updated_at,owner_id) SELECT memory_id,NULL,'USER',NULL,source_task_id,title,content,created_at,updated_at,owner_id FROM memories WHERE memory_id=?1").bind(source.memory_id.0.to_string()).execute(&pool).await?;
    assert!(!store.active(&part).await?.unwrap().complete);
    Ok(())
}
