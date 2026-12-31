//! Startup approval authority migration and SQLite connection fencing.
//!
//! CONTRACT (v0.23 M0): `migrate_approval_authority_v0200` is actively invoked by
//! `SqliteRuntimeStateStore::connect_v0200_fenced` to guarantee legacy-to-authority
//! conversion and epoch fencing before runtime startup. Do NOT delete this module
//! while supported baselines still upgrade through `connect_v0200_fenced`.
//!
//! The migration converts v0.19.2 legacy rows into read-only history, moves remembered
//! grants into `legacy_remembered_approval_audit_v1`, and refuses unknown epochs,
//! malformed schemas, layout collisions, or backup hash mismatches before opening
//! the fenced runtime.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_domain::ApprovalTtlPolicy;

use super::{schema, SqliteApprovalAuthorityStore};

const DATABASE_FILE: &str = "runtime-v0200.sqlite3";
const EPOCH_FILE: &str = "epoch-v0200.json";
const MAX_MARKER_BYTES: u64 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalMigrationKind {
    FreshInstall,
    MigratedLegacy,
    AlreadyFenced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApprovalMigrationFaultPoint {
    BackupVerified,
    StagedComplete,
    SourceRenameCommittedBeforeMarker,
    SourceRenamed,
    FenceDirectoryCreated,
    DatabaseInstalled,
    EpochCreated,
    FenceInstalled,
    PendingRemoved,
    MarkerRemoved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalMigrationOutcome {
    pub kind: ApprovalMigrationKind,
    pub fenced_directory: PathBuf,
    pub database_path: PathBuf,
    pub backup_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum MigrationPhase {
    BackupVerified,
    StagedComplete,
    SourceRenamed,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MigrationMarker {
    phase: MigrationPhase,
    source_path: String,
    pending_backup_path: String,
    final_backup_path: String,
    staged_database_path: String,
    fenced_directory_path: String,
    source_sha256: String,
    staged_sha256: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EpochFile {
    schema_revision: u16,
    runtime_epoch: String,
    database_file: String,
}

struct Layout {
    source: PathBuf,
    pending: PathBuf,
    backup: PathBuf,
    marker: PathBuf,
    stage: PathBuf,
    fresh_stage_dir: PathBuf,
}

impl Layout {
    fn new(configured: &Path) -> Result<Self> {
        if configured.file_name().is_none() {
            bail!("configured approval path must name a database location");
        }
        let raw_absolute = if configured.is_absolute() {
            configured.to_path_buf()
        } else {
            std::env::current_dir()?.join(configured)
        };
        reject_reparse_or_symlink_ancestors(&raw_absolute)?;
        let source = absolute_normalized(configured)?;
        Ok(Self {
            pending: sibling(&source, ".v0192-backup.pending"),
            backup: sibling(&source, ".v0192-backup"),
            marker: sibling(&source, ".v0200-migration.json"),
            stage: sibling(&source, ".v0200-stage.sqlite3"),
            fresh_stage_dir: sibling(&source, ".v0200-stage-dir"),
            source,
        })
    }
}

/// Migrates an approval-authority database into the v0.20.0 fenced layout.
///
/// Migration fault injection is private test machinery and cannot be imported
/// by downstream crates:
///
/// ```compile_fail
/// use zen_agent_adapters::{
///     ApprovalMigrationFaultPoint,
///     migrate_approval_authority_v0200_with_fault_for_test,
/// };
/// ```
pub async fn migrate_approval_authority_v0200(
    configured_path: &Path,
) -> Result<ApprovalMigrationOutcome> {
    migrate_approval_authority_v0200_inner(configured_path, None).await
}

#[cfg(test)]
async fn migrate_approval_authority_v0200_with_fault(
    configured_path: &Path,
    fault: ApprovalMigrationFaultPoint,
) -> Result<ApprovalMigrationOutcome> {
    migrate_approval_authority_v0200_inner(configured_path, Some(fault)).await
}

#[cfg(test)]
mod tests;

async fn migrate_approval_authority_v0200_inner(
    configured_path: &Path,
    fault: Option<ApprovalMigrationFaultPoint>,
) -> Result<ApprovalMigrationOutcome> {
    let layout = Layout::new(configured_path)?;
    reject_reparse_or_symlink_ancestors(&layout.source)?;
    recover_marker_temporary(&layout)?;

    if path_exists_no_follow(&layout.marker)? {
        return resume_legacy_migration(&layout).await;
    }

    if path_exists_no_follow(&layout.source)? && require_directory_no_follow(&layout.source).is_ok()
    {
        validate_fenced_layout(&layout.source).await?;
        upgrade_m3_presentation_epoch(&layout.source).await?;
        return Ok(outcome(&layout, ApprovalMigrationKind::AlreadyFenced, None));
    }

    reject_unexpected_artifacts(&layout)?;
    if !path_exists_no_follow(&layout.source)? {
        install_fresh(&layout).await?;
        return Ok(outcome(&layout, ApprovalMigrationKind::FreshInstall, None));
    }
    require_regular_file_no_follow(&layout.source)
        .context("configured approval path is neither a regular file nor fenced directory")?;

    checkpoint_closed_database(&layout.source).await?;
    ensure_no_live_sidecars(&layout.source)?;
    let source_hash = hash_file(&layout.source)?;
    copy_and_sync(&layout.source, &layout.pending)?;
    if hash_file(&layout.pending)? != source_hash {
        bail!("verified pending backup does not match closed source");
    }
    integrity_check(&layout.pending, true).await?;
    let mut marker = marker_for(&layout, MigrationPhase::BackupVerified, source_hash, None);
    write_marker(&layout.marker, &marker)?;
    inject_fault(fault, ApprovalMigrationFaultPoint::BackupVerified)?;
    finish_legacy_migration(&layout, &mut marker, fault).await
}

async fn resume_legacy_migration(layout: &Layout) -> Result<ApprovalMigrationOutcome> {
    let mut marker = read_marker(&layout.marker)?;
    validate_marker_paths(layout, &marker)?;
    match marker.phase {
        MigrationPhase::BackupVerified => {
            require_hash(&layout.source, &marker.source_sha256)?;
            require_hash(&layout.pending, &marker.source_sha256)?;
        }
        MigrationPhase::StagedComplete => {
            require_hash(&layout.pending, &marker.source_sha256)?;
            require_hash(
                &layout.stage,
                marker
                    .staged_sha256
                    .as_deref()
                    .ok_or_else(|| anyhow!("STAGED_COMPLETE marker lacks staged hash"))?,
            )?;
            if !path_exists_no_follow(&layout.source)? {
                require_hash(&layout.backup, &marker.source_sha256)?;
                marker.phase = MigrationPhase::SourceRenamed;
                write_marker(&layout.marker, &marker)?;
            } else {
                require_hash(&layout.source, &marker.source_sha256)?;
            }
        }
        MigrationPhase::SourceRenamed => {
            require_hash(&layout.backup, &marker.source_sha256)?;
            if path_exists_no_follow(&layout.pending)? {
                require_hash(&layout.pending, &marker.source_sha256)?;
            }
            install_staged_fence(layout, &marker, None).await?;
            cleanup_completed_migration(layout, &marker, None)?;
            return Ok(outcome(
                layout,
                ApprovalMigrationKind::MigratedLegacy,
                Some(layout.backup.clone()),
            ));
        }
    }
    finish_legacy_migration(layout, &mut marker, None).await
}

async fn finish_legacy_migration(
    layout: &Layout,
    marker: &mut MigrationMarker,
    fault: Option<ApprovalMigrationFaultPoint>,
) -> Result<ApprovalMigrationOutcome> {
    if marker.phase == MigrationPhase::BackupVerified {
        if path_exists_no_follow(&layout.stage)? {
            require_regular_file_no_follow(&layout.stage)?;
            fs::remove_file(&layout.stage)?;
            sync_parent_directory(&layout.stage)?;
        }
        copy_and_sync(&layout.pending, &layout.stage)?;
        migrate_staged_database(&layout.stage).await?;
        integrity_check(&layout.stage, true).await?;
        ensure_no_live_sidecars(&layout.stage)?;
        marker.phase = MigrationPhase::StagedComplete;
        marker.staged_sha256 = Some(hash_file(&layout.stage)?);
        write_marker(&layout.marker, marker)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::StagedComplete)?;
    }
    if marker.phase == MigrationPhase::StagedComplete {
        require_hash(&layout.source, &marker.source_sha256)?;
        require_hash(&layout.pending, &marker.source_sha256)?;
        require_hash(
            &layout.stage,
            marker
                .staged_sha256
                .as_deref()
                .context("staged hash missing")?,
        )?;
        fs::rename(&layout.source, &layout.backup)
            .context("rename untouched legacy source to final backup")?;
        sync_parent_directory(&layout.source)?;
        inject_fault(
            fault,
            ApprovalMigrationFaultPoint::SourceRenameCommittedBeforeMarker,
        )?;
        marker.phase = MigrationPhase::SourceRenamed;
        write_marker(&layout.marker, marker)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::SourceRenamed)?;
    }
    install_staged_fence(layout, marker, fault).await?;
    inject_fault(fault, ApprovalMigrationFaultPoint::FenceInstalled)?;
    cleanup_completed_migration(layout, marker, fault)?;
    Ok(outcome(
        layout,
        ApprovalMigrationKind::MigratedLegacy,
        Some(layout.backup.clone()),
    ))
}

fn inject_fault(
    configured: Option<ApprovalMigrationFaultPoint>,
    reached: ApprovalMigrationFaultPoint,
) -> Result<()> {
    if configured == Some(reached) {
        bail!("injected approval migration fault at {reached:?}");
    }
    Ok(())
}

async fn migrate_staged_database(path: &Path) -> Result<()> {
    let pool = writable_pool(path).await?;
    schema::apply_schema(&pool).await?;
    schema::apply_v0200_authority_schema(&pool).await?;
    let mut transaction = pool.begin().await?;
    let remembered = sqlx::query("SELECT remembered_approval_id, profile_id, pattern_key, decision, created_at FROM remembered_approval_decisions ORDER BY remembered_approval_id")
        .fetch_all(&mut *transaction).await?;
    let now = OffsetDateTime::now_utc().format(&Rfc3339)?;
    for row in remembered {
        let decision: String = row.get("decision");
        if !matches!(
            decision.as_str(),
            "approve" | "deny" | "APPROVED" | "DENIED"
        ) {
            bail!("malformed legacy remembered decision");
        }
        let id: String = row.get("remembered_approval_id");
        let profile: String = row.get("profile_id");
        let pattern: String = row.get("pattern_key");
        let created: String = row.get("created_at");
        let digest = legacy_identity_digest(&id, &profile, &pattern, &decision);
        sqlx::query("INSERT INTO legacy_remembered_approval_audit_v1(legacy_record_id, profile_id, source_identity_digest, source_decision, migration_state, source_created_at, migrated_at) VALUES (?, NULL, ?, ?, 'LEGACY_INACTIVE', ?, ?)")
            .bind(&id).bind(digest).bind(&decision).bind(created).bind(&now)
            .execute(&mut *transaction).await?;
    }
    let invalid_states: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approval_requests WHERE approval_state NOT IN ('PENDING','APPROVED','DENIED')")
        .fetch_one(&mut *transaction).await?;
    if invalid_states != 0 {
        bail!("malformed legacy approval request state");
    }
    sqlx::query("DELETE FROM remembered_approval_decisions")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("UPDATE approval_requests SET approval_state='DENIED', resolution_note='v0200_legacy_inactive', resolved_at=COALESCE(resolved_at, ?), updated_at=?, mcp_mutation=0, mcp_approval_binding_digest=NULL, mcp_approval_expires_at=NULL, mcp_approval_consumed_at=NULL WHERE approval_state IN ('PENDING','APPROVED')")
        .bind(&now).bind(&now).execute(&mut *transaction).await?;
    initialize_authority_epoch(&mut transaction, &now).await?;
    transaction.commit().await?;
    close_migration_pool(&pool).await
}

async fn initialize_authority_epoch(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    now: &str,
) -> Result<()> {
    sqlx::query("INSERT OR REPLACE INTO approval_authority_metadata_v1(singleton, schema_revision, runtime_epoch, migration_state, upgraded_at) VALUES (1, 1, 'v0.20.0-m6', 'COMPLETE', ?)")
        .bind(now).execute(&mut **transaction).await?;
    sqlx::query("INSERT OR REPLACE INTO effect_audit_breaker_v1(singleton, breaker_state, epoch, reason_code, updated_at) VALUES (1, 'CLOSED', 0, NULL, ?)")
        .bind(now).execute(&mut **transaction).await?;
    Ok(())
}

async fn install_fresh(layout: &Layout) -> Result<()> {
    require_absent_no_follow(&layout.fresh_stage_dir)?;
    fs::create_dir(&layout.fresh_stage_dir).context("create fresh staged fence directory")?;
    sync_parent_directory(&layout.fresh_stage_dir)?;
    let database = layout.fresh_stage_dir.join(DATABASE_FILE);
    let result = async {
        let pool = writable_pool(&database).await?;
        schema::apply_schema(&pool).await?;
        schema::apply_v0200_authority_schema(&pool).await?;
        let now = OffsetDateTime::now_utc().format(&Rfc3339)?;
        let mut transaction = pool.begin().await?;
        initialize_authority_epoch(&mut transaction, &now).await?;
        transaction.commit().await?;
        close_migration_pool(&pool).await?;
        ensure_no_live_sidecars(&database)?;
        write_epoch(&layout.fresh_stage_dir.join(EPOCH_FILE))?;
        fs::rename(&layout.fresh_stage_dir, &layout.source)
            .context("install fresh fenced approval directory")?;
        sync_parent_directory(&layout.source)?;
        Result::<()>::Ok(())
    }
    .await;
    if result.is_err() && layout.fresh_stage_dir.exists() {
        let _ = fs::remove_dir_all(&layout.fresh_stage_dir);
    }
    result?;
    validate_fenced_layout(&layout.source).await
}

async fn install_staged_fence(
    layout: &Layout,
    marker: &MigrationMarker,
    fault: Option<ApprovalMigrationFaultPoint>,
) -> Result<()> {
    let expected_staged_hash = marker
        .staged_sha256
        .as_deref()
        .context("staged hash missing")?;
    let database = layout.source.join(DATABASE_FILE);
    let epoch = layout.source.join(EPOCH_FILE);
    if !path_exists_no_follow(&layout.source)? {
        require_hash(&layout.stage, expected_staged_hash)?;
        fs::create_dir(&layout.source).context("create fenced approval directory")?;
        sync_parent_directory(&layout.source)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::FenceDirectoryCreated)?;
    } else {
        require_directory_no_follow(&layout.source)?;
    }
    if !path_exists_no_follow(&database)? {
        require_absent_no_follow(&epoch)?;
        require_hash(&layout.stage, expected_staged_hash)?;
        fs::rename(&layout.stage, &database).context("install staged v0.20 database")?;
        sync_parent_directory(&database)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::DatabaseInstalled)?;
    } else {
        require_hash(&database, expected_staged_hash)?;
        require_absent_no_follow(&layout.stage)?;
    }
    if !path_exists_no_follow(&epoch)? {
        write_epoch(&epoch)?;
        sync_parent_directory(&epoch)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::EpochCreated)?;
    } else {
        require_regular_file_no_follow(&epoch)?;
    }
    validate_fenced_layout(&layout.source).await
}

