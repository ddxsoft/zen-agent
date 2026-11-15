//! Offline ownership inventory. This module must never connect through schema bootstrap.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Column, Row, SqliteConnection, TypeInfo, ValueRef};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zen_agent_domain::mobile_access::OwnerKey;
pub(super) mod claims;
pub use claims::{TeamDataMapping, TeamDataMappingItem};
mod apply;
pub use apply::TeamDataApplyGuard;

#[derive(Debug, Clone)]
pub struct TeamDataScanSources {
    pub runtime_database: PathBuf,
    pub access_database: Option<PathBuf>,
    pub file_roots: Vec<PathBuf>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataOwnerProof {
    pub owner: OwnerKey,
    pub owner_hash: String,
    pub classification: String,
    pub target_users: Vec<String>,
    pub session_ids: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataScanReport {
    pub format_revision: u32,
    pub checked_at: String,
    pub databases: Vec<TeamDataDatabaseInventory>,
    pub file_roots: Vec<TeamDataFileRoot>,
    pub owners: Vec<TeamDataOwnerProof>,
    pub items: Vec<TeamDataSourceItem>,
    pub issues: Vec<TeamDataScanIssue>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataDatabaseInventory {
    pub path: PathBuf,
    pub roles: Vec<String>,
    pub user_version: i64,
    pub tables: Vec<TeamDataTableInventory>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataTableInventory {
    pub name: String,
    pub columns: Vec<String>,
    pub rows: Option<u64>,
    pub sha256: Option<String>,
    pub status: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataFileRoot {
    pub path: PathBuf,
    pub status: String,
    pub files: Vec<TeamDataFileInventory>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataFileInventory {
    pub relative_path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataSourceItem {
    pub source_item_id: String,
    pub database: PathBuf,
    pub table: String,
    pub row_id: String,
    pub source_sha256: String,
    pub references: BTreeMap<String, BTreeSet<String>>,
    pub owner_hash: Option<String>,
    pub owner_proof_valid: bool,
    pub legacy_owner: Option<OwnerKey>,
    pub owner_id: Option<String>,
    pub project_id: Option<String>,
    pub record_bytes: u64,
    pub logical_bytes: Option<u64>,
    pub classification: String,
    pub target_user_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamDataScanIssue {
    pub source: String,
    pub reason: String,
}
impl TeamDataScanReport {
    /// Creates an owner-only report atomically; never overwrites an existing path.
    pub fn write_new(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        reject_links(parent)?;
        let parent = std::fs::canonicalize(parent)?;
        for root in &self.file_roots {
            ensure!(
                !parent.starts_with(&root.path),
                "team.data.output_inside_source"
            );
        }
        let mut output = private_new_file(path)?;
        serde_json::to_writer_pretty(&mut output, self)?;
        output.write_all(b"\n")?;
        output.sync_all()?;
        Ok(())
    }
    fn issue(&mut self, source: impl Into<String>, reason: &str) {
        self.issues.push(TeamDataScanIssue {
            source: source.into(),
            reason: reason.into(),
        });
    }
}
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
fn reject_links(path: &Path) -> Result<()> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut current = PathBuf::new();
    for component in absolute.components() {
        current.push(component);
        // A Windows verbatim drive prefix is not an openable path until RootDir.
        if matches!(component, std::path::Component::Prefix(_)) {
            continue;
        }
        let metadata = std::fs::symlink_metadata(&current)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                metadata.file_attributes() & 0x400 == 0,
                "team.data.source_link_denied"
            );
        }
        ensure!(
            !metadata.file_type().is_symlink(),
            "team.data.source_link_denied"
        );
    }
    Ok(())
}
async fn read_pool(path: &Path) -> Result<sqlx::SqlitePool> {
    reject_links(path)?;
    ensure!(path.is_file(), "team.data.source_missing");
    Ok(sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(path)
                .read_only(true)
                .create_if_missing(false),
        )
        .await?)
}
async fn has_table(conn: &mut SqliteConnection, table: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
    )
    .bind(table)
    .fetch_one(conn)
    .await?)
}
fn owner_tuple(owner: &OwnerKey) -> [String; 3] {
    [
        owner.issuer().into(),
        owner.subject().into(),
        owner.instance_id().into(),
    ]
}
fn string(row: &sqlx::sqlite::SqliteRow, key: &str) -> Option<String> {
    row.try_get::<Option<String>, _>(key).ok().flatten()
}
const REF_KEYS: &[&str] = &[
    "session_id",
    "source_session_id",
    "task_id",
    "workspace_id",
    "memory_id",
    "artifact_id",
    "output_id",
    "export_id",
    "document_id",
    "file_id",
    "project_id",
    "owner_id",
    "user_id",
    "approval_request_id",
    "request_id",
    "candidate_id",
    "blob_id",
    "turn_id",
    "source_result_id",
    "source_request_id",
    "source_task_id",
    "source_memory_id",
    "source_file_id",
    "source_document_id",
];

// Database/WAL bytes change on metadata commits; rows are pinned separately.
fn immutable_files(report: &TeamDataScanReport) -> Vec<(PathBuf, u64, String)> {
    let mut files = Vec::new();
    for root in &report.file_roots {
        for file in &root.files {
            let path = root.path.join(&file.relative_path);
            if report.databases.iter().any(|db| {
                ["", "-wal", "-shm", "-journal"].iter().any(|suffix| {
                    let mut name = db.path.as_os_str().to_os_string();
                    name.push(suffix);
                    path == PathBuf::from(name)
                })
            }) {
                continue;
            }
            files.push((path, file.bytes, file.sha256.clone()));
        }
    }
    files.sort();
    files.dedup();
    files
}
fn references(
    value: &serde_json::Value,
    into: &mut BTreeMap<String, BTreeSet<String>>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                if REF_KEYS.contains(&key.as_str()) {
                    if let Some(id) = value.as_str() {
                        into.entry(key.clone()).or_default().insert(id.into());
                    }
                }
                references(value, into, depth + 1);
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                references(value, into, depth + 1);
            }
        }
        _ => (),
    }
}
fn inventory_entity(table: &str) -> bool {
    // These are global schema/retention controls, still counted and hashed in
    // the table inventory, but never personal records eligible for a claim.
    if matches!(
        table,
        "approval_authority_metadata_v1"
            | "knowledge_feedback_retention"
            | "memory_reliability_metadata"
    ) {
        return false;
    }
    table == "sessions"
        || table == "tasks"
        || table == "memories"
        || table == "session_owners"
        || table == "artifacts"
        || table == "outputs"
        || table == "document_exports"
        || table == "document_export_blobs"
        || table.starts_with("workspace_file")
        || table == "workspace_artifacts"
        || table.starts_with("project_document")
        || table.starts_with("history_")
        || table.starts_with("semantic_memory_")
        || table.starts_with("knowledge_")
        || table.starts_with("memory_")
        || table.contains("approval")
        || table == "runtime_events"
        || table.starts_with("session_")
        || table.starts_with("repository_publish_")
}
fn row_digest(row: &sqlx::sqlite::SqliteRow) -> Result<(String, u64)> {
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    for (index, column) in row.columns().iter().enumerate() {
        let raw = row.try_get_raw(index)?;
        let kind = raw.type_info().name().to_string();
        let value = if raw.is_null() {
            Vec::new()
        } else {
            match kind.as_str() {
                "INTEGER" | "BOOLEAN" => row.try_get::<i64, _>(index)?.to_le_bytes().to_vec(),
                "REAL" => row
                    .try_get::<f64, _>(index)?
                    .to_bits()
                    .to_le_bytes()
                    .to_vec(),
                "BLOB" => row.try_get::<Vec<u8>, _>(index)?,
                _ => row.try_get::<String, _>(index)?.into_bytes(),
            }
        };
        bytes = bytes
            .checked_add(value.len() as u64)
            .context("team.data.size_overflow")?;
        for part in [column.name().as_bytes(), kind.as_bytes(), value.as_slice()] {
            digest.update((part.len() as u64).to_le_bytes());
            digest.update(part);
        }
    }
    Ok((format!("{:x}", digest.finalize()), bytes))
}
async fn inventory_database(
    conn: &mut SqliteConnection,
    path: &Path,
    roles: &[&str],
    report: &mut TeamDataScanReport,
) -> Result<()> {
    let tables = sqlx::query("SELECT name,sql FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name").fetch_all(&mut *conn).await?;
    let mut inventory = TeamDataDatabaseInventory {
        path: path.into(),
        roles: roles.iter().map(|s| (*s).into()).collect(),
        user_version: sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut *conn)
            .await?,
        tables: Vec::new(),
    };
    for table_row in tables {
        let name: String = table_row.try_get("name")?;
        let schema: String = table_row.try_get("sql")?;
        let columns = sqlx::query(&format!("PRAGMA table_info({})", quote(&name)))
            .fetch_all(&mut *conn)
            .await?;
        let names = columns
            .iter()
            .map(|r| r.try_get::<String, _>("name"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut primary = columns
            .iter()
            .filter_map(|r| {
                let pk = r.try_get::<i64, _>("pk").ok()?;
                (pk > 0).then(|| (pk, r.get::<String, _>("name")))
            })
            .collect::<Vec<_>>();
        primary.sort_by_key(|x| x.0);
        let keys = primary.iter().map(|x| quote(&x.1)).collect::<Vec<_>>();
        let order = if keys.is_empty() {
            "rowid".into()
        } else {
            keys.join(",")
        };
        let mut count = 0u64;
        let mut digest = Sha256::new();
        digest.update(schema.as_bytes());
        let item_start = report.items.len();
        let mut status = "ok";
        loop {
            // A bounded page under a single read transaction; no all-table payload Vec.
            let projection = if primary.is_empty() {
                "rowid AS __scan_rowid,*"
            } else {
                "*"
            };
            let rows = match sqlx::query(&format!(
                "SELECT {projection} FROM {} ORDER BY {order} LIMIT 16 OFFSET ?",
                quote(&name)
            ))
            .bind(count as i64)
            .fetch_all(&mut *conn)
            .await
            {
                Ok(rows) => rows,
                Err(_) => {
                    status = "unreadable_schema";
                    report.issue(format!("{}:{name}", path.display()), "schema.unreadable");
                    break;
                }
            };
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let (row_hash, bytes) = row_digest(&row)?;
                digest.update(row_hash.as_bytes());
                count += 1;
                if !inventory_entity(&name) || name.contains("_fts") {
                    continue;
                }
                let row_id = if primary.is_empty() {
                    row.try_get::<i64, _>("__scan_rowid")?.to_string()
                } else {
                    // Primary keys in business schemas are text/integer. Keep composite keys exact.
                    serde_json::to_string(
                        &primary
                            .iter()
                            .map(|(_, key)| {
                                string(&row, key).unwrap_or_else(|| {
                                    row.try_get::<i64, _>(key.as_str())
                                        .map(|v| v.to_string())
                                        .unwrap_or_default()
                                })
                            })
                            .collect::<Vec<_>>(),
                    )?
                };
                let mut refs = BTreeMap::<String, BTreeSet<String>>::new();
                for key in REF_KEYS {
                    if let Some(value) = string(&row, key) {
                        refs.entry((*key).into()).or_default().insert(value);
                    }
                }
                // These schemas use a generic primary key; preserve its typed edge.
                if name == "artifacts" {
                    if let Some(id) = string(&row, "id") {
                        refs.entry("artifact_id".into()).or_default().insert(id);
                    }
                }
                let owner_hash = string(&row, "owner");
                let mut owner_proof_valid = false;
                let mut legacy_owner = None;
                for key in [
                    "body",
                    "input_json",
                    "payload_json",
                    "provenance",
                    "lineage",
                ] {
                    if let Some(raw) = string(&row, key) {
                        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) {
                            references(&value, &mut refs, 0);
                            if key == "body" {
                                if let Some(owner) = value.get("owner") {
                                    if let Ok(owner) =
                                        serde_json::from_value::<OwnerKey>(owner.clone())
                                    {
                                        let tuple = owner_tuple(&owner);
                                        owner_proof_valid =
                                            OwnerKey::new(&tuple[0], &tuple[1], &tuple[2]).is_ok()
                                                && owner_hash.as_ref()
                                                    == Some(&hash(serde_json::to_vec(&owner)?));
                                        legacy_owner = Some(owner);
                                    }
                                }
                            }
                        }
                    }
                }
                let logical_bytes = row
                    .try_get::<Option<i64>, _>("size")
                    .ok()
                    .flatten()
                    .and_then(|v| u64::try_from(v).ok())
                    .or_else(|| {
                        row.try_get::<Vec<u8>, _>("bytes")
                            .ok()
                            .map(|v| v.len() as u64)
                    });
                report.items.push(TeamDataSourceItem {
                    source_item_id: hash(serde_json::to_vec(&(path, &name, &row_id))?),
                    database: path.into(),
                    table: name.clone(),
                    row_id,
                    source_sha256: row_hash,
                    references: refs,
                    owner_hash,
                    owner_proof_valid,
                    legacy_owner,
                    owner_id: string(&row, "owner_id").or_else(|| string(&row, "user_id")),
                    project_id: string(&row, "project_id"),
                    record_bytes: bytes,
                    logical_bytes,
                    classification: "unknown".into(),
                    target_user_id: None,
                });
            }
        }
        if status != "ok" {
            report.items.truncate(item_start);
        }
        inventory.tables.push(TeamDataTableInventory {
            name,
            columns: names,
            rows: (status == "ok").then_some(count),
            sha256: (status == "ok").then(|| format!("{:x}", digest.finalize())),
            status: status.into(),
        });
    }
    report.databases.push(inventory);
    Ok(())
}
fn scan_files(path: &Path, report: &mut TeamDataScanReport) -> Result<()> {
    if !path.try_exists()? {
        report.file_roots.push(TeamDataFileRoot {
            path: path.into(),
            status: "missing".into(),
            files: Vec::new(),
        });
        return Ok(());
    }
    reject_links(path)?;
    let root = std::fs::canonicalize(path)?;
    let mut pending = vec![root.clone()];
    let mut files = Vec::new();
    while let Some(path) = pending.pop() {
        reject_links(&path)?;
        let metadata = std::fs::symlink_metadata(&path)?;
        if metadata.is_dir() {
            for entry in std::fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        } else {
            ensure!(metadata.is_file(), "team.data.source_not_regular");
            let mut input = std::fs::File::open(&path)?;
            let mut digest = Sha256::new();
            let mut bytes = 0;
            let mut buffer = [0; 65536];
            loop {
                let n = input.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                bytes += n as u64;
                digest.update(&buffer[..n]);
            }
            let after = input.metadata()?;
            ensure!(
                bytes == metadata.len()
                    && after.len() == metadata.len()
                    && after.modified()? == metadata.modified()?,
                "team.data.source_changed"
            );
            files.push(TeamDataFileInventory {
                relative_path: path.strip_prefix(&root)?.into(),
                bytes,
                sha256: format!("{:x}", digest.finalize()),
            });
        }
    }
    files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    report.file_roots.push(TeamDataFileRoot {
        path: root,
        status: "ok".into(),
        files,
    });
    Ok(())
}
pub async fn scan_team_data(sources: &TeamDataScanSources) -> Result<TeamDataScanReport> {
    scan_sources(sources, None).await
}

