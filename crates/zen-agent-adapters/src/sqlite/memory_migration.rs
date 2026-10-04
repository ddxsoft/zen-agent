use anyhow::{bail, Context, Result};
use sqlx::{Row, SqlitePool};
use std::{collections::HashSet, fs::OpenOptions, path::Path};
use zen_agent_domain::{
    derive_memory_deposition_duplicate_key_v2, MemoryDepositionKind, MemoryScope,
};

async fn exists(pool: &SqlitePool, table: &str) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?1",
    )
    .bind(table)
    .fetch_one(pool)
    .await?
        > 0)
}

async fn current_revision(pool: &SqlitePool) -> Result<Option<i64>> {
    if !exists(pool, "memory_reliability_metadata").await? {
        return Ok(None);
    }
    let revision: Option<i64> = sqlx::query_scalar(
        "SELECT schema_revision FROM memory_reliability_metadata WHERE singleton=1",
    )
    .fetch_optional(pool)
    .await?;
    if revision != Some(1) {
        bail!("unsupported memory reliability schema revision");
    }
    Ok(revision)
}

/// Must run before apply_schema, against the actually opened authority database.
/// Production migration requires other service processes to be stopped.
pub(super) async fn prepare_memory_reliability_migration(
    pool: &SqlitePool,
    outside_authority_fence: bool,
) -> Result<Option<String>> {
    if current_revision(pool).await?.is_some()
        || !exists(pool, "memory_deposition_candidates").await?
    {
        return Ok(None);
    }
    let databases = sqlx::query("PRAGMA database_list").fetch_all(pool).await?;
    let source = databases
        .iter()
        .find(|row| row.get::<&str, _>("name") == "main")
        .map(|row| row.get::<String, _>("file"))
        .unwrap_or_default();
    if source.is_empty() {
        return Ok(None);
    }
    let source_path = Path::new(&source);
    // The authority directory accepts only its database/epoch/WAL files.
    // Keep backups outside that fence; copy the protected database ACL below.
    let source_directory = source_path
        .parent()
        .context("memory database directory missing")?;
    let backup_directory = if outside_authority_fence {
        source_directory
            .parent()
            .context("authority parent directory missing")?
    } else {
        source_directory
    };
    let backup_path = backup_directory.join(format!(
        "{}.v0201-memory-backup-{}.sqlite3",
        source_path
            .file_name()
            .context("memory database filename missing")?
            .to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(std::fs::metadata(source_path)?.permissions().mode() & 0o777);
    }
    let file = options
        .open(&backup_path)
        .context("cannot create memory migration backup")?;
    file.sync_all()?;
    drop(file);
    copy_backup_permissions(source_path, &backup_path)?;
    let backup = backup_path.to_string_lossy().into_owned();
    sqlx::query("VACUUM main INTO ?1")
        .bind(&backup)
        .execute(pool)
        .await
        .context("consistent memory backup failed; migration was not started")?;
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&backup_path)
        .read_only(true);
    let backup_pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    let check: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&backup_pool)
        .await?;
    backup_pool.close().await;
    if check != "ok" {
        bail!("memory backup integrity check failed");
    }
    Ok(Some(backup))
}

#[cfg(not(windows))]
fn copy_backup_permissions(source: &Path, backup: &Path) -> Result<()> {
    std::fs::set_permissions(backup, std::fs::metadata(source)?.permissions())?;
    Ok(())
}