fn cleanup_completed_migration(
    layout: &Layout,
    marker: &MigrationMarker,
    fault: Option<ApprovalMigrationFaultPoint>,
) -> Result<()> {
    require_hash(&layout.backup, &marker.source_sha256)?;
    if path_exists_no_follow(&layout.pending)? {
        require_hash(&layout.pending, &marker.source_sha256)?;
        fs::remove_file(&layout.pending)?;
        sync_parent_directory(&layout.pending)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::PendingRemoved)?;
    }
    if path_exists_no_follow(&layout.marker)? {
        require_regular_file_no_follow(&layout.marker)?;
        fs::remove_file(&layout.marker)?;
        sync_parent_directory(&layout.marker)?;
        inject_fault(fault, ApprovalMigrationFaultPoint::MarkerRemoved)?;
    }
    Ok(())
}

pub async fn create_v0192_deauthorized_rollback_copy(
    verified_backup: &Path,
    destination: &Path,
) -> Result<()> {
    require_absent_no_follow(destination).context("rollback destination already exists")?;
    reject_reparse_or_symlink_ancestors(verified_backup)?;
    reject_reparse_or_symlink_ancestors(destination)?;
    checkpoint_closed_database(verified_backup).await?;
    ensure_no_live_sidecars(verified_backup)?;
    copy_and_sync(verified_backup, destination)?;
    let result = async {
        let pool = writable_pool(destination).await?;
        let mut transaction = pool.begin().await?;
        sqlx::query("DELETE FROM remembered_approval_decisions")
            .execute(&mut *transaction).await?;
        let now = OffsetDateTime::now_utc().format(&Rfc3339)?;
        sqlx::query("UPDATE approval_requests SET approval_state='DENIED', resolution_note='v0200_legacy_inactive', resolved_at=COALESCE(resolved_at, ?), updated_at=?, mcp_mutation=0, mcp_approval_binding_digest=NULL, mcp_approval_expires_at=NULL, mcp_approval_consumed_at=NULL WHERE approval_state IN ('PENDING','APPROVED') OR mcp_mutation != 0 OR mcp_approval_binding_digest IS NOT NULL OR mcp_approval_expires_at IS NOT NULL")
            .bind(&now).bind(&now).execute(&mut *transaction).await?;
        transaction.commit().await?;
        close_migration_pool(&pool).await?;
        integrity_check(destination, true).await?;
        ensure_no_live_sidecars(destination)
    }.await;
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}

