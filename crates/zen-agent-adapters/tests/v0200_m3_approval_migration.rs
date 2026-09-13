use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::Row;
use tempfile::TempDir;
use zen_agent_adapters::{
    create_v0192_deauthorized_rollback_copy, migrate_approval_authority_v0200,
    migrate_approval_authority_v0200_with_fault_for_test, ApprovalMigrationFaultPoint,
    ApprovalMigrationKind, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_domain::{ApprovalTtlPolicy, AuditBreakerHealth};
use zen_agent_ports::{ApprovalAuthorityStorePort, EffectAdmissionOutcome};

const FIXTURE: &str = include_str!("fixtures/v0192-approval-store.sql");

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

fn ttl_policy() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(600, 28_800, 86_400)
}

#[tokio::test]
async fn legacy_fixture_is_fenced_with_byte_identical_backup_and_inactive_authority() -> Result<()>
{
    let temp = TempDir::new()?;
    let configured = temp.path().join("approval.sqlite3");
    write_fixture(&configured).await?;
    let source_hash = file_hash(&configured)?;

    let outcome = migrate_approval_authority_v0200(&configured).await?;
    assert_eq!(outcome.kind, ApprovalMigrationKind::MigratedLegacy);
    assert!(configured.is_dir());
    let backup = sibling(&configured, ".v0192-backup");
    assert_eq!(file_hash(&backup)?, source_hash);
    assert!(!sibling(&configured, ".v0192-backup.pending").exists());
    assert!(!sibling(&configured, ".v0200-migration.json").exists());

    let database = configured.join("runtime-v0200.sqlite3");
    let pool = sqlx::SqlitePool::connect(&sqlite_url(&database)).await?;
    let remembered: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM remembered_approval_decisions")
        .fetch_one(&pool)
        .await?;
    let audit: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM legacy_remembered_approval_audit_v1")
        .fetch_one(&pool)
        .await?;
    let grants: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approval_grants_v1")
        .fetch_one(&pool)
        .await?;
    assert_eq!((remembered, audit, grants), (0, 2, 0));
    let rows = sqlx::query("SELECT approval_state, resolution_note, mcp_approval_binding_digest, mcp_approval_expires_at FROM approval_requests ORDER BY approval_request_id")
        .fetch_all(&pool).await?;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.get::<String, _>("approval_state"), "DENIED");
        assert_eq!(
            row.get::<String, _>("resolution_note"),
            "v0200_legacy_inactive"
        );
        assert!(row
            .get::<Option<String>, _>("mcp_approval_binding_digest")
            .is_none());
        assert!(row
            .get::<Option<String>, _>("mcp_approval_expires_at")
            .is_none());
    }
    pool.close().await;

    SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;
    assert!(SqliteRuntimeStateStore::connect(&sqlite_url(&configured))
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn missing_source_creates_fresh_fenced_store_without_migration_artifacts() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("fresh.sqlite3");
    let outcome = migrate_approval_authority_v0200(&configured).await?;
    assert_eq!(outcome.kind, ApprovalMigrationKind::FreshInstall);
    assert!(configured.join("runtime-v0200.sqlite3").is_file());
    assert!(configured.join("epoch-v0200.json").is_file());
    assert!(!sibling(&configured, ".v0192-backup").exists());
    let store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;
    let persistent = store.load_effect_admission().await?;
    assert_eq!(persistent.health, AuditBreakerHealth::Closed);
    assert_eq!(persistent.epoch, 0);
    assert!(matches!(
        store
            .check_effect_admission(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Unknown(_)
    ));
    Ok(())
}

#[tokio::test]
async fn malformed_legacy_authority_aborts_before_source_rename() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("malformed.sqlite3");
    write_fixture(&configured).await?;
    let pool = sqlx::SqlitePool::connect(&sqlite_url(&configured)).await?;
    sqlx::query("UPDATE approval_requests SET approval_state='UNBOUNDED'")
        .execute(&pool)
        .await?;
    pool.close().await;

    assert!(migrate_approval_authority_v0200(&configured).await.is_err());
    assert!(configured.is_file());
    assert!(!sibling(&configured, ".v0192-backup").exists());
    Ok(())
}

#[tokio::test]
async fn rerun_is_idempotent_but_layout_collisions_are_refused() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("rerun.sqlite3");
    migrate_approval_authority_v0200(&configured).await?;
    let rerun = migrate_approval_authority_v0200(&configured).await?;
    assert_eq!(rerun.kind, ApprovalMigrationKind::AlreadyFenced);

    let collision = temp.path().join("collision.sqlite3");
    std::fs::write(sibling(&collision, ".v0192-backup"), b"collision")?;
    assert!(migrate_approval_authority_v0200(&collision).await.is_err());
    Ok(())
}

#[tokio::test]
async fn rollback_copy_is_explicit_non_overwriting_and_deauthorized() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("rollback.sqlite3");
    write_fixture(&configured).await?;
    migrate_approval_authority_v0200(&configured).await?;
    let backup = sibling(&configured, ".v0192-backup");
    let destination = temp.path().join("rollback-copy.sqlite3");

    create_v0192_deauthorized_rollback_copy(&backup, &destination).await?;
    let pool = sqlx::SqlitePool::connect(&sqlite_url(&destination)).await?;
    let remembered: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM remembered_approval_decisions")
        .fetch_one(&pool)
        .await?;
    let authorizing: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests WHERE approval_state IN ('PENDING','APPROVED') OR mcp_approval_binding_digest IS NOT NULL OR mcp_approval_expires_at IS NOT NULL")
        .fetch_one(&pool).await?;
    assert_eq!((remembered, authorizing), (0, 0));
    pool.close().await;
    assert!(
        create_v0192_deauthorized_rollback_copy(&backup, &destination)
            .await
            .is_err()
    );
    Ok(())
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
            migrate_approval_authority_v0200_with_fault_for_test(&configured, fault)
                .await
                .is_err()
        );

        let outcome = migrate_approval_authority_v0200(&configured).await?;
        assert_eq!(outcome.kind, ApprovalMigrationKind::MigratedLegacy);
        assert_eq!(
            file_hash(&sibling(&configured, ".v0192-backup"))?,
            source_hash
        );
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;
    }
    Ok(())
}

#[tokio::test]
async fn resume_refuses_pending_backup_hash_mismatch_before_rename() -> Result<()> {
    let temp = TempDir::new()?;
    let configured = temp.path().join("resume-mismatch.sqlite3");
    write_fixture(&configured).await?;
    assert!(migrate_approval_authority_v0200_with_fault_for_test(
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
