use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection, SqlitePool};
use zen_agent_domain::*;
use zen_agent_ports::RepositoryStorePort;

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    for sql in [
        "CREATE TABLE IF NOT EXISTS repository_credentials(credential_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,project_id TEXT,credential_version INTEGER NOT NULL CHECK(credential_version>0),secret_ref TEXT NOT NULL,revoked INTEGER NOT NULL DEFAULT 0)",
        "CREATE TABLE IF NOT EXISTS repository_credential_versions(credential_id TEXT NOT NULL,credential_version INTEGER NOT NULL,secret_ref TEXT NOT NULL UNIQUE,PRIMARY KEY(credential_id,credential_version))",
        "CREATE TABLE IF NOT EXISTS repository_bindings(workspace_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,binding_id TEXT NOT NULL UNIQUE,binding_version INTEGER NOT NULL CHECK(binding_version>0),active INTEGER NOT NULL,body TEXT NOT NULL)",
        "CREATE TABLE IF NOT EXISTS session_repository_preparations(session_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,job_id TEXT NOT NULL UNIQUE,binding_json TEXT,credential_version INTEGER,state TEXT NOT NULL,size INTEGER NOT NULL CHECK(size>=0))",
        "CREATE TABLE IF NOT EXISTS repository_publish_candidates(candidate_id TEXT PRIMARY KEY,owner_id TEXT NOT NULL,session_id TEXT NOT NULL,body TEXT NOT NULL,expires_at INTEGER NOT NULL,state TEXT NOT NULL,bytes INTEGER NOT NULL CHECK(bytes>=0),approval_request_id TEXT UNIQUE)",
        "CREATE INDEX IF NOT EXISTS repository_candidates_owner ON repository_publish_candidates(owner_id,state)",
    ] { sqlx::query(sql).execute(pool).await?; }
    Ok(())
}

pub(super) async fn scope(
    conn: &mut SqliteConnection,
    owner: &UserId,
    workspace: &WorkspaceId,
) -> Result<Option<ProjectId>> {
    let row=sqlx::query("SELECT w.project_id FROM team_workspaces w JOIN team_users u ON u.user_id=w.owner_id WHERE w.workspace_id=? AND w.owner_id=? AND w.archived=0 AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000' AND (w.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=w.project_id AND p.enabled=1 AND m.user_id=w.owner_id))")
        .bind(&workspace.0).bind(owner.0.to_string()).fetch_optional(conn).await?.ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
    row.try_get::<Option<String>, _>("project_id")?
        .map(|p| uuid::Uuid::parse_str(&p).map(ProjectId).map_err(Into::into))
        .transpose()
}
fn credential(row: &SqliteRow) -> Result<RepositoryCredential> {
    Ok(RepositoryCredential {
        credential_id: row.try_get("credential_id")?,
        owner_id: UserId(uuid::Uuid::parse_str(row.try_get("owner_id")?)?),
        project_id: row
            .try_get::<Option<String>, _>("project_id")?
            .map(|p| uuid::Uuid::parse_str(&p).map(ProjectId))
            .transpose()?,
        credential_version: row.try_get::<i64, _>("credential_version")? as u64,
        secret_ref: row.try_get("secret_ref")?,
        revoked: row.try_get("revoked")?,
    })
}
pub(super) async fn scoped_credential(
    conn: &mut SqliteConnection,
    owner: &UserId,
    project: Option<&ProjectId>,
    id: &str,
) -> Result<RepositoryCredential> {
    let row=sqlx::query("SELECT c.* FROM repository_credentials c JOIN team_users u ON u.user_id=c.owner_id WHERE c.credential_id=? AND c.owner_id=? AND c.revoked=0 AND u.enabled=1 AND (c.project_id IS NULL OR (c.project_id IS ? AND EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=c.project_id AND p.enabled=1 AND m.user_id=c.owner_id)))")
        .bind(id).bind(owner.0.to_string()).bind(project.map(|p| p.0.to_string())).fetch_optional(conn).await?.ok_or_else(|| anyhow::anyhow!("repository.credential_unavailable"))?;
    credential(&row)
}