/// No admission is opened until both the database and durable epoch file agree.
/// An interruption between their commits remains fenced and requires operator
/// recovery; neither a pre-M6 binary nor this binary may authorize that layout.
async fn upgrade_m3_presentation_epoch(directory: &Path) -> Result<()> {
    use zen_agent_domain::{
        ApprovalPresentationV1, GrantScope, RedactedApprovalSummary, SecurityDigest,
    };

    let epoch_path = directory.join(EPOCH_FILE);
    let epoch: EpochFile = read_bounded_json(&epoch_path, MAX_MARKER_BYTES)?;
    let pool = writable_pool(&directory.join(DATABASE_FILE)).await?;
    let mut connection = pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let result: Result<bool> = async {
        let metadata = sqlx::query("SELECT singleton, schema_revision, runtime_epoch, migration_state FROM approval_authority_metadata_v1")
            .fetch_all(&mut *connection).await?;
        if metadata.len() != 1 || metadata[0].get::<i64, _>("singleton") != 1
            || metadata[0].get::<i64, _>("schema_revision") != 1
            || metadata[0].get::<String, _>("runtime_epoch") != epoch.runtime_epoch
            || metadata[0].get::<String, _>("migration_state") != "COMPLETE" {
            bail!("partial or inconsistent approval presentation epoch");
        }
        if epoch.runtime_epoch == zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH {
            return Ok(false);
        }
        if epoch.runtime_epoch != "v0.20.0-m3" {
            bail!("unknown approval presentation epoch");
        }
        let now = OffsetDateTime::now_utc().format(&Rfc3339)?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let mut cursor = String::new();
        loop {
            let rows = sqlx::query("SELECT request_id, tool_name, execution_plan_digest, redacted_summary_json, candidate_grant_scope_json, created_at, lifecycle_state FROM scoped_approval_requests_v1 WHERE request_id > ? ORDER BY request_id LIMIT 256")
                .bind(&cursor).fetch_all(&mut *connection).await?;
            if rows.is_empty() { break; }
            for row in rows {
                let request_id: String = row.get("request_id");
                let raw: String = row.get("redacted_summary_json");
                if raw.len() > zen_agent_domain::MAX_APPROVAL_PRESENTATION_BYTES {
                    bail!("legacy approval presentation exceeds aggregate ceiling");
                }
                if let Ok(presentation) = serde_json::from_str::<ApprovalPresentationV1>(&raw) {
                    presentation.validate()?;
                    cursor = request_id;
                    continue;
                }
                let _: RedactedApprovalSummary = serde_json::from_str(&raw)
                    .context("invalid legacy approval presentation")?;
                let created = OffsetDateTime::parse(row.get::<&str, _>("created_at"), &Rfc3339)?;
                let candidate = row.get::<Option<String>, _>("candidate_grant_scope_json")
                    .map(|json| GrantScope::from_persistence_json(&json, created, &ttl)).transpose()?;
                let digest = SecurityDigest::parse(row.get::<String, _>("execution_plan_digest"))?;
                let presentation = ApprovalPresentationV1::from_exact_binding(
                    row.get::<&str, _>("tool_name"), &digest, candidate.as_ref(),
                )?;
                sqlx::query("UPDATE scoped_approval_requests_v1 SET redacted_summary_json=? WHERE request_id=?")
                    .bind(serde_json::to_string(&presentation)?).bind(&request_id).execute(&mut *connection).await?;
                let state: String = row.get("lifecycle_state");
                if matches!(state.as_str(), "PENDING" | "APPROVED") {
                    sqlx::query("UPDATE scoped_approval_requests_v1 SET lifecycle_state='STALE', effective_scope=NULL, reason_codes_json='[\"approval.presentation_revision_stale\"]', updated_at=? WHERE request_id=?")
                        .bind(&now).bind(&request_id).execute(&mut *connection).await?;
                    sqlx::query("INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at) SELECT ?,?,COALESCE(MAX(sequence_no),-1)+1,'STALE','{\"reason_code\":\"approval.presentation_revision_stale\"}',? FROM approval_audit_events_v1 WHERE request_id=?")
                        .bind(uuid::Uuid::new_v4().to_string()).bind(&request_id).bind(&now).bind(&request_id).execute(&mut *connection).await?;
                }
                let revoked = sqlx::query("UPDATE approval_grants_v1 SET grant_state='REVOKED',revoked_at=?,revocation_actor='system.migration',revocation_note='approval.presentation_revision_stale',updated_at=? WHERE source_request_id=? AND grant_state='ACTIVE'")
                    .bind(&now).bind(&now).bind(&request_id).execute(&mut *connection).await?;
                if revoked.rows_affected() > 0 {
                    sqlx::query("INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at) SELECT ?,?,COALESCE(MAX(sequence_no),-1)+1,'GRANT_REVOKED','{\"reason_code\":\"approval.presentation_revision_stale\"}',? FROM approval_audit_events_v1 WHERE request_id=?")
                        .bind(uuid::Uuid::new_v4().to_string()).bind(&request_id).bind(&now).bind(&request_id).execute(&mut *connection).await?;
                }
                cursor = request_id;
            }
        }
        sqlx::query("CREATE TABLE approval_authority_metadata_m6(singleton INTEGER PRIMARY KEY CHECK(singleton=1),schema_revision INTEGER NOT NULL CHECK(schema_revision=1),runtime_epoch TEXT NOT NULL CHECK(runtime_epoch='v0.20.0-m6'),migration_state TEXT NOT NULL CHECK(migration_state IN ('STAGED','ACTIVE','COMPLETE')),upgraded_at TEXT NOT NULL); INSERT INTO approval_authority_metadata_m6 SELECT singleton,schema_revision,'v0.20.0-m6',migration_state,upgraded_at FROM approval_authority_metadata_v1; DROP TABLE approval_authority_metadata_v1; ALTER TABLE approval_authority_metadata_m6 RENAME TO approval_authority_metadata_v1;")
            .execute(&mut *connection).await?;
        Ok(true)
    }.await;
    match result {
        Ok(changed) => {
            sqlx::query("COMMIT").execute(&mut *connection).await?;
            drop(connection);
            pool.close().await;
            if changed {
                let temporary = directory.join("epoch-v0200.json.m6-upgrade.tmp");
                write_epoch(&temporary)?;
                replace_file(&temporary, &epoch_path)?;
                sync_parent_directory(&epoch_path)?;
            }
            Ok(())
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
            drop(connection);
            pool.close().await;
            Err(error)
        }
    }
}

