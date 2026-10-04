use anyhow::Result;
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::path::Path;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::*;
use zen_agent_ports::{MemoryDepositionStorePort, MemoryStorePort};

fn url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
fn ttl() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28_800, 86_400)
}

async fn legacy(path: &Path) -> Result<(MemoryRecord, MemoryDepositionCandidate)> {
    let seed = path.with_extension("seed.sqlite");
    let store = SqliteRuntimeStateStore::connect(&url(&seed)).await?;
    let memory = store
        .create_memory(MemoryRecord::new_workspace(
            "default".into(),
            "decision".into(),
            "Use atomic transactions".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let mut candidate = MemoryDepositionCandidate::new(
        "default".into(),
        MemoryScope::Workspace,
        MemoryDepositionKind::Decision,
        MemoryDepositionSource::ToolOutcome,
        String::new(),
        memory.title.clone(),
        memory.content.clone(),
        "high".into(),
        OffsetDateTime::UNIX_EPOCH,
    )?;
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(memory.memory_id.clone());
    candidate.importance_signal = Some(MemoryImportanceSignal::StableWorkspaceDecision);
    store
        .persist_memory_deposition_candidate(candidate.clone())
        .await?;
    // Do not rename a database whose initial SQLx pool is still closing on Windows.
    // VACUUM produces an independent fixture with no borrowed source handles.
    let seed_pool = sqlx::SqlitePool::connect(&url(&seed)).await?;
    sqlx::query("VACUUM main INTO ?1")
        .bind(path.to_string_lossy().as_ref())
        .execute(&seed_pool)
        .await?;
    seed_pool.close().await;
    drop(store);
    let pool = sqlx::SqlitePool::connect(&url(path)).await?;
    for statement in [
        "DROP TRIGGER memory_deposition_requires_v2_insert",
        "DROP TRIGGER memory_deposition_requires_v2_update",
        "DROP TABLE memory_reliability_metadata",
        "DROP TABLE memory_archivist_progress",
        "DROP TABLE memory_vector_index_metadata",
        "ALTER TABLE memory_deposition_candidates DROP COLUMN duplicate_key_version",
        "ALTER TABLE memory_deposition_runs DROP COLUMN session_id",
        "ALTER TABLE memory_vector_index DROP COLUMN source_digest",
    ] {
        sqlx::query(statement).execute(&pool).await?;
    }
    sqlx::query("UPDATE memory_deposition_candidates SET duplicate_key = 'legacy:key'")
        .execute(&pool)
        .await?;
    pool.close().await;
    Ok((memory, candidate))
}

#[tokio::test]
async fn legacy_upgrade_repeat_and_independent_backup_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("legacy.sqlite");
    let (memory, candidate) = legacy(&source).await?;
    let store = SqliteRuntimeStateStore::connect(&url(&source)).await?;
    assert_eq!(store.get_memory(&memory.memory_id).await?, Some(memory));
    assert_eq!(
        store
            .list_latest_memory_deposition_candidates("default", 10)
            .await?,
        vec![candidate.clone()]
    );
    let pool = sqlx::SqlitePool::connect(&url(&source)).await?;
    let backup: String = sqlx::query_scalar("SELECT backup_path FROM memory_reliability_metadata")
        .fetch_one(&pool)
        .await?;
    let backup = std::path::PathBuf::from(backup);
    assert_eq!(backup.parent(), source.parent());
    let hash = format!("{:x}", Sha256::digest(std::fs::read(&backup)?));
    let repeated = SqliteRuntimeStateStore::connect(&url(&source)).await?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT backup_path FROM memory_reliability_metadata")
            .fetch_one(&pool)
            .await?,
        backup.to_string_lossy()
    );
    assert_eq!(
        repeated
            .list_latest_memory_deposition_candidates("default", 10)
            .await?,
        vec![candidate]
    );
    let restore = dir.path().join("independent-restore.sqlite");
    std::fs::copy(&backup, &restore)?;
    assert_eq!(
        format!("{:x}", Sha256::digest(std::fs::read(&restore)?)),
        hash
    );
    let restored = SqliteRuntimeStateStore::connect(&url(&restore)).await?;
    assert_eq!(
        restored
            .list_latest_memory_deposition_candidates("default", 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await?,
        "ok"
    );
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn fenced_authority_migrates_actual_database_and_repeats() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let configured = dir.path().join("runtime.sqlite");
    let (_, candidate) = legacy(&configured).await?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    assert!(configured.is_dir());
    store.v0200_approval_authority_store(ttl()?).await?;
    assert_eq!(
        store
            .list_latest_memory_deposition_candidates("default", 10)
            .await?,
        vec![candidate]
    );
    let pool = sqlx::SqlitePool::connect(&url(&configured.join("runtime-v0200.sqlite3"))).await?;
    let backup: String = sqlx::query_scalar("SELECT backup_path FROM memory_reliability_metadata")
        .fetch_one(&pool)
        .await?;
    assert_eq!(Path::new(&backup).parent(), configured.parent());
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await?,
        "ok"
    );
    SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl()?).await?;
    Ok(())
}

#[tokio::test]
async fn invalid_history_and_interrupted_transaction_preserve_legacy_schema() -> Result<()> {
    for invalid in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("failure.sqlite");
        legacy(&path).await?;
        let pool = sqlx::SqlitePool::connect(&url(&path)).await?;
        if invalid {
            sqlx::query("UPDATE memory_deposition_candidates SET kind='invalid'")
                .execute(&pool)
                .await?;
        } else {
            sqlx::query("CREATE TRIGGER interrupt_migration BEFORE UPDATE ON memory_deposition_candidates BEGIN SELECT RAISE(ABORT, 'interrupted'); END").execute(&pool).await?;
        }
        assert!(SqliteRuntimeStateStore::connect(&url(&path)).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT duplicate_key FROM memory_deposition_candidates"
            )
            .fetch_one(&pool)
            .await?,
            "legacy:key"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM sqlite_master WHERE name='memory_reliability_metadata'"
            )
            .fetch_one(&pool)
            .await?,
            0
        );
        assert!(
            !sqlx::query("PRAGMA table_info(memory_deposition_candidates)")
                .fetch_all(&pool)
                .await?
                .iter()
                .any(|r| r.get::<&str, _>("name") == "duplicate_key_version")
        );
        assert_eq!(
            sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
                .fetch_one(&pool)
                .await?,
            "ok"
        );
    }
    Ok(())
}

#[tokio::test]
async fn readonly_legacy_connection_refuses_upgrade() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("readonly.sqlite");
    legacy(&path).await?;
    assert!(
        SqliteRuntimeStateStore::connect(&format!("{}?mode=ro", url(&path)))
            .await
            .is_err()
    );
    let pool = sqlx::SqlitePool::connect(&url(&path)).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM sqlite_master WHERE name='memory_reliability_metadata'"
        )
        .fetch_one(&pool)
        .await?,
        0
    );
    Ok(())
}