/// Inspect an independent backup without following retained Session paths back
/// into the upgrade copy. Database rows and their digests stay unchanged.
pub async fn scan_team_data_backup(
    sources: &TeamDataScanSources,
    upgrade_root: &Path,
    backup_root: &Path,
) -> Result<TeamDataScanReport> {
    reject_links(upgrade_root)?;
    reject_links(backup_root)?;
    let upgrade = std::fs::canonicalize(upgrade_root)?;
    let backup = std::fs::canonicalize(backup_root)?;
    ensure!(
        !upgrade.starts_with(&backup) && !backup.starts_with(&upgrade),
        "team.data.independent_backup_required"
    );
    for path in std::iter::once(&sources.runtime_database)
        .chain(sources.access_database.iter())
        .chain(sources.file_roots.iter())
    {
        apply::contained(path, &backup)?;
    }
    scan_sources(sources, Some((&upgrade, &backup))).await
}

fn backup_directory(path: &Path, upgrade: &Path, backup: &Path) -> Result<PathBuf> {
    ensure!(
        !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir)),
        "team.data.path_not_copied"
    );
    fn lexical(path: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let text = path.to_string_lossy();
            if let Some(suffix) = text.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{suffix}"));
            }
            if let Some(suffix) = text.strip_prefix(r"\\?\") {
                return PathBuf::from(suffix);
            }
        }
        path.to_path_buf()
    }
    let path = lexical(path);
    let root = lexical(upgrade);
    let relative = path
        .strip_prefix(&root)
        .context("team.data.path_not_copied")?;
    let copied = backup.join(relative);
    apply::contained(&copied, backup)?;
    Ok(copied)
}

