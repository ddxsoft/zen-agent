use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use zen_agent_domain::{
    LegacyWorkspaceFile, SessionId, UserId, WorkspaceArtifact, WorkspaceFileLimits,
    WorkspaceFileVersion, WorkspaceId,
};
use zen_agent_ports::WorkspaceFileStorePort;

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    for statement in [
        "CREATE TABLE IF NOT EXISTS workspace_files(file_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,workspace_id TEXT NOT NULL,logical_path TEXT NOT NULL,current_version INTEGER NOT NULL,deleted_at INTEGER)",
        "CREATE UNIQUE INDEX IF NOT EXISTS workspace_files_active_path ON workspace_files(owner_id,workspace_id,logical_path) WHERE deleted_at IS NULL",
        "CREATE TABLE IF NOT EXISTS workspace_file_versions(file_id TEXT NOT NULL,version INTEGER NOT NULL CHECK(version>0),blob_id TEXT NOT NULL UNIQUE,sha256 TEXT NOT NULL,size INTEGER NOT NULL CHECK(size>=0),PRIMARY KEY(file_id,version))",
        "CREATE TABLE IF NOT EXISTS workspace_file_reservations(reservation_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,workspace_id TEXT NOT NULL,size INTEGER NOT NULL CHECK(size>=0),created_at INTEGER NOT NULL)",
        "CREATE INDEX IF NOT EXISTS workspace_files_owner ON workspace_files(owner_id,workspace_id,file_id)",
        "CREATE TABLE IF NOT EXISTS workspace_file_references(file_id TEXT NOT NULL,version INTEGER NOT NULL,reference_kind TEXT NOT NULL,reference_id TEXT NOT NULL,PRIMARY KEY(file_id,version,reference_kind,reference_id),FOREIGN KEY(file_id,version) REFERENCES workspace_file_versions(file_id,version))",
        "CREATE TABLE IF NOT EXISTS workspace_artifacts(artifact_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,workspace_id TEXT NOT NULL,session_id TEXT NOT NULL,blob_id TEXT NOT NULL UNIQUE,sha256 TEXT NOT NULL,size INTEGER NOT NULL CHECK(size>=0),legacy_source TEXT,legacy_id TEXT,legacy_kind TEXT,legacy_page INTEGER,deleted_at INTEGER,UNIQUE(legacy_source,legacy_id,legacy_kind,legacy_page))",
        "CREATE TABLE IF NOT EXISTS project_documents(document_id TEXT PRIMARY KEY,project_id TEXT NOT NULL,document_path TEXT NOT NULL,current_version INTEGER NOT NULL,UNIQUE(project_id,document_path))",
        "CREATE TABLE IF NOT EXISTS project_document_versions(document_id TEXT NOT NULL,version INTEGER NOT NULL CHECK(version>0),blob_id TEXT NOT NULL,sha256 TEXT NOT NULL,size INTEGER NOT NULL CHECK(size>=0),publisher_id TEXT NOT NULL,session_id TEXT NOT NULL,PRIMARY KEY(document_id,version))",
    ] { sqlx::query(statement).execute(pool).await?; }
    super::schema::ensure_column(pool, "workspace_file_versions", "created_at", "INTEGER").await?;
    Ok(())
}

fn decode(row: &SqliteRow) -> Result<WorkspaceFileVersion> {
    Ok(WorkspaceFileVersion {
        file_id: row.try_get("file_id")?,
        logical_path: row.try_get("logical_path")?,
        version: row.try_get::<i64, _>("version")? as u64,
        sha256: row.try_get("sha256")?,
        size: row.try_get::<i64, _>("size")? as u64,
        blob_id: row.try_get("blob_id")?,
    })
}

fn artifact(row: &SqliteRow) -> Result<WorkspaceArtifact> {
    Ok(WorkspaceArtifact {
        artifact_id: row.try_get("artifact_id")?,
        session_id: SessionId(uuid::Uuid::parse_str(row.try_get("session_id")?)?),
        sha256: row.try_get("sha256")?,
        size: row.try_get::<i64, _>("size")? as u64,
        blob_id: row.try_get("blob_id")?,
    })
}