/// Locate existing ownership evidence without running schema/migration writes.
pub(super) async fn ownership_check_database_path(configured: &Path) -> Result<PathBuf> {
    let layout = Layout::new(configured)?;
    if layout.source.is_dir() {
        validate_fenced_layout(&layout.source).await?;
        let epoch: EpochFile =
            read_bounded_json(&layout.source.join(EPOCH_FILE), MAX_MARKER_BYTES)?;
        anyhow::ensure!(
            epoch.runtime_epoch == zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH,
            "team.migration_required: approval epoch upgrade required"
        );
        Ok(layout.source.join(DATABASE_FILE))
    } else {
        require_regular_file_no_follow(&layout.source)?;
        Ok(layout.source)
    }
}

pub(crate) async fn connect_fenced_pool(
    configured_path: &Path,
    ttl_policy: &ApprovalTtlPolicy,
) -> Result<SqliteApprovalAuthorityStore> {
    let directory = absolute_normalized(configured_path)?;
    validate_fenced_layout(&directory).await?;
    let epoch: EpochFile = read_bounded_json(&directory.join(EPOCH_FILE), MAX_MARKER_BYTES)?;
    if epoch.runtime_epoch != zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH {
        bail!("approval presentation migration required before admission");
    }
    let database = directory.join(DATABASE_FILE);
    let pool = writable_pool(&database).await?;
    let metadata = sqlx::query("SELECT schema_revision, runtime_epoch, migration_state FROM approval_authority_metadata_v1 WHERE singleton=1")
        .fetch_one(&pool).await?;
    if metadata.get::<i64, _>("schema_revision") != 1
        || metadata.get::<String, _>("runtime_epoch")
            != zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH
        || metadata.get::<String, _>("migration_state") != "COMPLETE"
    {
        pool.close().await;
        bail!("fenced approval authority metadata mismatch");
    }
    schema::apply_v0200_authority_schema(&pool).await?;
    Ok(SqliteApprovalAuthorityStore::from_fenced_pool(
        pool,
        ttl_policy.clone(),
    ))
}