async fn scan_sources(
    sources: &TeamDataScanSources,
    backup: Option<(&Path, &Path)>,
) -> Result<TeamDataScanReport> {
    reject_links(&sources.runtime_database)?;
    let core_path = if sources.runtime_database.is_dir() {
        sources.runtime_database.join("runtime-v0200.sqlite3")
    } else {
        sources.runtime_database.clone()
    };
    reject_links(&core_path)?;
    let core_path = std::fs::canonicalize(core_path)?;
    let core = read_pool(&core_path).await?;
    let mut report = TeamDataScanReport {
        format_revision: 1,
        checked_at: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
        databases: Vec::new(),
        file_roots: Vec::new(),
        owners: Vec::new(),
        items: Vec::new(),
        issues: Vec::new(),
    };
    let mut tx = core.begin().await?;
    let mut users = BTreeSet::new();
    let mut mappings = BTreeMap::<[String; 3], BTreeSet<String>>::new();
    let projects: BTreeSet<String> = if has_table(&mut tx, "team_projects").await? {
        sqlx::query_scalar("SELECT project_id FROM team_projects")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect()
    } else {
        BTreeSet::new()
    };
    for table in [
        "sessions",
        "tasks",
        "memories",
        "history_messages",
        "workspace_files",
        "workspace_file_versions",
        "scoped_approval_requests_v1",
    ] {
        if !has_table(&mut tx, table).await? {
            report.issue(
                format!("{}:{table}", core_path.display()),
                "schema.table_missing",
            );
        }
    }
    let mut session_roots = Vec::new();
    if has_table(&mut tx, "sessions").await? {
        let columns = sqlx::query("PRAGMA table_info(sessions)")
            .fetch_all(&mut *tx)
            .await?;
        if columns
            .iter()
            .any(|r| r.get::<String, _>("name") == "working_directory")
        {
            for directory in sqlx::query_scalar::<_,String>("SELECT DISTINCT working_directory FROM sessions WHERE working_directory IS NOT NULL AND trim(working_directory)<>''").fetch_all(&mut *tx).await? {
                let path=PathBuf::from(directory);
                if path.is_absolute() {
                    session_roots.push(if let Some((upgrade,backup))=backup {backup_directory(&path,upgrade,backup)?}else{path});
                } else {report.issue(core_path.display().to_string(),"session.relative_directory_unresolved");}
            }
        }
    }
    if has_table(&mut tx, "team_users").await? {
        users=sqlx::query_scalar::<_,String>("SELECT user_id FROM team_users WHERE enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000'").fetch_all(&mut *tx).await?.into_iter().collect();
    } else {
        report.issue(core_path.display().to_string(), "schema.team_users_missing");
    }
    if has_table(&mut tx, "team_user_identities").await? {
        for row in sqlx::query("SELECT external_user_id,user_id FROM team_user_identities WHERE provider='legacy_owner'").fetch_all(&mut *tx).await? {
            let raw:String=row.try_get("external_user_id")?; let id:String=row.try_get("user_id")?;
            match serde_json::from_str::<[String;3]>(&raw) {Ok(tuple) if OwnerKey::new(&tuple[0],&tuple[1],&tuple[2]).is_ok()=>{mappings.entry(tuple).or_default().insert(id);},_=>report.issue(core_path.display().to_string(),"identity.invalid_legacy_tuple")}
        }
    } else {
        report.issue(
            core_path.display().to_string(),
            "schema.team_user_identities_missing",
        );
    }
    inventory_database(
        &mut tx,
        &core_path,
        &["runtime", "provider_profiles"],
        &mut report,
    )
    .await?;
    tx.commit().await?;
    core.close().await;
    let mut session_proofs = BTreeMap::<String, (String, Option<String>)>::new();
    if let Some(path) = &sources.access_database {
        reject_links(path)?;
        let path = std::fs::canonicalize(path)?;
        let access = read_pool(&path).await?;
        let mut tx = access.begin().await?;
        for table in [
            "session_owners",
            "outputs",
            "artifacts",
            "document_exports",
            "document_export_blobs",
        ] {
            if !has_table(&mut tx, table).await? {
                report.issue(
                    format!("{}:{table}", path.display()),
                    "schema.table_missing",
                );
            }
        }
        if has_table(&mut tx, "session_owners").await? {
            for row in
                sqlx::query("SELECT owner,session_id,body FROM session_owners ORDER BY session_id")
                    .fetch_all(&mut *tx)
                    .await?
            {
                let key: String = row.try_get("owner")?;
                let id: String = row.try_get("session_id")?;
                let raw: String = row.try_get("body")?;
                let proof = match serde_json::from_str::<
                    zen_agent_domain::mobile_access::OwnedSession,
                >(&raw)
                {
                    Ok(value) => value,
                    Err(_) => {
                        report.issue(
                            format!("{}:session_owners:{id}", path.display()),
                            "owner.invalid_proof",
                        );
                        continue;
                    }
                };
                let tuple = owner_tuple(&proof.owner);
                let targets = mappings.get(&tuple).cloned().unwrap_or_default();
                let valid = proof.session_id == id
                    && OwnerKey::new(&tuple[0], &tuple[1], &tuple[2]).is_ok()
                    && hash(serde_json::to_vec(&proof.owner)?) == key;
                let classification = if !valid || targets.len() > 1 {
                    "conflict"
                } else if targets.len() == 1 && targets.iter().all(|u| users.contains(u)) {
                    "proven"
                } else {
                    "unknown"
                };
                let target =
                    (classification == "proven").then(|| targets.iter().next().unwrap().clone());
                session_proofs.insert(id.clone(), (classification.into(), target));
                if let Some(existing) = report.owners.iter_mut().find(|p| p.owner == proof.owner) {
                    existing.session_ids.push(id);
                    if classification != "proven" {
                        existing.classification = classification.into();
                    }
                } else {
                    report.owners.push(TeamDataOwnerProof {
                        owner: proof.owner,
                        owner_hash: key,
                        classification: classification.into(),
                        target_users: targets.into_iter().collect(),
                        session_ids: vec![id],
                    });
                }
            }
        } else {
            report.issue(path.display().to_string(), "schema.session_owners_missing");
        }
        inventory_database(&mut tx, &path, &["mobile_access"], &mut report).await?;
        tx.commit().await?;
        access.close().await;
    }
    // Proofs are a classification only. scan never assigns an owner or changes visibility.
    for item in report
        .items
        .iter()
        .filter(|i| i.database == core_path && i.table == "sessions")
    {
        if let Some(owner) = item.owner_id.as_ref().filter(|u| users.contains(*u)) {
            for id in item.references.get("session_id").into_iter().flatten() {
                let entry = session_proofs
                    .entry(id.clone())
                    .or_insert(("current_owner".into(), Some(owner.clone())));
                if entry.1.as_ref().is_some_and(|legacy| legacy != owner) {
                    entry.0 = "conflict".into();
                    entry.1 = None;
                }
            }
        }
    }
    for item in &mut report.items {
        let mut candidates = BTreeSet::new();
        let mut conflict = false;
        if let Some(owner) = &item.owner_id {
            if users.contains(owner) {
                candidates.insert(owner.clone());
            }
        }
        if let Some(key) = item.owner_hash.as_ref().filter(|_| item.owner_proof_valid) {
            if let Some(owner) = &item.legacy_owner {
                if let Some(targets) = mappings.get(&owner_tuple(owner)) {
                    conflict |= targets.len() > 1;
                    candidates.extend(targets.iter().filter(|u| users.contains(*u)).cloned());
                }
            }
            let proofs = report
                .owners
                .iter()
                .filter(|p| p.owner_hash == *key)
                .collect::<Vec<_>>();
            for proof in proofs {
                if proof.classification == "conflict" {
                    conflict = true;
                }
                if proof.classification == "proven" {
                    candidates.extend(proof.target_users.iter().cloned());
                }
            }
        }
        if let Some(ids) = item.references.get("session_id") {
            for id in ids {
                if let Some((classification, target)) = session_proofs.get(id) {
                    conflict |= classification == "conflict";
                    candidates.extend(target.iter().cloned());
                }
            }
        }
        // A hash without a canonical tuple in its source body is never sufficient.
        if item.owner_hash.is_some() && !item.owner_proof_valid {
            candidates.clear();
            conflict = true;
        }
        if conflict || candidates.len() > 1 {
            item.classification = "conflict".into();
        } else if candidates.len() == 1 {
            item.classification = if item
                .owner_id
                .as_ref()
                .is_some_and(|u| candidates.contains(u))
            {
                "current_owner"
            } else {
                "proven"
            }
            .into();
            item.target_user_id = candidates.into_iter().next();
        }
    }
    // Preserve authoritative M2 shared-project scope and publisher history.
    let documents = report
        .items
        .iter()
        .filter(|i| i.table == "project_documents")
        .filter_map(|i| {
            Some((
                i.references.get("document_id")?.first()?.clone(),
                i.project_id.clone()?,
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let mut project_issues = Vec::new();
    for item in report.items.iter_mut().filter(|i| {
        matches!(
            i.table.as_str(),
            "project_documents" | "project_document_versions"
        )
    }) {
        let project = item
            .references
            .get("document_id")
            .and_then(|ids| ids.first())
            .and_then(|id| documents.get(id));
        if let Some(project) = project.filter(|id| projects.contains(*id)) {
            item.project_id = Some(project.clone());
            item.classification = "current_project".into();
            item.target_user_id = None;
        } else {
            project_issues.push(item.source_item_id.clone());
        }
    }
    for id in project_issues {
        report.issue(id, "project.scope_unresolved");
    }
    let roots = sources
        .file_roots
        .iter()
        .chain(session_roots.iter())
        .cloned()
        .collect::<BTreeSet<_>>();
    for root in roots {
        scan_files(&root, &mut report)?;
    }
    Ok(report)
}

#[cfg(unix)]
fn private_new_file(path: &Path) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    Ok(std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?)
}
#[cfg(windows)]
fn private_new_file(path: &Path) -> Result<std::fs::File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::{
        Foundation::{LocalFree, GENERIC_WRITE, INVALID_HANDLE_VALUE},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL},
    };
    // Owner Rights SID keeps the descriptor tied to this new file's owner.
    let sddl = "D:P(A;;FA;;;OW)\0".encode_utf16().collect::<Vec<_>>();
    let mut descriptor = std::ptr::null_mut();
    ensure!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        } != 0,
        "team.data.output_acl_unavailable"
    );
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    unsafe { LocalFree(descriptor) };
    ensure!(
        handle != INVALID_HANDLE_VALUE,
        "team.data.output_exists_or_denied"
    );
    Ok(unsafe { std::fs::File::from_raw_handle(handle) })
}