#[cfg(windows)]
fn copy_backup_permissions(source: &Path, backup: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::{
        GetFileSecurityW, SetFileSecurityW, DACL_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION,
    };
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let source = wide(source);
    let backup = wide(backup);
    let mut length = 0;
    unsafe {
        GetFileSecurityW(
            source.as_ptr(),
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut length,
        );
    }
    if length == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SECURITY_DESCRIPTOR has pointer alignment; a byte Vec is not sufficient.
    let mut descriptor = vec![0usize; (length as usize).div_ceil(std::mem::size_of::<usize>())];
    if unsafe {
        GetFileSecurityW(
            source.as_ptr(),
            DACL_SECURITY_INFORMATION,
            descriptor.as_mut_ptr().cast(),
            length,
            &mut length,
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    if unsafe {
        SetFileSecurityW(
            backup.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor.as_mut_ptr().cast(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

/// Adds all reliability schema in one transaction; metadata is the final write.
pub(super) async fn migrate_memory_reliability_v1(
    pool: &SqlitePool,
    backup_path: Option<String>,
) -> Result<()> {
    if current_revision(pool).await?.is_some() {
        return Ok(());
    }
    if !exists(pool, "memory_deposition_candidates").await? {
        return Ok(());
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Concurrent connectors may have completed migration while we waited for the writer.
    let metadata_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE name='memory_reliability_metadata'",
    )
    .fetch_one(&mut *tx)
    .await?;
    if metadata_exists > 0 {
        let revision: i64 = sqlx::query_scalar(
            "SELECT schema_revision FROM memory_reliability_metadata WHERE singleton=1",
        )
        .fetch_one(&mut *tx)
        .await?;
        if revision != 1 {
            bail!("unsupported memory reliability schema revision");
        }
        return Ok(());
    }
    for (table, column, definition) in [
        (
            "memory_deposition_candidates",
            "duplicate_key_version",
            "INTEGER NOT NULL DEFAULT 1",
        ),
        ("memory_deposition_runs", "session_id", "TEXT"),
        ("memory_vector_index", "source_digest", "TEXT"),
    ] {
        let columns = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&mut *tx)
            .await?;
        if !columns
            .iter()
            .any(|row| row.get::<&str, _>("name") == column)
        {
            sqlx::query(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition}"
            ))
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("CREATE TABLE memory_reliability_metadata (singleton INTEGER PRIMARY KEY CHECK(singleton=1), schema_revision INTEGER NOT NULL, backup_path TEXT)")
        .execute(&mut *tx).await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS memory_archivist_progress (workspace_id TEXT NOT NULL, session_id TEXT NOT NULL, scanned_through_sequence INTEGER NOT NULL CHECK(scanned_through_sequence>=0), pending_through_sequence INTEGER, revision INTEGER NOT NULL CHECK(revision>0), updated_at TEXT NOT NULL, PRIMARY KEY(workspace_id,session_id), CHECK(pending_through_sequence IS NULL OR pending_through_sequence>=scanned_through_sequence))")
        .execute(&mut *tx).await?;
    sqlx::query("CREATE TABLE IF NOT EXISTS memory_vector_index_metadata (partition_key TEXT PRIMARY KEY, rebuild_revision INTEGER NOT NULL CHECK(rebuild_revision>0), updated_at TEXT NOT NULL)")
        .execute(&mut *tx).await?;
    let rows = sqlx::query("SELECT candidate_id,workspace_id,scope,kind,rule_sub_key,content_preview FROM memory_deposition_candidates")
        .fetch_all(&mut *tx).await?;
    let mut keys = HashSet::new();
    let mut mapping = Vec::with_capacity(rows.len());
    for row in rows {
        let id = row.get::<String, _>("candidate_id");
        let scope = match row.get::<&str, _>("scope") {
            "USER" => MemoryScope::User,
            "WORKSPACE" => MemoryScope::Workspace,
            _ => bail!("invalid migration candidate scope: {id}"),
        };
        let kind = match row.get::<&str, _>("kind") {
            "preference" => MemoryDepositionKind::Preference,
            "decision" => MemoryDepositionKind::Decision,
            "commitment" => MemoryDepositionKind::Commitment,
            "tool_rule" => MemoryDepositionKind::ToolRule,
            "project_fact" => MemoryDepositionKind::ProjectFact,
            _ => bail!("invalid migration candidate kind: {id}"),
        };
        let key = derive_memory_deposition_duplicate_key_v2(
            row.get::<&str, _>("workspace_id"),
            &scope,
            kind,
            row.get::<Option<&str>, _>("rule_sub_key")
                .unwrap_or_default(),
            row.get::<&str, _>("content_preview"),
        )
        .with_context(|| format!("invalid migration candidate namespace: {id}"))?;
        if !keys.insert(key.clone()) {
            bail!("memory migration key collision at candidate {id}");
        }
        mapping.push((id, key));
    }
    // Temporary identities avoid transient UNIQUE conflicts during key permutations.
    let nonce = uuid::Uuid::new_v4();
    for (id, _) in &mapping {
        sqlx::query(
            "UPDATE memory_deposition_candidates SET duplicate_key=?1 WHERE candidate_id=?2",
        )
        .bind(format!("migration:{nonce}:{id}"))
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    for (id, key) in mapping {
        sqlx::query("UPDATE memory_deposition_candidates SET duplicate_key=?1,duplicate_key_version=2 WHERE candidate_id=?2")
            .bind(key).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("UPDATE memory_vector_index SET source_digest=NULL")
        .execute(&mut *tx)
        .await?;
    // An old writer omits duplicate_key_version and receives its legacy default=1.
    // Reject its REPLACE before SQLite can delete a canonical candidate.
    sqlx::query("CREATE TRIGGER IF NOT EXISTS memory_deposition_requires_v2_insert BEFORE INSERT ON memory_deposition_candidates WHEN NEW.duplicate_key_version<>2 BEGIN SELECT RAISE(ABORT,'memory reliability v2 writer required'); END")
        .execute(&mut *tx).await?;
    sqlx::query("CREATE TRIGGER IF NOT EXISTS memory_deposition_requires_v2_update BEFORE UPDATE ON memory_deposition_candidates WHEN NEW.duplicate_key_version<>2 BEGIN SELECT RAISE(ABORT,'memory reliability v2 writer required'); END")
        .execute(&mut *tx).await?;
    let check: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut *tx)
        .await?;
    if check != "ok"
        || !sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut *tx)
            .await?
            .is_empty()
    {
        bail!("memory migration integrity validation failed");
    }
    sqlx::query("INSERT INTO memory_reliability_metadata(singleton,schema_revision,backup_path) VALUES(1,1,?1)")
        .bind(backup_path).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}