async fn validate_fenced_layout(directory: &Path) -> Result<()> {
    reject_reparse_or_symlink_ancestors(directory)?;
    require_directory_no_follow(directory)
        .context("v0.20 approval authority requires a fenced directory")?;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == DATABASE_FILE || name == EPOCH_FILE {
            continue;
        }
        let name_text = name.to_string_lossy();
        if matches!(
            name_text.as_ref(),
            "runtime-v0200.sqlite3-wal" | "runtime-v0200.sqlite3-shm"
        ) && entry.file_type()?.is_file()
        {
            continue;
        }
        bail!("unexpected file in fenced approval directory: {name_text}");
    }
    let database = directory.join(DATABASE_FILE);
    let epoch_path = directory.join(EPOCH_FILE);
    require_regular_file_no_follow(&database).context("incomplete fenced approval directory")?;
    require_regular_file_no_follow(&epoch_path).context("incomplete fenced approval directory")?;
    let epoch: EpochFile = read_bounded_json(&epoch_path, MAX_MARKER_BYTES)?;
    if epoch.schema_revision != 1
        || !matches!(epoch.runtime_epoch.as_str(), "v0.20.0-m3" | "v0.20.0-m6")
        || epoch.database_file != DATABASE_FILE
    {
        bail!("fenced approval epoch file mismatch");
    }
    // Fenced databases may have live WAL sidecars. Immutable reads ignore WAL
    // and locking, so they can inspect an obsolete/inconsistent database image.
    integrity_check_with_options(&database, true, false).await
}