#[async_trait]
impl WorkspaceFileStorePort for SqliteRuntimeStateStore {
    async fn workspace_file_versions(
        &self, owner: &UserId, workspace: &WorkspaceId, file: &str,
        cursor: Option<u64>, limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::WorkspaceFileVersionSummary>> {
        ensure!((1..=100).contains(&limit) && cursor.is_none_or(|v| v > 0 && v <= i64::MAX as u64), "workspace.version_invalid");
        let mut tx = self.pool.begin().await?;
        let visible: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace_files f JOIN team_workspaces w ON w.workspace_id=f.workspace_id AND w.owner_id=f.owner_id JOIN team_users u ON u.user_id=f.owner_id WHERE f.owner_id=? AND f.workspace_id=? AND f.file_id=? AND f.deleted_at IS NULL AND w.archived=0 AND u.enabled=1 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=f.owner_id AND p.enabled=1)))")
            .bind(owner.0.to_string()).bind(&workspace.0).bind(file).fetch_one(&mut *tx).await?;
        ensure!(visible, "workspace.not_found");
        let rows = sqlx::query("SELECT f.file_id,f.logical_path,v.version,v.sha256,v.size,v.created_at FROM workspace_files f JOIN workspace_file_versions v ON v.file_id=f.file_id WHERE f.owner_id=? AND f.workspace_id=? AND f.file_id=? AND v.version>? ORDER BY v.version LIMIT ?")
            .bind(owner.0.to_string()).bind(&workspace.0).bind(file).bind(cursor.unwrap_or(0) as i64).bind((limit+1) as i64).fetch_all(&mut *tx).await?;
        let more = rows.len() > limit;
        let items = rows.iter().take(limit).map(|row| Ok(zen_agent_domain::WorkspaceFileVersionSummary {
            file_id: row.try_get("file_id")?, logical_path: row.try_get("logical_path")?,
            version: row.try_get::<i64,_>("version")? as u64, sha256: row.try_get("sha256")?,
            size: row.try_get::<i64,_>("size")? as u64, created_at: row.try_get("created_at")?,
        })).collect::<Result<Vec<_>>>()?;
        let next_cursor = if more { items.last().map(|v| v.version.to_string()) } else { None };
        tx.commit().await?;
        Ok(zen_agent_domain::TeamPage {items,next_cursor})
    }
    async fn commit_workspace_artifact(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        reservation: &str,
        file: &WorkspaceArtifact,
    ) -> Result<WorkspaceArtifact> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace_file_reservations r JOIN team_workspaces w ON w.workspace_id=r.workspace_id AND w.owner_id=r.owner_id JOIN team_users u ON u.user_id=r.owner_id JOIN sessions s ON s.session_id=? AND s.owner_id=r.owner_id AND s.workspace_id=r.workspace_id WHERE r.reservation_id=? AND r.owner_id=? AND r.workspace_id=? AND r.size=? AND w.archived=0 AND u.enabled=1 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=w.owner_id AND p.enabled=1)))")
            .bind(file.session_id.0.to_string()).bind(reservation).bind(owner.0.to_string()).bind(&workspace.0).bind(file.size as i64).fetch_one(&mut *tx).await?;
        ensure!(allowed, "workspace.reservation_invalid");
        sqlx::query("INSERT INTO workspace_artifacts(artifact_id,owner_id,workspace_id,session_id,blob_id,sha256,size) VALUES(?,?,?,?,?,?,?)")
            .bind(&file.artifact_id).bind(owner.0.to_string()).bind(&workspace.0).bind(file.session_id.0.to_string()).bind(&file.blob_id).bind(&file.sha256).bind(file.size as i64).execute(&mut *tx).await?;
        sqlx::query(
            "DELETE FROM workspace_file_reservations WHERE reservation_id=? AND owner_id=?",
        )
        .bind(reservation)
        .bind(owner.0.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(file.clone())
    }

    async fn publish_project_document(
        &self,
        owner: &UserId,
        session: &SessionId,
        file: &WorkspaceArtifact,
        project: &zen_agent_domain::ProjectId,
        path: &str,
        expected: Option<u64>,
        limits: WorkspaceFileLimits,
    ) -> Result<zen_agent_domain::ProjectDocumentVersion> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let uid = owner.0.to_string();
        let pid = project.0.to_string();
        // Recheck both the private source and the explicit target at the write boundary.
        let allowed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace_artifacts a JOIN team_workspaces w ON w.workspace_id=a.workspace_id AND w.owner_id=a.owner_id JOIN team_users u ON u.user_id=a.owner_id JOIN sessions s ON s.session_id=? AND s.owner_id=a.owner_id JOIN team_workspaces sw ON sw.workspace_id=s.workspace_id AND sw.owner_id=s.owner_id WHERE a.artifact_id=? AND a.owner_id=? AND a.sha256=? AND a.blob_id=? AND a.size=? AND a.deleted_at IS NULL AND u.enabled=1 AND w.archived=0 AND sw.archived=0 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=a.owner_id AND p.enabled=1)) AND (sw.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=sw.project_id AND m.user_id=a.owner_id AND p.enabled=1)) AND EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=? AND m.user_id=a.owner_id AND p.enabled=1))")
            .bind(session.0.to_string()).bind(&file.artifact_id).bind(&uid).bind(&file.sha256).bind(&file.blob_id).bind(file.size as i64).bind(&pid).fetch_one(&mut *tx).await?;
        ensure!(allowed, "workspace.not_found");
        let configured: i64 = sqlx::query_scalar(
            "SELECT max_storage_bytes FROM team_projects WHERE project_id=? AND enabled=1",
        )
        .bind(&pid)
        .fetch_one(&mut *tx)
        .await?;
        let project_limit = u64::try_from(configured)
            .map_err(|_| anyhow::anyhow!("workspace.invalid_storage_quota"))?
            .min(limits.project_bytes);
        let used: i64 = sqlx::query_scalar("SELECT coalesce(sum(v.size),0) FROM project_document_versions v JOIN project_documents d ON d.document_id=v.document_id WHERE d.project_id=?").bind(&pid).fetch_one(&mut *tx).await?;
        ensure!(
            file.size <= limits.file_bytes
                && (used as u64)
                    .checked_add(file.size)
                    .is_some_and(|n| n <= project_limit),
            "workspace.quota_exceeded"
        );
        let current = sqlx::query("SELECT document_id,current_version FROM project_documents WHERE project_id=? AND document_path=?").bind(&pid).bind(path).fetch_optional(&mut *tx).await?;
        let (id, version) = if let Some(row) = current {
            let current = row.try_get::<i64, _>("current_version")? as u64;
            ensure!(
                expected == Some(current) && current < i64::MAX as u64,
                "workspace.version_conflict"
            );
            (row.try_get::<String, _>("document_id")?, current + 1)
        } else {
            ensure!(expected.is_none(), "workspace.version_conflict");
            let id = uuid::Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO project_documents VALUES(?,?,?,1)")
                .bind(&id)
                .bind(&pid)
                .bind(path)
                .execute(&mut *tx)
                .await?;
            (id, 1)
        };
        sqlx::query("INSERT INTO project_document_versions VALUES(?,?,?,?,?,?,?)")
            .bind(&id)
            .bind(version as i64)
            .bind(&file.blob_id)
            .bind(&file.sha256)
            .bind(file.size as i64)
            .bind(&uid)
            .bind(session.0.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE project_documents SET current_version=? WHERE document_id=?")
            .bind(version as i64)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(zen_agent_domain::ProjectDocumentVersion {
            document_id: id,
            project_id: *project,
            document_path: path.into(),
            version,
            sha256: file.sha256.clone(),
            size: file.size,
            blob_id: file.blob_id.clone(),
        })
    }

    async fn get_project_document(
        &self,
        reader: &UserId,
        project: &zen_agent_domain::ProjectId,
        document: &str,
        version: u64,
    ) -> Result<Option<zen_agent_domain::ProjectDocumentVersion>> {
        ensure!(
            version > 0 && version <= i64::MAX as u64,
            "workspace.version_invalid"
        );
        let row = sqlx::query("SELECT d.document_id,d.document_path,v.* FROM project_documents d JOIN project_document_versions v ON v.document_id=d.document_id JOIN team_projects p ON p.project_id=d.project_id JOIN team_project_members m ON m.project_id=p.project_id JOIN team_users u ON u.user_id=m.user_id WHERE d.project_id=? AND d.document_id=? AND v.version=? AND m.user_id=? AND u.enabled=1 AND p.enabled=1")
            .bind(project.0.to_string()).bind(document).bind(version as i64).bind(reader.0.to_string()).fetch_optional(&self.read_pool).await?;
        row.map(|r| {
            Ok(zen_agent_domain::ProjectDocumentVersion {
                document_id: r.try_get("document_id")?,
                project_id: *project,
                document_path: r.try_get("document_path")?,
                version,
                sha256: r.try_get("sha256")?,
                size: r.try_get::<i64, _>("size")? as u64,
                blob_id: r.try_get("blob_id")?,
            })
        })
        .transpose()
    }
    async fn get_workspace_artifact(
        &self,
        owner: &UserId,
        artifact_id: &str,
    ) -> Result<Option<WorkspaceArtifact>> {
        let row=sqlx::query("SELECT * FROM workspace_artifacts WHERE artifact_id=? AND owner_id=? AND deleted_at IS NULL").bind(artifact_id).bind(owner.0.to_string()).fetch_optional(&self.read_pool).await?;
        row.as_ref().map(artifact).transpose()
    }
    async fn list_session_artifacts_for_owner(
        &self,
        owner: &UserId,
        session: &SessionId,
    ) -> Result<Vec<WorkspaceArtifact>> {
        let rows = sqlx::query("SELECT a.* FROM workspace_artifacts a JOIN sessions s ON s.session_id=a.session_id AND s.owner_id=a.owner_id JOIN team_workspaces w ON w.workspace_id=a.workspace_id AND w.owner_id=a.owner_id JOIN team_users u ON u.user_id=a.owner_id WHERE a.owner_id=?1 AND a.session_id=?2 AND a.deleted_at IS NULL AND w.archived=0 AND s.governance_stop_required=0 AND u.enabled=1 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=a.owner_id AND p.enabled=1)) ORDER BY a.rowid DESC LIMIT 100")
            .bind(owner.0.to_string())
            .bind(session.0.to_string())
            .fetch_all(&self.read_pool)
            .await?;
        rows.iter().map(artifact).collect()
    }
    async fn recover_workspace_file_storage(&self) -> Result<Vec<String>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("DELETE FROM workspace_file_reservations")
            .execute(&mut *tx)
            .await?;
        // A fixed reference protects all retained versions of that file. Retaining
        // extra versions is preferable to losing a selected snapshot during recovery.
        sqlx::query("DELETE FROM workspace_file_versions WHERE file_id IN (SELECT f.file_id FROM workspace_files f WHERE f.deleted_at IS NOT NULL AND f.deleted_at<=unixepoch()-30*86400 AND NOT EXISTS(SELECT 1 FROM workspace_file_references r WHERE r.file_id=f.file_id))").execute(&mut *tx).await?;
        sqlx::query("DELETE FROM workspace_files WHERE deleted_at IS NOT NULL AND NOT EXISTS(SELECT 1 FROM workspace_file_versions v WHERE v.file_id=workspace_files.file_id)").execute(&mut *tx).await?;
        let blobs = sqlx::query_scalar("SELECT blob_id FROM workspace_file_versions UNION SELECT blob_id FROM workspace_artifacts UNION SELECT blob_id FROM project_document_versions").fetch_all(&mut *tx).await?;
        tx.commit().await?;
        Ok(blobs)
    }

    async fn get_legacy_artifact(
        &self,
        owner: &UserId,
        legacy: &LegacyWorkspaceFile,
    ) -> Result<Option<WorkspaceArtifact>> {
        let row = sqlx::query("SELECT * FROM workspace_artifacts WHERE owner_id=? AND legacy_source=? AND legacy_id=? AND legacy_kind=? AND legacy_page=? AND deleted_at IS NULL")
            .bind(owner.0.to_string()).bind(&legacy.source_id).bind(&legacy.export_id).bind(legacy.kind.as_str()).bind(i64::from(legacy.page)).fetch_optional(&self.read_pool).await?;
        row.as_ref().map(artifact).transpose()
    }

    async fn commit_legacy_artifact(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        reservation: &str,
        file: &WorkspaceArtifact,
        legacy: &LegacyWorkspaceFile,
    ) -> Result<WorkspaceArtifact> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let allowed: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace_file_reservations r JOIN team_workspaces w ON w.workspace_id=r.workspace_id AND w.owner_id=r.owner_id JOIN team_users u ON u.user_id=r.owner_id JOIN sessions s ON s.session_id=? AND s.owner_id=r.owner_id AND s.workspace_id=r.workspace_id WHERE r.reservation_id=? AND r.owner_id=? AND r.workspace_id=? AND r.size=? AND w.archived=0 AND u.enabled=1 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=w.owner_id AND p.enabled=1))")
            .bind(file.session_id.0.to_string()).bind(reservation).bind(owner.0.to_string()).bind(&workspace.0).bind(file.size as i64).fetch_one(&mut *tx).await?;
        ensure!(allowed == 1, "workspace.reservation_invalid");
        sqlx::query("INSERT INTO workspace_artifacts(artifact_id,owner_id,workspace_id,session_id,blob_id,sha256,size,legacy_source,legacy_id,legacy_kind,legacy_page) VALUES(?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(legacy_source,legacy_id,legacy_kind,legacy_page) DO NOTHING")
            .bind(&file.artifact_id).bind(owner.0.to_string()).bind(&workspace.0).bind(file.session_id.0.to_string()).bind(&file.blob_id).bind(&file.sha256).bind(file.size as i64).bind(&legacy.source_id).bind(&legacy.export_id).bind(legacy.kind.as_str()).bind(i64::from(legacy.page)).execute(&mut *tx).await?;
        let row = sqlx::query("SELECT * FROM workspace_artifacts WHERE owner_id=? AND legacy_source=? AND legacy_id=? AND legacy_kind=? AND legacy_page=? AND deleted_at IS NULL")
            .bind(owner.0.to_string()).bind(&legacy.source_id).bind(&legacy.export_id).bind(legacy.kind.as_str()).bind(i64::from(legacy.page)).fetch_one(&mut *tx).await?;
        let result = artifact(&row)?;
        ensure!(
            result.sha256 == file.sha256
                && result.size == file.size
                && result.session_id == file.session_id,
            "workspace.legacy_content_changed"
        );
        sqlx::query(
            "DELETE FROM workspace_file_reservations WHERE reservation_id=? AND owner_id=?",
        )
        .bind(reservation)
        .bind(owner.0.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn delete_workspace_file(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        file: &str,
    ) -> Result<()> {
        let result = sqlx::query("UPDATE workspace_files SET deleted_at=unixepoch() WHERE owner_id=? AND workspace_id=? AND file_id=? AND deleted_at IS NULL")
            .bind(owner.0.to_string()).bind(&workspace.0).bind(file).execute(&self.pool).await?;
        ensure!(result.rows_affected() == 1, "workspace.not_found");
        Ok(())
    }
    async fn reserve_file_bytes(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        size: u64,
        limits: WorkspaceFileLimits,
    ) -> Result<String> {
        ensure!(
            size <= limits.file_bytes && size <= 100 * 1024 * 1024,
            "workspace.file_too_large"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let allowed: i64 = sqlx::query_scalar("SELECT count(*) FROM team_workspaces w JOIN team_users u ON u.user_id=w.owner_id WHERE w.owner_id=? AND w.workspace_id=? AND w.archived=0 AND u.enabled=1 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=w.owner_id AND p.enabled=1))")
            .bind(owner.0.to_string()).bind(&workspace.0).fetch_one(&mut *tx).await?;
        ensure!(allowed == 1, "workspace.not_found");
        super::team_storage::ensure_owner_storage_capacity(
            &mut tx, owner, size, limits.private_bytes,
        )
        .await?;
        let id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO workspace_file_reservations VALUES(?,?,?,?,unixepoch())")
            .bind(&id)
            .bind(owner.0.to_string())
            .bind(&workspace.0)
            .bind(size as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }

    async fn release_file_reservation(&self, owner: &UserId, reservation: &str) -> Result<()> {
        sqlx::query(
            "DELETE FROM workspace_file_reservations WHERE reservation_id=? AND owner_id=?",
        )
        .bind(reservation)
        .bind(owner.0.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn commit_file_version(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        reservation: &str,
        file: &WorkspaceFileVersion,
        expected: Option<u64>,
    ) -> Result<WorkspaceFileVersion> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let allowed: i64 = sqlx::query_scalar("SELECT count(*) FROM workspace_file_reservations r JOIN team_workspaces w ON w.workspace_id=r.workspace_id AND w.owner_id=r.owner_id JOIN team_users u ON u.user_id=r.owner_id WHERE r.reservation_id=? AND r.owner_id=? AND r.workspace_id=? AND r.size=? AND w.archived=0 AND u.enabled=1 AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=w.project_id AND m.user_id=w.owner_id AND p.enabled=1))")
            .bind(reservation).bind(owner.0.to_string()).bind(&workspace.0).bind(file.size as i64).fetch_one(&mut *tx).await?;
        ensure!(allowed == 1, "workspace.reservation_invalid");
        let current = sqlx::query("SELECT file_id,current_version FROM workspace_files WHERE owner_id=? AND workspace_id=? AND logical_path=? AND deleted_at IS NULL")
            .bind(owner.0.to_string()).bind(&workspace.0).bind(&file.logical_path).fetch_optional(&mut *tx).await?;
        let mut result = file.clone();
        match current {
            Some(row) => {
                let version = row.try_get::<i64, _>("current_version")? as u64;
                ensure!(expected == Some(version), "workspace.version_conflict");
                ensure!(version < i64::MAX as u64, "workspace.version_invalid");
                result.file_id = row.try_get("file_id")?;
                result.version = version + 1;
                sqlx::query("UPDATE workspace_files SET current_version=? WHERE file_id=? AND owner_id=? AND current_version=?").bind(result.version as i64).bind(&result.file_id).bind(owner.0.to_string()).bind(version as i64).execute(&mut *tx).await?;
            }
            None => {
                ensure!(expected.is_none(), "workspace.version_conflict");
                result.version = 1;
                sqlx::query("INSERT INTO workspace_files(file_id,owner_id,workspace_id,logical_path,current_version) VALUES(?,?,?,?,1)").bind(&result.file_id).bind(owner.0.to_string()).bind(&workspace.0).bind(&result.logical_path).execute(&mut *tx).await?;
            }
        }
        sqlx::query("INSERT INTO workspace_file_versions(file_id,version,blob_id,sha256,size,created_at) VALUES(?,?,?,?,?,unixepoch())")
            .bind(&result.file_id)
            .bind(result.version as i64)
            .bind(&result.blob_id)
            .bind(&result.sha256)
            .bind(result.size as i64)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "DELETE FROM workspace_file_reservations WHERE reservation_id=? AND owner_id=?",
        )
        .bind(reservation)
        .bind(owner.0.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn list_workspace_files(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
    ) -> Result<Vec<WorkspaceFileVersion>> {
        let rows = sqlx::query("SELECT f.file_id,f.logical_path,v.* FROM workspace_files f JOIN workspace_file_versions v ON v.file_id=f.file_id AND v.version=f.current_version WHERE f.owner_id=? AND f.workspace_id=? AND f.deleted_at IS NULL ORDER BY f.logical_path")
            .bind(owner.0.to_string()).bind(&workspace.0).fetch_all(&self.read_pool).await?;
        rows.iter().map(decode).collect()
    }

    async fn get_file_version(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        file: &str,
        version: u64,
    ) -> Result<Option<WorkspaceFileVersion>> {
        ensure!(
            version > 0 && version <= i64::MAX as u64,
            "workspace.version_invalid"
        );
        let row = sqlx::query("SELECT f.file_id,f.logical_path,v.* FROM workspace_files f JOIN workspace_file_versions v ON v.file_id=f.file_id WHERE f.owner_id=? AND f.workspace_id=? AND f.file_id=? AND v.version=?")
            .bind(owner.0.to_string()).bind(&workspace.0).bind(file).bind(version as i64).fetch_optional(&self.read_pool).await?;
        row.as_ref().map(decode).transpose()
    }
}
