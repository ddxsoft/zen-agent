use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use tempfile::TempDir;
use zen_agent_adapters::{
    create_v0192_deauthorized_rollback_copy, migrate_approval_authority_v0200,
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

async fn write_unowned_fixture(path: &Path) -> Result<()> {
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

async fn write_fixture(path: &Path) -> Result<()> {
    write_unowned_fixture(path).await?;
    // Personal startup prepares legacy session ownership before fencing approvals.
    let prepared = SqliteRuntimeStateStore::prepare_session_ownership(path, true).await?;
    assert_eq!(prepared, 1);
    Ok(())
}

#[tokio::test]
async fn team_preflight_rejects_an_unowned_legacy_session_without_modifying_it() -> Result<()> {
    let temp = TempDir::new()?;
    let path = temp.path().join("unowned.sqlite3");
    write_unowned_fixture(&path).await?;
    let original = file_hash(&path)?;
    let report = SqliteRuntimeStateStore::inspect_team_open_gate(&path).await?;
    let denial = report.require_ready().unwrap_err();
    assert!(denial.to_string().contains("team.migration_required"));
    assert_eq!(file_hash(&path)?, original);

    let error = SqliteRuntimeStateStore::prepare_session_ownership(&path, false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("team.migration_required"));
    assert_eq!(file_hash(&path)?, original);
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
async fn fenced_runtime_store_is_idempotent_and_blocks_legacy_runtime_writes() -> Result<()> {
    use zen_agent_domain::{ApprovalRequestId, ApprovalRequestState};
    use zen_agent_ports::ApprovalRequestStorePort;

    let temp = TempDir::new()?;
    let configured = temp.path().join("fenced.sqlite3");
    write_fixture(&configured).await?;

    let store_first =
        SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;
    drop(store_first);

    // Re-entering connect_v0200_fenced must succeed idempotently.
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&configured, ttl_policy()?).await?;

    let old_id = ApprovalRequestId(uuid::Uuid::parse_str(
        "20000000-0000-0000-0000-000000000192",
    )?);
    let historical = store
        .get_approval_request(&old_id)
        .await?
        .expect("legacy history");
    assert_eq!(historical.approval_state, ApprovalRequestState::Denied);
    assert_eq!(
        historical.resolution_note.as_deref(),
        Some("v0200_legacy_inactive")
    );

    let mut new_request = historical.clone();
    new_request.approval_request_id = ApprovalRequestId(uuid::Uuid::new_v4());
    new_request.approval_state = ApprovalRequestState::Pending;
    let create_err = store
        .create_approval_request(new_request)
        .await
        .expect_err("legacy runtime create must be fenced");
    assert!(create_err
        .to_string()
        .contains("approval.legacy_authority_inactive"));

    let remember_err = ApprovalRequestStorePort::remember_approval_decision(
        &store,
        zen_agent_domain::RememberedApprovalDecision {
            remembered_approval_id: "rem-1".to_owned(),
            profile_id: "default".to_owned(),
            pattern_key: "tool:native.fs.write".to_owned(),
            decision: "APPROVED".to_owned(),
            note: "test".to_owned(),
            created_at: time::OffsetDateTime::now_utc(),
        },
    )
    .await
    .expect_err("legacy remembered grant must be fenced");
    assert!(remember_err
        .to_string()
        .contains("approval.legacy_authority_inactive"));
    assert_eq!(
        store
            .get_approval_request(&old_id)
            .await?
            .unwrap()
            .resolution_note,
        historical.resolution_note
    );

    let pool = SqlitePool::connect(&sqlite_url(&configured.join("runtime-v0200.sqlite3"))).await?;
    let remembered: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM remembered_approval_decisions")
        .fetch_one(&pool)
        .await?;
    let audit: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM legacy_remembered_approval_audit_v1")
        .fetch_one(&pool)
        .await?;
    let history: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests")
        .fetch_one(&pool)
        .await?;
    assert_eq!((remembered, audit, history), (0, 2, 2));
    pool.close().await;
    Ok(())
}