fn outcome(
    layout: &Layout,
    kind: ApprovalMigrationKind,
    backup: Option<PathBuf>,
) -> ApprovalMigrationOutcome {
    ApprovalMigrationOutcome {
        kind,
        fenced_directory: layout.source.clone(),
        database_path: layout.source.join(DATABASE_FILE),
        backup_path: backup,
    }
}

// These migration pools own exactly one connection. SQLx may still be returning it
// asynchronously after commit. Reacquire it and wait for the SQLite worker to exit
// before checking WAL files, copying the database or publishing a new fence.
async fn close_migration_pool(pool: &SqlitePool) -> Result<()> {
    pool.acquire().await?.close().await?;
    pool.close().await;
    Ok(())
}

async fn writable_pool(path: &Path) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str(&sqlite_url(path))?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(30));
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(30))
        .connect_with(options)
        .await?)
}

pub(crate) async fn read_only_pool(path: &Path, max_connections: u32) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str(&sqlite_url(path))?
        .create_if_missing(false)
        .read_only(true)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(15));
    Ok(SqlitePoolOptions::new()
        .max_connections(max_connections.clamp(1, 16))
        .acquire_timeout(Duration::from_secs(15))
        .connect_with(options)
        .await?)
}

async fn checkpoint_closed_database(path: &Path) -> Result<()> {
    require_regular_file_no_follow(path).context("SQLite source is not a regular file")?;
    let options = SqliteConnectOptions::from_str(&sqlite_url(path))?
        .create_if_missing(false)
        .busy_timeout(Duration::from_secs(1));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&pool)
        .await?;
    close_migration_pool(&pool).await
}