#[async_trait]
impl RepositoryStorePort for SqliteRuntimeStateStore {
    async fn begin_repository_candidate(
        &self,
        owner: &UserId,
        session: &SessionId,
        sha: &str,
        reserve: u64,
        limit: u64,
        now: i64,
    ) -> Result<RepositoryCandidateRecord> {
        super::repository_publish::begin(self, owner, session, sha, reserve, limit, now).await
    }
    async fn finish_repository_candidate(
        &self,
        candidate: &RepositoryPublishCandidate,
    ) -> Result<()> {
        super::repository_publish::finish(self, candidate).await
    }
    async fn repository_candidate(
        &self,
        owner: &UserId,
        id: &str,
    ) -> Result<Option<RepositoryCandidateRecord>> {
        super::repository_publish::get(self, owner, id).await
    }
    async fn claim_repository_publish(
        &self,
        owner: &UserId,
        id: &str,
        now: i64,
    ) -> Result<RepositoryCandidateRecord> {
        super::repository_publish::claim(self, owner, id, now).await
    }
    async fn settle_repository_candidate(
        &self,
        owner: &UserId,
        id: &str,
        state: &str,
        cleaned: bool,
        bytes: u64,
    ) -> Result<()> {
        super::repository_publish::settle(self, owner, id, state, cleaned, bytes).await
    }
    async fn pending_repository_candidates(
        &self,
        now: i64,
    ) -> Result<Vec<RepositoryCandidateRecord>> {
        super::repository_publish::pending(self, now).await
    }
    async fn begin_repository_preparation(
        &self,
        owner: &UserId,
        session: &SessionId,
        reserve: u64,
        private_limit: u64,
    ) -> Result<RepositoryPreparation> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let uid = owner.0.to_string();
        let sid = session.0.to_string();
        let workspace:String=sqlx::query_scalar("SELECT s.workspace_id FROM sessions s JOIN session_containers c ON c.session_id=s.session_id WHERE s.session_id=? AND s.owner_id=? AND c.state='Preparing'")
            .bind(&sid).bind(&uid).fetch_optional(&mut *tx).await?.ok_or_else(|| anyhow::anyhow!("repository.session_not_preparing"))?;
        let project = scope(&mut tx, owner, &WorkspaceId(workspace.clone())).await?;
        if let Some(row) = sqlx::query(
            "SELECT * FROM session_repository_preparations WHERE session_id=? AND owner_id=?",
        )
        .bind(&sid)
        .bind(&uid)
        .fetch_optional(&mut *tx)
        .await?
        {
            return preparation(&row);
        }
        let body: Option<String> = sqlx::query_scalar(
            "SELECT body FROM repository_bindings WHERE workspace_id=? AND owner_id=? AND active=1",
        )
        .bind(&workspace)
        .bind(&uid)
        .fetch_optional(&mut *tx)
        .await?;
        let binding: Option<RepositoryBinding> =
            body.as_ref().map(|v| serde_json::from_str(v)).transpose()?;
        let credential_version = if let Some(binding) = &binding {
            Some(
                scoped_credential(&mut tx, owner, project.as_ref(), &binding.credential_id)
                    .await?
                    .credential_version,
            )
        } else {
            None
        };
        let (state, size) = if binding.is_some() {
            super::repository_publish::capacity(&mut tx).await?;
            let used:i64=sqlx::query_scalar("SELECT COALESCE((SELECT SUM(v.size) FROM workspace_file_versions v JOIN workspace_files f ON f.file_id=v.file_id WHERE f.owner_id=?1),0)+COALESCE((SELECT SUM(size) FROM workspace_artifacts WHERE owner_id=?1),0)+COALESCE((SELECT SUM(size) FROM workspace_file_reservations WHERE owner_id=?1),0)+COALESCE((SELECT SUM(i.size) FROM session_input_snapshots i JOIN session_containers c ON c.session_id=i.session_id WHERE c.owner_id=?1 AND c.state!='Cleaned'),0)+COALESCE((SELECT SUM(size) FROM session_repository_preparations WHERE owner_id=?1),0)+COALESCE((SELECT SUM(bytes) FROM repository_publish_candidates WHERE owner_id=?1),0)").bind(&uid).fetch_one(&mut *tx).await?;
            ensure!(
                reserve > 0
                    && reserve <= i64::MAX as u64
                    && (used as u64)
                        .checked_add(reserve)
                        .is_some_and(|n| n <= private_limit),
                "workspace.quota_exceeded"
            );
            ("Fetching", reserve)
        } else {
            ("Skipped", 0)
        };
        let job_id = uuid::Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO session_repository_preparations(session_id,owner_id,job_id,binding_json,credential_version,state,size) VALUES(?,?,?,?,?,?,?)")
            .bind(&sid).bind(&uid).bind(&job_id).bind(&body).bind(credential_version.map(|v|v as i64)).bind(state).bind(size as i64).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(RepositoryPreparation {
            job_id,
            session_id: session.clone(),
            owner_id: *owner,
            binding,
            credential_version,
            state: state.into(),
            size,
        })
    }
    async fn finish_repository_preparation(
        &self,
        owner: &UserId,
        session: &SessionId,
        actual: u64,
    ) -> Result<()> {
        let result=sqlx::query("UPDATE session_repository_preparations SET state='Ready',size=? WHERE session_id=? AND owner_id=? AND state='Fetching' AND size>=? AND EXISTS(SELECT 1 FROM sessions s WHERE s.session_id=session_repository_preparations.session_id AND s.repository_binding_id IS NOT NULL)")
            .bind(i64::try_from(actual)?).bind(session.0.to_string()).bind(owner.0.to_string()).bind(i64::try_from(actual)?).execute(&self.pool).await?;
        ensure!(
            result.rows_affected() == 1,
            "repository.preparation_changed"
        );
        Ok(())
    }
    async fn fail_repository_preparation(
        &self,
        owner: &UserId,
        session: &SessionId,
        cleaned: bool,
        preserve: bool,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE session_repository_preparations SET state=?,size=CASE WHEN ? THEN 0 ELSE size END WHERE session_id=? AND owner_id=? AND state IN ('Fetching','Uncertain')")
            .bind(if !cleaned {"Uncertain"} else if preserve {"NeedsAttention"} else {"Failed"}).bind(cleaned && !preserve).bind(session.0.to_string()).bind(owner.0.to_string()).execute(&mut *tx).await?;
        if !cleaned || preserve {
            sqlx::query(
                "UPDATE session_containers SET needs_attention=1 WHERE session_id=? AND owner_id=?",
            )
            .bind(session.0.to_string())
            .bind(owner.0.to_string())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    async fn pending_repository_preparations(&self) -> Result<Vec<RepositoryPreparation>> {
        sqlx::query("SELECT * FROM session_repository_preparations WHERE state IN ('Fetching','Uncertain') ORDER BY session_id").fetch_all(&self.pool).await?.iter().map(preparation).collect()
    }
    async fn repository_credential(&self, id: &str) -> Result<Option<RepositoryCredential>> {
        sqlx::query("SELECT * FROM repository_credentials WHERE credential_id=?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(credential)
            .transpose()
    }
    async fn put_repository_credential(
        &self,
        owner: &UserId,
        project: Option<&ProjectId>,
        id: &str,
        secret_ref: &str,
        expected: Option<u64>,
    ) -> Result<RepositoryCredential> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let uid = owner.0.to_string();
        let pid = project.map(|p| p.0.to_string());
        let allowed: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM team_users u WHERE user_id=? AND enabled=1 AND user_id!='00000000-0000-0000-0000-000000000000' AND (? IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=? AND p.enabled=1 AND m.user_id=u.user_id)))")
            .bind(&uid).bind(&pid).bind(&pid).fetch_one(&mut *tx).await?;
        ensure!(allowed, "repository.owner_or_project_unavailable");
        let old = sqlx::query("SELECT * FROM repository_credentials WHERE credential_id=?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        let version = if let Some(row) = old {
            let old = credential(&row)?;
            ensure!(
                old.owner_id == *owner && old.project_id.as_ref() == project,
                "repository.credential_scope_immutable"
            );
            ensure!(
                Some(old.credential_version) == expected,
                "repository.credential_conflict"
            );
            old.credential_version
                .checked_add(1)
                .filter(|v| *v <= i64::MAX as u64)
                .ok_or_else(|| anyhow::anyhow!("repository.version_exhausted"))?
        } else {
            ensure!(expected.is_none(), "repository.credential_conflict");
            1
        };
        sqlx::query("INSERT INTO repository_credential_versions(credential_id,credential_version,secret_ref) VALUES(?,?,?)").bind(id).bind(version as i64).bind(secret_ref).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO repository_credentials(credential_id,owner_id,project_id,credential_version,secret_ref,revoked) VALUES(?,?,?,?,?,0) ON CONFLICT(credential_id) DO UPDATE SET credential_version=excluded.credential_version,secret_ref=excluded.secret_ref,revoked=0")
            .bind(id).bind(&uid).bind(&pid).bind(version as i64).bind(secret_ref).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(RepositoryCredential {
            credential_id: id.into(),
            owner_id: *owner,
            project_id: project.copied(),
            credential_version: version,
            secret_ref: secret_ref.into(),
            revoked: false,
        })
    }
    async fn revoke_repository_credential(&self, id: &str) -> Result<RepositoryCredential> {
        let row=sqlx::query("UPDATE repository_credentials SET credential_version=credential_version+1,revoked=1 WHERE credential_id=? AND credential_version<9223372036854775807 RETURNING *")
            .bind(id).fetch_optional(&self.pool).await?.ok_or_else(|| anyhow::anyhow!("repository.credential_unavailable"))?;
        credential(&row)
    }
    async fn get_repository_binding(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
    ) -> Result<Option<RepositoryBinding>> {
        let mut tx = self.pool.begin().await?;
        scope(&mut tx, owner, workspace).await?;
        let body: Option<String> = sqlx::query_scalar(
            "SELECT body FROM repository_bindings WHERE workspace_id=? AND owner_id=? AND active=1",
        )
        .bind(&workspace.0)
        .bind(owner.0.to_string())
        .fetch_optional(&mut *tx)
        .await?;
        body.map(|v| serde_json::from_str(&v).map_err(Into::into))
            .transpose()
    }
    async fn bind_repository(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        input: &RepositoryBindingInput,
    ) -> Result<RepositoryBinding> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let project = scope(&mut tx, owner, workspace).await?;
        scoped_credential(&mut tx, owner, project.as_ref(), &input.credential_id).await?;
        let old=sqlx::query("SELECT binding_id,binding_version FROM repository_bindings WHERE workspace_id=? AND owner_id=?").bind(&workspace.0).bind(owner.0.to_string()).fetch_optional(&mut *tx).await?;
        let (id, version) = if let Some(row) = old {
            let v = row.try_get::<i64, _>("binding_version")? as u64;
            ensure!(
                input.expected_version == Some(v) && v < i64::MAX as u64,
                "repository.binding_conflict"
            );
            (
                RepositoryBindingId(uuid::Uuid::parse_str(row.try_get("binding_id")?)?),
                v + 1,
            )
        } else {
            ensure!(
                input.expected_version.is_none(),
                "repository.binding_conflict"
            );
            (RepositoryBindingId(uuid::Uuid::new_v4()), 1)
        };
        let binding = RepositoryBinding {
            binding_id: id,
            owner_id: *owner,
            workspace_id: workspace.clone(),
            project_id: project,
            remote_url: input.remote_url.clone(),
            default_ref: input.default_ref.clone(),
            credential_id: input.credential_id.clone(),
            binding_version: version,
            publish_enabled: input.publish_enabled,
        };
        sqlx::query("INSERT INTO repository_bindings(workspace_id,owner_id,binding_id,binding_version,active,body) VALUES(?,?,?,?,1,?) ON CONFLICT(workspace_id) DO UPDATE SET binding_version=excluded.binding_version,active=1,body=excluded.body")
            .bind(&workspace.0).bind(owner.0.to_string()).bind(id.0.to_string()).bind(version as i64).bind(serde_json::to_string(&binding)?).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(binding)
    }
    async fn unbind_repository(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        expected: u64,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        scope(&mut tx, owner, workspace).await?;
        ensure!(expected < i64::MAX as u64, "repository.binding_conflict");
        let result=sqlx::query("UPDATE repository_bindings SET active=0,binding_version=binding_version+1 WHERE workspace_id=? AND owner_id=? AND active=1 AND binding_version=?")
            .bind(&workspace.0).bind(owner.0.to_string()).bind(expected as i64).execute(&mut *tx).await?;
        ensure!(result.rows_affected() == 1, "repository.binding_conflict");
        tx.commit().await?;
        Ok(())
    }
    async fn validate_repository_binding(
        &self,
        owner: &UserId,
        binding: &RepositoryBinding,
        version: u64,
    ) -> Result<RepositoryCredential> {
        let mut tx = self.pool.begin().await?;
        let project = scope(&mut tx, owner, &binding.workspace_id).await?;
        let body:Option<String>=sqlx::query_scalar("SELECT body FROM repository_bindings WHERE workspace_id=? AND owner_id=? AND binding_id=? AND binding_version=? AND active=1")
            .bind(&binding.workspace_id.0).bind(owner.0.to_string()).bind(binding.binding_id.0.to_string()).bind(i64::try_from(binding.binding_version)?).fetch_optional(&mut *tx).await?;
        let current: RepositoryBinding = serde_json::from_str(
            &body.ok_or_else(|| anyhow::anyhow!("repository.binding_changed"))?,
        )?;
        ensure!(
            current == *binding && current.project_id == project,
            "repository.binding_changed"
        );
        let credential =
            scoped_credential(&mut tx, owner, project.as_ref(), &binding.credential_id).await?;
        ensure!(
            credential.credential_version == version,
            "repository.credential_changed"
        );
        Ok(credential)
    }
}
fn preparation(row: &SqliteRow) -> Result<RepositoryPreparation> {
    Ok(RepositoryPreparation {
        job_id: row.try_get("job_id")?,
        session_id: SessionId(uuid::Uuid::parse_str(row.try_get("session_id")?)?),
        owner_id: UserId(uuid::Uuid::parse_str(row.try_get("owner_id")?)?),
        binding: row
            .try_get::<Option<String>, _>("binding_json")?
            .map(|v| serde_json::from_str(&v))
            .transpose()?,
        credential_version: row
            .try_get::<Option<i64>, _>("credential_version")?
            .map(|v| v as u64),
        state: row.try_get("state")?,
        size: row.try_get::<i64, _>("size")? as u64,
    })
}
