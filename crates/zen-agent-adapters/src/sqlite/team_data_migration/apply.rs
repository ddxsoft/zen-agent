use super::{
    claims, immutable_files, quote, reject_links, row_digest, scan_files, TeamDataScanReport,
    TeamDataScanSources, TeamDataSourceItem,
};
use crate::SqliteRuntimeStateStore;
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection, SqlitePool};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use zen_agent_domain::TeamAuditEvent;

/// Both roots are explicit, disjoint copies; the backup is independently rescanned.
pub struct TeamDataApplyGuard {
    pub upgrade_root: PathBuf,
    pub backup_root: PathBuf,
    pub backup_sources: TeamDataScanSources,
    pub backup_report: TeamDataScanReport,
}
impl SqliteRuntimeStateStore {
    pub async fn apply_team_data(
        &self,
        sources: &TeamDataScanSources,
        report: &TeamDataScanReport,
        guard: &TeamDataApplyGuard,
    ) -> Result<()> {
        let (core_path, access_path) = validate_copy(sources, report, guard).await?;
        let attached: String = sqlx::query("PRAGMA database_list")
            .fetch_one(&self.pool)
            .await?
            .try_get("file")?;
        ensure!(
            std::fs::canonicalize(attached)? == core_path,
            "team.data.database_mismatch"
        );
        let access = if let Some(path) = access_path {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new()
                        .filename(path)
                        .create_if_missing(false)
                        .foreign_keys(true),
                )
                .await?;
            sqlx::raw_sql(include_str!("../../mobile_access/team_data_migration.sql"))
                .execute(&pool)
                .await?;
            for sql in [
                "SELECT EXISTS(SELECT 1 FROM message_admissions WHERE execution_blocked=1 OR status IN ('queued','running','awaiting_approval','cancelling'))",
                "SELECT EXISTS(SELECT 1 FROM outputs WHERE phase NOT IN ('ready','failed','cancelled','interrupted'))",
                "SELECT EXISTS(SELECT 1 FROM document_exports WHERE execution_blocked=1 OR reserved_bytes!=0 OR phase NOT IN ('ready','failed','cancelled','interrupted'))",
            ] {let active:bool=sqlx::query_scalar(sql).fetch_one(&pool).await?;ensure!(!active,"team.data.runtime_recovery_required");}
            Some(pool)
        } else {
            None
        };
        // The durable core gate is set before any access-library mutation.
        sqlx::query("INSERT INTO team_data_migration_control VALUES(1,1) ON CONFLICT(singleton) DO UPDATE SET active=1").execute(&self.pool).await?;
        if let Some(pool) = &access {
            sqlx::query("INSERT INTO team_data_migration_barrier VALUES(1,1) ON CONFLICT(singleton) DO UPDATE SET active=1").execute(pool).await?;
        }
        let result=async {
            for indexes in claims::aggregates(&report.items) {
                let rows=indexes.iter().map(|i|&report.items[*i]).collect::<Vec<_>>();
                let first=rows[0];
                let issue=sqlx::query("SELECT * FROM team_data_migration_issues WHERE source_item_id=?").bind(&first.source_item_id).fetch_optional(&self.pool).await?;
                let Some(issue)=issue else {
                    ensure!(rows.iter().all(|i|matches!(i.classification.as_str(),"current_owner"|"current_project")),"team.data.proposal_required");
                    continue;
                };
                let state:String=issue.try_get("state")?;
                if state=="quarantined" || state=="proposed" {continue;}
                let target:String=issue.try_get::<Option<String>,_>("target_user_id")?.context("team.data.target_required")?;
                let aggregate:String=issue.try_get("aggregate_id")?;
                let digest:String=issue.try_get("aggregate_sha256")?;
                ensure!(claims::aggregate_digest(&rows,report)?==digest,"team.data.source_changed");
                let mut tx=self.pool.begin_with("BEGIN IMMEDIATE").await?;
                let enabled:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_users WHERE user_id=? AND enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000')").bind(&target).fetch_one(&mut *tx).await?;
                ensure!(enabled,"team.data.target_disabled");
                let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM team_data_migration_issues WHERE aggregate_id=? AND aggregate_sha256=? AND target_user_id=? AND state=?").bind(&aggregate).bind(&digest).bind(&target).bind(&state).fetch_one(&mut *tx).await?;
                ensure!(count as usize==rows.len(),"team.data.aggregate_changed");
                for item in &rows {
                    let expected:Option<String>=sqlx::query_scalar("SELECT source_sha256 FROM team_data_migration_issues WHERE source_item_id=? AND source_database=? AND source_table=? AND source_row_id=?")
                        .bind(&item.source_item_id).bind(item.database.to_string_lossy().as_ref()).bind(&item.table).bind(&item.row_id).fetch_optional(&mut *tx).await?;
                    ensure!(expected.as_ref()==Some(&item.source_sha256),"team.data.source_changed");
                }
                if issue.try_get::<Option<String>,_>("claim_id")?.is_some() && state!="complete" {
                    ensure!(issue.try_get::<Option<String>,_>("confirmed_by")?.as_ref()==Some(&target)
                        && issue.try_get::<Option<i64>,_>("expires_at")?.is_some_and(|t|t>time::OffsetDateTime::now_utc().unix_timestamp()),"team.data.confirmation_required");
                }else if state!="complete" {
                    verify_proof(&mut tx,&rows,&target).await?;
                }
                if state!="complete" {verify_identity_snapshot(&mut tx,report,&core_path).await?;}
                let operation=uuid::Uuid::new_v4().to_string();
                if state!="complete" {
                    sqlx::query("UPDATE team_data_migration_issues SET state='applying' WHERE aggregate_id=?").bind(&aggregate).execute(&mut *tx).await?;
                    audit(&mut tx,&target,&aggregate,&digest,&first.source_item_id,&operation,"intent").await?;
                }
                tx.commit().await?;
                let applied=async {
                    if let Some(pool)=&access {
                        for item in rows.iter().filter(|i|i.database!=core_path) {
                            apply_access(pool,item,&digest,&target).await?;
                        }
                    }
                    apply_core(self,&rows,&core_path,&target,&aggregate,&digest,&operation,state=="complete").await
                }.await;
                if let Err(error)=applied {
                    let mut tx=self.pool.begin_with("BEGIN IMMEDIATE").await?;
                    audit(&mut tx,&target,&aggregate,&digest,&first.source_item_id,&operation,"needs_review").await?;
                    tx.commit().await?;
                    return Err(error);
                }
            }
            let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_data_migration_issues WHERE state!='complete')").fetch_one(&self.pool).await?;
            ensure!(!pending,"team.data.unresolved_claims");
            let gate=SqliteRuntimeStateStore::inspect_team_open_gate(&sources.runtime_database).await?;
            ensure!(gate.issues.iter().all(|i|i.table=="team_data_migration_control" && i.reason=="migration.finalization_pending"),"team.data.open_gate_unresolved");
            // Every database now contains verified final rows. Release access first;
            // a crash here still leaves the ordinary core startup gate closed.
            if let Some(pool)=&access {sqlx::query("UPDATE team_data_migration_barrier SET active=0 WHERE singleton=1").execute(pool).await?;}
            sqlx::query("UPDATE team_data_migration_control SET active=0 WHERE singleton=1").execute(&self.pool).await?;
            Ok(())
        }.await;
        if let Some(pool) = access {
            pool.close().await;
        }
        result
    }
}