async fn integrity_check(path: &Path, read_only: bool) -> Result<()> {
    integrity_check_with_options(path, read_only, read_only).await
}

async fn integrity_check_with_options(path: &Path, read_only: bool, immutable: bool) -> Result<()> {
    let options = SqliteConnectOptions::from_str(&sqlite_url(path))?
        .create_if_missing(false)
        .read_only(read_only)
        .immutable(immutable);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    let result: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await?;
    close_migration_pool(&pool).await?;
    if result != "ok" {
        bail!("SQLite integrity_check failed: {result}");
    }
    Ok(())
}

fn marker_for(
    layout: &Layout,
    phase: MigrationPhase,
    source_sha256: String,
    staged_sha256: Option<String>,
) -> MigrationMarker {
    MigrationMarker {
        phase,
        source_path: path_text(&layout.source),
        pending_backup_path: path_text(&layout.pending),
        final_backup_path: path_text(&layout.backup),
        staged_database_path: path_text(&layout.stage),
        fenced_directory_path: path_text(&layout.source),
        source_sha256,
        staged_sha256,
    }
}

fn validate_marker_paths(layout: &Layout, marker: &MigrationMarker) -> Result<()> {
    let expected = marker_for(
        layout,
        marker.phase,
        marker.source_sha256.clone(),
        marker.staged_sha256.clone(),
    );
    if marker.source_path != expected.source_path
        || marker.pending_backup_path != expected.pending_backup_path
        || marker.final_backup_path != expected.final_backup_path
        || marker.staged_database_path != expected.staged_database_path
        || marker.fenced_directory_path != expected.fenced_directory_path
    {
        bail!("migration marker path mismatch");
    }
    Ok(())
}

fn write_marker(path: &Path, marker: &MigrationMarker) -> Result<()> {
    let bytes = serde_json::to_vec(marker)?;
    if bytes.len() as u64 > MAX_MARKER_BYTES {
        bail!("migration marker exceeds bounded size");
    }
    let temporary = sibling(path, ".tmp");
    require_absent_no_follow(&temporary)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    replace_file(&temporary, path)?;
    sync_parent_directory(path)?;
    Ok(())
}

fn read_marker(path: &Path) -> Result<MigrationMarker> {
    read_bounded_json(path, MAX_MARKER_BYTES)
}

