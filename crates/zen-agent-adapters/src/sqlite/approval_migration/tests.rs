use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tempfile::TempDir;

use super::{
    create_v0192_deauthorized_rollback_copy, migrate_approval_authority_v0200,
    migrate_approval_authority_v0200_with_fault, ApprovalMigrationFaultPoint,
    ApprovalMigrationKind, MigrationMarker, MigrationPhase,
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
        ApprovalMigrationFaultPoint::AfterSourceRenameBeforeMarker,
        ApprovalMigrationFaultPoint::AfterSourceRenamed,
        ApprovalMigrationFaultPoint::AfterFenceDirectoryCreated,
        ApprovalMigrationFaultPoint::AfterDatabaseInstalled,
        ApprovalMigrationFaultPoint::AfterEpochCreated,
        ApprovalMigrationFaultPoint::AfterFenceInstalled,
        ApprovalMigrationFaultPoint::AfterPendingRemoved,
        ApprovalMigrationFaultPoint::AfterMarkerRemoved,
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
        assert!(matches!(
            outcome.kind,
            ApprovalMigrationKind::MigratedLegacy | ApprovalMigrationKind::AlreadyFenced
        ));
        assert_eq!(
            file_hash(&sibling(&configured, ".v0192-backup"))?,
            source_hash
        );
        assert!(!sibling(&configured, ".v0192-backup.pending").exists());
        assert!(!sibling(&configured, ".v0200-stage.sqlite3").exists());
        assert!(!sibling(&configured, ".v0200-migration.json").exists());
        assert!(!sibling(&configured, ".v0200-migration.json.tmp").exists());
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

fn create_file_symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link)
    }
}

#[tokio::test]
async fn rejects_symlinked_final_and_migration_artifacts_without_following() -> Result<()> {
    let probe = TempDir::new()?;
    let target = probe.path().join("target");
    std::fs::write(&target, b"do-not-follow")?;
    let link = probe.path().join("probe-link");
    if let Err(error) = create_file_symlink(&target, &link) {
        eprintln!("SKIP: file symlink fixture is unavailable on this platform: {error}");
        return Ok(());
    }
    std::fs::remove_file(&link)?;

    for suffix in [
        ".v0192-backup.pending",
        ".v0192-backup",
        ".v0200-stage.sqlite3",
        ".v0200-migration.json",
        ".v0200-migration.json.tmp",
    ] {
        let temp = TempDir::new()?;
        let configured = temp.path().join("authority.sqlite3");
        let target = temp.path().join("external-target");
        std::fs::write(&target, b"do-not-follow")?;
        create_file_symlink(&target, &sibling(&configured, suffix))?;
        assert!(migrate_approval_authority_v0200(&configured).await.is_err());
        assert_eq!(std::fs::read(&target)?, b"do-not-follow");
    }

    for child in ["runtime-v0200.sqlite3", "epoch-v0200.json"] {
        let temp = TempDir::new()?;
        let configured = temp.path().join("authority.sqlite3");
        migrate_approval_authority_v0200(&configured).await?;
        let child_path = configured.join(child);
        std::fs::remove_file(&child_path)?;
        let target = temp.path().join("external-target");
        std::fs::write(&target, b"do-not-follow")?;
        create_file_symlink(&target, &child_path)?;
        assert!(migrate_approval_authority_v0200(&configured).await.is_err());
        assert_eq!(std::fs::read(&target)?, b"do-not-follow");
    }

    let temp = TempDir::new()?;
    let backup = temp.path().join("legacy.sqlite3");
    write_fixture(&backup).await?;
    let destination = temp.path().join("rollback.sqlite3");
    let target = temp.path().join("external-target");
    std::fs::write(&target, b"do-not-follow")?;
    create_file_symlink(&target, &destination)?;
    assert!(
        create_v0192_deauthorized_rollback_copy(&backup, &destination)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&target)?, b"do-not-follow");
    Ok(())
}

#[tokio::test]
async fn resume_promotes_only_a_valid_temporary_marker() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("valid-marker-temp.sqlite3");
    write_fixture(&configured).await?;
    assert!(migrate_approval_authority_v0200_with_fault(
        &configured,
        ApprovalMigrationFaultPoint::AfterSourceRenameBeforeMarker,
    )
    .await
    .is_err());
    let marker_path = sibling(&configured, ".v0200-migration.json");
    let temporary = sibling(&marker_path, ".tmp");
    let mut marker: MigrationMarker = serde_json::from_slice(&std::fs::read(&marker_path)?)?;
    marker.phase = MigrationPhase::SourceRenamed;
    std::fs::write(&temporary, serde_json::to_vec(&marker)?)?;
    migrate_approval_authority_v0200(&configured).await?;
    assert!(!temporary.exists());

    let temp = TempDir::new()?;
    let configured = temp.path().join("invalid-marker-temp.sqlite3");
    write_fixture(&configured).await?;
    assert!(migrate_approval_authority_v0200_with_fault(
        &configured,
        ApprovalMigrationFaultPoint::AfterBackupVerified,
    )
    .await
    .is_err());
    let marker_path = sibling(&configured, ".v0200-migration.json");
    let temporary = sibling(&marker_path, ".tmp");
    let mut marker: MigrationMarker = serde_json::from_slice(&std::fs::read(&marker_path)?)?;
    marker.source_path = "mismatched-source".to_owned();
    std::fs::write(&temporary, serde_json::to_vec(&marker)?)?;
    assert!(migrate_approval_authority_v0200(&configured).await.is_err());
    assert!(temporary.is_file());
    Ok(())
}
