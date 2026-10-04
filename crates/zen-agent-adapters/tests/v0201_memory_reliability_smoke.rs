use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{MemoryDepositionStorePort, MemoryStorePort};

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