fn read_bounded_json<T: for<'de> Deserialize<'de>>(path: &Path, max: u64) -> Result<T> {
    let metadata = require_regular_file_no_follow(path)?;
    if metadata.len() > max {
        bail!("bounded JSON file is too large");
    }
    let bytes = fs::read(path)?;
    require_regular_file_no_follow(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn write_epoch(path: &Path) -> Result<()> {
    let bytes = serde_json::to_vec(&EpochFile {
        schema_revision: 1,
        runtime_epoch: zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH.to_owned(),
        database_file: DATABASE_FILE.to_owned(),
    })?;
    require_absent_no_follow(path)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    sync_parent_directory(path)?;
    Ok(())
}

fn reject_unexpected_artifacts(layout: &Layout) -> Result<()> {
    for path in [
        &layout.pending,
        &layout.backup,
        &layout.stage,
        &layout.fresh_stage_dir,
    ] {
        require_absent_no_follow(path)
            .with_context(|| format!("approval migration path collision: {}", path.display()))?;
    }
    Ok(())
}

fn ensure_no_live_sidecars(path: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{}", path.display(), suffix));
        if sidecar.exists() {
            if fs::metadata(&sidecar)?.len() != 0 {
                bail!(
                    "live SQLite sidecar prevents migration: {}",
                    sidecar.display()
                );
            }
            fs::remove_file(&sidecar)?;
        }
    }
    Ok(())
}

fn copy_and_sync(source: &Path, destination: &Path) -> Result<()> {
    require_regular_file_no_follow(source)?;
    require_absent_no_follow(destination)?;
    fs::copy(source, destination)?;
    require_regular_file_no_follow(destination)?;
    OpenOptions::new()
        .write(true)
        .open(destination)?
        .sync_all()?;
    sync_parent_directory(destination)?;
    Ok(())
}

fn require_hash(path: &Path, expected: &str) -> Result<()> {
    if hash_file(path)? != expected {
        bail!("migration artifact hash mismatch: {}", path.display());
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<String> {
    require_regular_file_no_follow(path)?;
    let bytes = fs::read(path)?;
    require_regular_file_no_follow(path)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn legacy_identity_digest(id: &str, profile: &str, pattern: &str, decision: &str) -> String {
    let input = format!("legacy-approval-v1\0{id}\0{profile}\0{pattern}\0{decision}");
    format!("sha256:{:x}", Sha256::digest(input.as_bytes()))
}

fn sqlite_url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", path.display(), suffix))
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn absolute_normalized(path: &Path) -> Result<PathBuf> {
    Ok(std::path::absolute(path)?)
}

fn path_exists_no_follow(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn reject_existing_link_or_reparse(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() || is_windows_reparse_point(&metadata) {
        bail!("symlink or reparse path is not allowed: {}", path.display());
    }
    Ok(metadata)
}

fn require_regular_file_no_follow(path: &Path) -> Result<fs::Metadata> {
    let metadata = reject_existing_link_or_reparse(path)?;
    if !metadata.is_file() {
        bail!("regular file required: {}", path.display());
    }
    Ok(metadata)
}

fn require_directory_no_follow(path: &Path) -> Result<fs::Metadata> {
    let metadata = reject_existing_link_or_reparse(path)?;
    if !metadata.is_dir() {
        bail!("directory required: {}", path.display());
    }
    Ok(metadata)
}

fn require_absent_no_follow(path: &Path) -> Result<()> {
    if path_exists_no_follow(path)? {
        reject_existing_link_or_reparse(path)?;
        bail!("path must be absent: {}", path.display());
    }
    Ok(())
}

fn recover_marker_temporary(layout: &Layout) -> Result<()> {
    let temporary = sibling(&layout.marker, ".tmp");
    if !path_exists_no_follow(&temporary)? {
        return Ok(());
    }
    let marker: MigrationMarker = read_bounded_json(&temporary, MAX_MARKER_BYTES)
        .context("invalid temporary migration marker")?;
    validate_marker_paths(layout, &marker)?;
    if path_exists_no_follow(&layout.marker)? {
        require_regular_file_no_follow(&layout.marker)?;
    }
    replace_file(&temporary, &layout.marker)?;
    sync_parent_directory(&layout.marker)
}

#[cfg(unix)]
fn sync_parent_directory(path: &Path) -> Result<()> {
    let parent = path.parent().context("migration path has no parent")?;
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(windows)]
fn sync_parent_directory(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    require_regular_file_no_follow(source)?;
    if path_exists_no_follow(destination)? {
        require_regular_file_no_follow(destination)?;
    }
    fs::rename(source, destination)?;
    Ok(())
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    require_regular_file_no_follow(source)?;
    if path_exists_no_follow(destination)? {
        require_regular_file_no_follow(destination)?;
    }
    let source_wide: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination_wide: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let succeeded = unsafe {
        MoveFileExW(
            source_wide.as_ptr(),
            destination_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if succeeded == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

fn reject_reparse_or_symlink_ancestors(path: &Path) -> Result<()> {
    let mut cursor = Some(path);
    while let Some(component) = cursor {
        if component.exists() {
            let metadata = fs::symlink_metadata(component)?;
            if metadata.file_type().is_symlink() || is_windows_reparse_point(&metadata) {
                bail!(
                    "symlink or reparse component is not allowed: {}",
                    component.display()
                );
            }
        }
        cursor = component.parent();
    }
    Ok(())
}

#[cfg(windows)]
fn is_windows_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_windows_reparse_point(_metadata: &fs::Metadata) -> bool {
    false
}