pub(super) fn contained(path: &Path, root: &Path) -> Result<PathBuf> {
    ensure!(
        !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir)),
        "team.data.path_not_copied"
    );
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while !existing.try_exists()? {
        missing.push(
            existing
                .file_name()
                .context("team.data.path_not_copied")?
                .to_os_string(),
        );
        existing = existing
            .parent()
            .context("team.data.path_not_copied")?
            .into();
    }
    reject_links(&existing)?;
    let mut resolved = std::fs::canonicalize(existing)?;
    for part in missing.into_iter().rev() {
        resolved.push(part);
    }
    ensure!(resolved.starts_with(root), "team.data.path_not_copied");
    if resolved.is_file() {
        single_link(&resolved)?;
    }
    Ok(resolved)
}
fn single_link(path: &Path) -> Result<()> {
    let file = std::fs::File::open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            file.metadata()?.nlink() == 1,
            "team.data.linked_copy_denied"
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        ensure!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } != 0,
            "team.data.copy_identity_unavailable"
        );
        ensure!(
            unsafe { info.assume_init() }.nNumberOfLinks == 1,
            "team.data.linked_copy_denied"
        );
    }
    Ok(())
}
fn runtime_path(sources: &TeamDataScanSources) -> Result<PathBuf> {
    reject_links(&sources.runtime_database)?;
    let path = if sources.runtime_database.is_dir() {
        sources.runtime_database.join("runtime-v0200.sqlite3")
    } else {
        sources.runtime_database.clone()
    };
    reject_links(&path)?;
    Ok(std::fs::canonicalize(path)?)
}
async fn validate_copy(
    sources: &TeamDataScanSources,
    report: &TeamDataScanReport,
    guard: &TeamDataApplyGuard,
) -> Result<(PathBuf, Option<PathBuf>)> {
    reject_links(&guard.upgrade_root)?;
    reject_links(&guard.backup_root)?;
    let upgrade = std::fs::canonicalize(&guard.upgrade_root)?;
    let backup = std::fs::canonicalize(&guard.backup_root)?;
    ensure!(
        !upgrade.starts_with(&backup) && !backup.starts_with(&upgrade),
        "team.data.independent_backup_required"
    );
    ensure!(
        report.format_revision == 1 && report.issues.is_empty(),
        "team.data.inventory_unresolved"
    );
    let core = runtime_path(sources)?;
    contained(&core, &upgrade)?;
    let core_pool = super::read_pool(&core).await?;
    let session_paths = sqlx::query("SELECT authorization_root,working_directory FROM sessions")
        .fetch_all(&core_pool)
        .await?;
    core_pool.close().await;
    for row in session_paths {
        for column in ["authorization_root", "working_directory"] {
            if let Some(path) = super::string(&row, column).filter(|s| !s.trim().is_empty()) {
                ensure!(Path::new(&path).is_absolute(), "team.data.path_not_copied");
                contained(Path::new(&path), &upgrade)?;
            }
        }
    }
    let access = sources
        .access_database
        .as_ref()
        .map(std::fs::canonicalize)
        .transpose()?;
    if let Some(path) = &access {
        reject_links(path)?;
        contained(path, &upgrade)?;
        ensure!(*path != core, "team.data.distinct_databases_required");
    }
    let expected_paths = report
        .databases
        .iter()
        .map(|d| d.path.clone())
        .collect::<BTreeSet<_>>();
    let actual_paths = std::iter::once(core.clone())
        .chain(access.iter().cloned())
        .collect::<BTreeSet<_>>();
    ensure!(
        expected_paths == actual_paths,
        "team.data.database_mismatch"
    );
    for path in &actual_paths {
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            let sidecar = PathBuf::from(name);
            if sidecar.try_exists()? {
                contained(&sidecar, &upgrade)?;
            }
        }
    }
    let mut actual_files = report.clone();
    actual_files.file_roots.clear();
    for root in &report.file_roots {
        contained(&root.path, &upgrade)?;
        scan_files(&root.path, &mut actual_files)?;
    }
    ensure!(
        immutable_files(report) == immutable_files(&actual_files),
        "team.data.file_changed"
    );
    for (path, _, _) in immutable_files(report) {
        contained(&path, &upgrade)?;
    }
    for item in &report.items {
        contained(&item.database, &upgrade)?;
    }
    let saved = super::scan_team_data_backup(&guard.backup_sources, &upgrade, &backup).await?;
    let saved = claims::validate_actual_report(saved, &guard.backup_report)?;
    for db in &saved.databases {
        contained(&db.path, &backup)?;
        let pool = super::read_pool(&db.path).await?;
        let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
            .fetch_one(&pool)
            .await?;
        pool.close().await;
        ensure!(integrity == "ok", "team.data.backup_integrity");
    }
    for root in &saved.file_roots {
        contained(&root.path, &backup)?;
    }
    for (path, _, _) in immutable_files(&saved) {
        contained(&path, &backup)?;
    }
    // A restorable backup also includes IAM, quota and other retained tables,
    // not just the private records eligible for ownership changes.
    let tables = |report: &TeamDataScanReport, root: &Path| -> Result<BTreeSet<_>> {
        report
            .databases
            .iter()
            .flat_map(|db| {
                db.tables
                    .iter()
                    .filter(|table| !table.name.starts_with("team_data_migration_"))
                    .map(move |table| (db, table))
            })
            .map(|(db, table)| {
                Ok((
                    db.path.strip_prefix(root)?.to_path_buf(),
                    table.name.clone(),
                    table.rows,
                    table.sha256.clone(),
                    table.status.clone(),
                ))
            })
            .collect()
    };
    ensure!(
        tables(report, &upgrade)? == tables(&saved, &backup)?,
        "team.data.backup_mismatch"
    );
    let source_rows = report
        .items
        .iter()
        .map(|i| {
            Ok((
                i.database.strip_prefix(&upgrade)?.to_path_buf(),
                i.table.clone(),
                i.row_id.clone(),
                i.source_sha256.clone(),
            ))
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let backup_rows = saved
        .items
        .iter()
        .map(|i| {
            Ok((
                i.database.strip_prefix(&backup)?.to_path_buf(),
                i.table.clone(),
                i.row_id.clone(),
                i.source_sha256.clone(),
            ))
        })
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(source_rows == backup_rows, "team.data.backup_mismatch");
    let source_files = immutable_files(report)
        .into_iter()
        .map(|(p, n, h)| Ok((p.strip_prefix(&upgrade)?.to_path_buf(), n, h)))
        .collect::<Result<BTreeSet<_>>>()?;
    let backup_files = immutable_files(&saved)
        .into_iter()
        .map(|(p, n, h)| Ok((p.strip_prefix(&backup)?.to_path_buf(), n, h)))
        .collect::<Result<BTreeSet<_>>>()?;
    ensure!(source_files == backup_files, "team.data.backup_mismatch");
    Ok((core, access))
}

async fn locate(
    conn: &mut SqliteConnection,
    item: &TeamDataSourceItem,
) -> Result<(String, Vec<String>, Vec<String>, bool)> {
    let columns = sqlx::query(&format!("PRAGMA table_info({})", quote(&item.table)))
        .fetch_all(&mut *conn)
        .await?;
    ensure!(!columns.is_empty(), "team.data.schema_changed");
    let names = columns
        .iter()
        .map(|r| r.try_get::<String, _>("name"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut primary = columns
        .iter()
        .filter_map(|r| {
            let rank = r.get::<i64, _>("pk");
            (rank > 0).then(|| (rank, r.get::<String, _>("name")))
        })
        .collect::<Vec<_>>();
    primary.sort();
    let rowid = primary.is_empty();
    let (predicate, values) = if rowid {
        ("rowid=?".to_string(), vec![item.row_id.clone()])
    } else {
        let values: Vec<String> = serde_json::from_str(&item.row_id)?;
        ensure!(values.len() == primary.len(), "team.data.schema_changed");
        (
            primary
                .iter()
                .map(|(_, n)| format!("{}=?", quote(n)))
                .collect::<Vec<_>>()
                .join(" AND "),
            values,
        )
    };
    Ok((predicate, values, names, rowid))
}
async fn read_row(
    conn: &mut SqliteConnection,
    item: &TeamDataSourceItem,
) -> Result<sqlx::sqlite::SqliteRow> {
    let (predicate, values, _, rowid) = locate(conn, item).await?;
    let sql = format!(
        "SELECT {} FROM {} WHERE {predicate}",
        if rowid {
            "rowid AS __scan_rowid,*"
        } else {
            "*"
        },
        quote(&item.table)
    );
    let mut query = sqlx::query(&sql);
    for value in &values {
        query = query.bind(value);
    }
    query
        .fetch_optional(conn)
        .await?
        .context("team.data.source_missing")
}
async fn update_row(
    conn: &mut SqliteConnection,
    item: &TeamDataSourceItem,
    assignments: &str,
    arguments: &[&str],
) -> Result<()> {
    let (predicate, values, _, _) = locate(conn, item).await?;
    let sql = format!(
        "UPDATE {} SET {assignments} WHERE {predicate}",
        quote(&item.table)
    );
    let mut query = sqlx::query(&sql);
    for value in arguments {
        query = query.bind(*value);
    }
    for value in &values {
        query = query.bind(value);
    }
    ensure!(
        query.execute(conn).await?.rows_affected() == 1,
        "team.data.source_missing"
    );
    Ok(())
}
async fn verify_identity_snapshot(
    conn: &mut SqliteConnection,
    report: &TeamDataScanReport,
    core: &Path,
) -> Result<()> {
    let expected = report
        .databases
        .iter()
        .find(|db| db.path == core)
        .and_then(|db| {
            db.tables
                .iter()
                .find(|table| table.name == "team_user_identities")
        })
        .and_then(|table| table.sha256.as_deref())
        .context("team.data.identity_snapshot_required")?;
    let schema: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name='team_user_identities'",
    )
    .fetch_one(&mut *conn)
    .await?;
    let mut digest = Sha256::new();
    digest.update(schema.as_bytes());
    let mut offset = 0i64;
    loop {
        let rows=sqlx::query("SELECT * FROM team_user_identities ORDER BY provider,external_user_id LIMIT 16 OFFSET ?").bind(offset).fetch_all(&mut *conn).await?;
        if rows.is_empty() {
            break;
        }
        offset += rows.len() as i64;
        for row in rows {
            digest.update(row_digest(&row)?.0.as_bytes());
        }
    }
    ensure!(
        format!("{:x}", digest.finalize()) == expected,
        "team.data.identity_mapping_changed"
    );
    Ok(())
}

async fn verify_proof(
    conn: &mut SqliteConnection,
    rows: &[&TeamDataSourceItem],
    target: &str,
) -> Result<()> {
    let identities = sqlx::query(
        "SELECT external_user_id,user_id FROM team_user_identities WHERE provider='legacy_owner'",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut proved = rows
        .iter()
        .any(|i| i.table == "sessions" && i.owner_id.as_deref() == Some(target));
    for item in rows.iter().filter(|i| i.owner_proof_valid) {
        let Some(owner) = &item.legacy_owner else {
            continue;
        };
        let tuple = [owner.issuer(), owner.subject(), owner.instance_id()];
        let mut users = BTreeSet::new();
        for identity in &identities {
            let raw: String = identity.try_get("external_user_id")?;
            if serde_json::from_str::<[String; 3]>(&raw)
                .is_ok_and(|t| [t[0].as_str(), t[1].as_str(), t[2].as_str()] == tuple)
            {
                users.insert(identity.get::<String, _>("user_id"));
            }
        }
        ensure!(
            users.len() == 1 && users.contains(target),
            "team.data.proof_changed"
        );
        proved = true;
    }
    ensure!(proved, "team.data.proof_changed");
    Ok(())
}
async fn audit(
    conn: &mut SqliteConnection,
    target: &str,
    aggregate: &str,
    digest: &str,
    source: &str,
    operation: &str,
    status: &str,
) -> Result<()> {
    let mut event = TeamAuditEvent::new(None, "team.data.apply")?;
    event.on_behalf_of_user_id = Some(target.into());
    event.candidate_id = Some(aggregate.into());
    event.call_digest = Some(digest.into());
    event.artifact_id = Some(source.into());
    event.execution_status = Some(status.into());
    event.dedup_key = Some(format!(
        "operation:migration:{operation}:{}",
        if status == "intent" {
            "intent"
        } else {
            "outcome"
        }
    ));
    crate::sqlite::team_audit::append_team_audit_in_tx(conn, &event).await
}
async fn apply_access(
    pool: &SqlitePool,
    item: &TeamDataSourceItem,
    digest: &str,
    target: &str,
) -> Result<()> {
    ensure!(
        matches!(
            item.table.as_str(),
            "session_owners"
                | "artifacts"
                | "outputs"
                | "document_exports"
                | "document_export_blobs"
        ),
        "team.data.unsupported_source"
    );
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = read_row(&mut tx, item).await?;
    let actual = row_digest(&row)?.0;
    let progress = sqlx::query("SELECT * FROM team_data_migration_progress WHERE source_item_id=?")
        .bind(&item.source_item_id)
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(progress) = progress {
        ensure!(
            progress.try_get::<String, _>("aggregate_sha256")? == digest
                && progress.try_get::<String, _>("target_user_id")? == target
                && progress.try_get::<String, _>("source_after_sha256")? == actual,
            "team.data.source_changed"
        );
    } else {
        ensure!(actual == item.source_sha256, "team.data.source_changed");
        if matches!(
            item.table.as_str(),
            "artifacts" | "outputs" | "document_exports"
        ) {
            update_row(&mut tx, item, "user_id=?", &[target]).await?;
        }
        let after = row_digest(&read_row(&mut tx, item).await?)?.0;
        sqlx::query("INSERT INTO team_data_migration_progress VALUES(?,?,?,?)")
            .bind(&item.source_item_id)
            .bind(digest)
            .bind(target)
            .bind(after)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
async fn workspace(
    conn: &mut SqliteConnection,
    id: &str,
    target: &str,
    project: Option<&str>,
) -> Result<()> {
    if let Some(project) = project {
        let member:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.user_id=? AND m.project_id=? AND p.enabled=1)").bind(target).bind(project).fetch_one(&mut *conn).await?;
        ensure!(member, "team.data.project_membership_required");
    }
    let existing = sqlx::query("SELECT * FROM team_workspaces WHERE workspace_id=?")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    if let Some(existing) = existing {
        let owner: String = existing.try_get("owner_id")?;
        ensure!(
            (owner == target || owner == "00000000-0000-0000-0000-000000000000")
                && existing
                    .try_get::<Option<String>, _>("project_id")?
                    .as_deref()
                    == project
                && existing.try_get::<i64, _>("archived")? == 0,
            "team.data.workspace_conflict"
        );
        sqlx::query("UPDATE team_workspaces SET owner_id=?,is_default=CASE WHEN owner_id=? THEN is_default ELSE 0 END WHERE workspace_id=?").bind(target).bind(target).bind(id).execute(&mut *conn).await?;
    } else {
        sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,project_id,name,created_at,updated_at) VALUES(?,?,?,'保留的工作区',strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'))").bind(id).bind(target).bind(project).execute(&mut *conn).await?;
    }
    Ok(())
}
async fn fence(conn: &mut SqliteConnection, session: &str) -> Result<()> {
    // Same terminal states and grant-revocation evidence as governance fencing.
    sqlx::query("INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at) SELECT lower(hex(randomblob(16))),r.request_id,COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),'GRANT_REVOKED','{}',strftime('%Y-%m-%dT%H:%M:%fZ','now') FROM scoped_approval_requests_v1 r JOIN approval_grants_v1 g ON g.source_request_id=r.request_id WHERE r.session_id=? AND g.grant_state='ACTIVE'").bind(session).execute(&mut *conn).await?;
    sqlx::query("UPDATE approval_grants_v1 SET grant_state='REVOKED',revoked_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),revocation_actor='system.migration',revocation_note='ownership_migrated',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE grant_state='ACTIVE' AND source_request_id IN (SELECT request_id FROM scoped_approval_requests_v1 WHERE session_id=?)").bind(session).execute(&mut *conn).await?;
    sqlx::query("INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at) SELECT lower(hex(randomblob(16))),r.request_id,COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),'STALE','{}',strftime('%Y-%m-%dT%H:%M:%fZ','now') FROM scoped_approval_requests_v1 r WHERE r.session_id=? AND r.lifecycle_state IN ('PENDING','APPROVED')").bind(session).execute(&mut *conn).await?;
    sqlx::query("UPDATE scoped_approval_requests_v1 SET lifecycle_state='STALE',effective_scope=NULL,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE session_id=? AND lifecycle_state IN ('PENDING','APPROVED')").bind(session).execute(&mut *conn).await?;
    Ok(())
}
async fn apply_core(
    store: &SqliteRuntimeStateStore,
    rows: &[&TeamDataSourceItem],
    core: &Path,
    target: &str,
    aggregate: &str,
    digest: &str,
    operation: &str,
    complete: bool,
) -> Result<()> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let core_rows = rows
        .iter()
        .filter(|i| i.database == core)
        .copied()
        .collect::<Vec<_>>();
    let mut needs_update = false;
    for item in &core_rows {
        let after: Option<String> = sqlx::query_scalar(
            "SELECT source_after_sha256 FROM team_data_migration_issues WHERE source_item_id=?",
        )
        .bind(&item.source_item_id)
        .fetch_one(&mut *tx)
        .await?;
        let expected = after.as_ref().unwrap_or(&item.source_sha256);
        ensure!(
            row_digest(&read_row(&mut tx, item).await?)?.0 == *expected,
            "team.data.source_changed"
        );
        needs_update |= after.is_none();
    }
    if !complete && needs_update {
        ensure_no_unhandled_runtime(&mut tx, rows).await?;
        // Runtime-bearing old records require their own recovery decision; do
        // not transfer a live container, candidate, or remembered authorization.
        for item in &core_rows {
            ensure!(
                matches!(
                    item.table.as_str(),
                    "sessions"
                        | "tasks"
                        | "memories"
                        | "runtime_events"
                        | "workspace_files"
                        | "workspace_file_versions"
                        | "workspace_artifacts"
                        | "scoped_approval_requests_v1"
                        | "approval_grants_v1"
                        | "approval_audit_events_v1"
                        | "project_documents"
                        | "project_document_versions"
                ) || item.table.starts_with("history_"),
                "team.data.unsupported_source"
            );
        }
        // Only this stopped-copy transaction may change a legacy task's owner.
        // BEGIN IMMEDIATE excludes other writers. Restore the exact original
        // trigger before commit; every error rolls back both DDL and row writes.
        let task_guard = if core_rows
            .iter()
            .any(|i| i.table == "tasks" && i.owner_id.as_deref() != Some(target))
        {
            let sql: String = sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE type='trigger' AND name='tasks_execution_immutable'")
                .fetch_optional(&mut *tx).await?.context("team.data.task_guard_required")?;
            let expected = "CREATE TRIGGER tasks_execution_immutable BEFORE UPDATE ON tasks WHEN OLD.owner_id IS NOT NULL AND (NEW.owner_id IS NOT OLD.owner_id OR NEW.project_id IS NOT OLD.project_id OR NEW.session_id IS NOT OLD.session_id OR NEW.workspace_id IS NOT OLD.workspace_id OR NEW.turn_id IS NOT OLD.turn_id) BEGIN SELECT RAISE(ABORT,'team.execution.immutable'); END";
            let normalize = |value: &str| {
                value
                    .replace("IF NOT EXISTS", "")
                    .split_whitespace()
                    .collect::<String>()
                    .trim_end_matches(';')
                    .to_owned()
            };
            ensure!(
                normalize(&sql) == normalize(expected),
                "team.data.task_guard_changed"
            );
            sqlx::query("DROP TRIGGER tasks_execution_immutable")
                .execute(&mut *tx)
                .await?;
            Some(sql)
        } else {
            None
        };
        for item in core_rows.iter().filter(|i| i.table == "sessions") {
            let row = read_row(&mut tx, item).await?;
            let id: String = row.try_get("session_id")?;
            ensure!(
                super::string(&row, "repository_binding_id").is_none(),
                "team.data.repository_recovery_required"
            );
            let ws: String = row.try_get("workspace_id")?;
            ensure!(!ws.trim().is_empty(), "team.data.workspace_required");
            workspace(&mut tx, &ws, target, item.project_id.as_deref()).await?;
            if item.owner_id.as_deref() != Some(target) {
                fence(&mut tx, &id).await?;
            }
        }
        for item in core_rows.iter().filter(|i| {
            i.table == "scoped_approval_requests_v1" && i.owner_id.as_deref() != Some(target)
        }) {
            let row = read_row(&mut tx, item).await?;
            fence(&mut tx, row.get::<&str, _>("session_id")).await?;
        }
        for item in &core_rows {
            if item.table.contains("approval") || item.table.starts_with("project_document") {
                continue;
            }
            if item.classification == "current_owner" && item.owner_id.as_deref() == Some(target) {
                continue;
            }
            let source = read_row(&mut tx, item).await?;
            if let Some(ws) = super::string(&source, "workspace_id") {
                workspace(&mut tx, &ws, target, item.project_id.as_deref()).await?;
            }
            let (_, _, columns, _) = locate(&mut tx, item).await?;
            if columns.iter().any(|c| c == "owner_id") {
                update_row(&mut tx, item, "owner_id=?", &[target]).await?;
            }
            if item.table == "sessions" {
                update_row(
                    &mut tx,
                    item,
                    "lifecycle_state='INTERRUPTED',ingress_authority_restriction='remote_http'",
                    &[],
                )
                .await?;
            }
            if item.table == "tasks" {
                let row = read_row(&mut tx, item).await?;
                if !matches!(
                    row.get::<&str, _>("lifecycle_state"),
                    "COMPLETED" | "SUCCEEDED" | "FAILED" | "CANCELED"
                ) {
                    update_row(&mut tx, item, "lifecycle_state='CANCELED'", &[]).await?;
                }
            }
        }
        if let Some(sql) = task_guard {
            sqlx::raw_sql(&sql).execute(&mut *tx).await?;
            let restored: String = sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE type='trigger' AND name='tasks_execution_immutable'")
                .fetch_one(&mut *tx).await?;
            ensure!(restored == sql, "team.data.task_guard_not_restored");
        }
        sqlx::query("INSERT INTO team_workspaces(workspace_id,owner_id,name,is_default,created_at,updated_at) SELECT ?,?,'默认工作区',1,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE NOT EXISTS(SELECT 1 FROM team_workspaces WHERE owner_id=? AND is_default=1)").bind(uuid::Uuid::new_v4().to_string()).bind(target).bind(target).execute(&mut *tx).await?;
        sqlx::query("UPDATE team_api_tokens SET revoked_at=COALESCE(revoked_at,unixepoch()) WHERE user_id='00000000-0000-0000-0000-000000000000'").execute(&mut *tx).await?;
        let violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&mut *tx)
            .await?;
        ensure!(violations.is_empty(), "team.data.references_invalid");
        for item in &core_rows {
            let after = row_digest(&read_row(&mut tx, item).await?)?.0;
            sqlx::query("UPDATE team_data_migration_issues SET source_after_sha256=? WHERE source_item_id=?").bind(after).bind(&item.source_item_id).execute(&mut *tx).await?;
        }
    }
    if !complete {
        sqlx::query("UPDATE team_data_migration_issues SET state='complete',result_code='verified' WHERE aggregate_id=?").bind(aggregate).execute(&mut *tx).await?;
        audit(
            &mut tx,
            target,
            aggregate,
            digest,
            &rows[0].source_item_id,
            operation,
            "complete",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn ensure_no_unhandled_runtime(
    conn: &mut SqliteConnection,
    rows: &[&TeamDataSourceItem],
) -> Result<()> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
    )
    .fetch_all(&mut *conn)
    .await?;
    for table in tables {
        if table.starts_with("team_")
            || table.starts_with("history_")
            || matches!(
                table.as_str(),
                "sessions"
                    | "tasks"
                    | "memories"
                    | "runtime_events"
                    | "workspace_files"
                    | "workspace_file_versions"
                    | "workspace_artifacts"
                    | "scoped_approval_requests_v1"
                    | "approval_grants_v1"
                    | "approval_audit_events_v1"
                    | "project_documents"
                    | "project_document_versions"
            )
        {
            continue;
        }
        let columns = sqlx::query(&format!("PRAGMA table_info({})", quote(&table)))
            .fetch_all(&mut *conn)
            .await?;
        for key in [
            "session_id",
            "task_id",
            "request_id",
            "workspace_id",
            "turn_id",
        ] {
            if !columns.iter().any(|c| c.get::<String, _>("name") == key) {
                continue;
            }
            let ids = rows
                .iter()
                .flat_map(|i| i.references.get(key).into_iter().flatten())
                .collect::<BTreeSet<_>>();
            for id in ids {
                let exists: bool = sqlx::query_scalar(&format!(
                    "SELECT EXISTS(SELECT 1 FROM {} WHERE {}=?)",
                    quote(&table),
                    quote(key)
                ))
                .bind(id)
                .fetch_one(&mut *conn)
                .await?;
                ensure!(!exists, "team.data.runtime_recovery_required");
            }
        }
    }
    Ok(())
}
