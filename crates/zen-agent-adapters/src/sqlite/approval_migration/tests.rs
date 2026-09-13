use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tempfile::TempDir;

use super::{
    migrate_approval_authority_v0200, migrate_approval_authority_v0200_with_fault,
    ApprovalMigrationFaultPoint, ApprovalMigrationKind,
};

const FIXTURE: &str = include_str!("../../../tests/fixtures/v0192-approval-store.sql");

fn sqlite_url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", path.display(), suffix))
}

async fn write_fixture(path: &Path) -> Result<()> {
    let options = SqliteConnectOptions::from_str(&sqlite_url(path))?.create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    for statement in FIXTURE.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        sqlx::query(statement).execute(&pool).await?;
    }
    pool.close().await;
    Ok(())
}

fn file_hash(path: &Path) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(std::fs::read(path)?)))
}

#[tokio::test]
async fn every_exact_marker_phase_resumes_without_changing_the_verified_backup() -> Result<()> {
    for fault in [
        ApprovalMigrationFaultPoint::AfterBackupVerified,
        ApprovalMigrationFaultPoint::AfterStagedComplete,
        ApprovalMigrationFaultPoint::AfterSourceRenamed,
        ApprovalMigrationFaultPoint::AfterFenceInstalled,
    ] {
        let temp = TempDir::new()?;
        let configured = temp.path().join(format!("resume-{fault:?}.sqlite3"));
        write_fixture(&configured).await?;
        let source_hash = file_hash(&configured)?;
        assert!(
            migrate_approval_authority_v0200_with_fault(&configured, fault)
                .await
                .is_err()
        );

        let outcome = migrate_approval_authority_v0200(&configured).await?;
        assert_eq!(outcome.kind, ApprovalMigrationKind::MigratedLegacy);
        assert_eq!(
            file_hash(&sibling(&configured, ".v0192-backup"))?,
            source_hash
        );
    }
    Ok(())
}

#[tokio::test]
async fn resume_refuses_pending_backup_hash_mismatch_before_rename() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("resume-mismatch.sqlite3");
    write_fixture(&configured).await?;
    assert!(migrate_approval_authority_v0200_with_fault(
        &configured,
        ApprovalMigrationFaultPoint::AfterBackupVerified,
    )
    .await
    .is_err());
    std::fs::write(sibling(&configured, ".v0192-backup.pending"), b"tampered")?;

    assert!(migrate_approval_authority_v0200(&configured).await.is_err());
    assert!(configured.is_file());
    assert!(!sibling(&configured, ".v0192-backup").exists());
    Ok(())
}
