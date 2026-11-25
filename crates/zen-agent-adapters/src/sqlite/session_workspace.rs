use super::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::{Row, SqlitePool};
use zen_agent_domain::{
    SessionId, SessionInput, SessionInputSnapshot, SessionWorkspaceMaintenance,
    SessionWorkspaceState, UserId,
};
use zen_agent_ports::SessionWorkspaceStorePort;

pub(super) async fn install(pool: &SqlitePool) -> Result<()> {
    for statement in [
        "CREATE TABLE IF NOT EXISTS session_containers(session_id TEXT PRIMARY KEY REFERENCES sessions(session_id),owner_id TEXT NOT NULL,state TEXT NOT NULL CHECK(state IN ('Preparing','Ready','Failed','Cleaned')),slot_reserved INTEGER NOT NULL DEFAULT 0,last_activity INTEGER NOT NULL,needs_attention INTEGER NOT NULL DEFAULT 0)",
        "CREATE INDEX IF NOT EXISTS session_containers_capacity ON session_containers(slot_reserved,owner_id)",
        "CREATE TABLE IF NOT EXISTS session_storage_measurements(session_id TEXT PRIMARY KEY REFERENCES session_containers(session_id),owner_id TEXT NOT NULL,bytes INTEGER CHECK(bytes>=0),needs_review INTEGER NOT NULL,admitted INTEGER NOT NULL DEFAULT 0,measured_at INTEGER NOT NULL)",
        "CREATE TABLE IF NOT EXISTS session_input_snapshots(session_id TEXT NOT NULL REFERENCES session_containers(session_id),input_index INTEGER NOT NULL,input_json TEXT NOT NULL,size INTEGER NOT NULL CHECK(size>=0),copied INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(session_id,input_index))",
    ] {sqlx::query(statement).execute(pool).await?;}
    super::schema::ensure_column(pool, "session_containers", "recovery_error", "TEXT").await?;
    Ok(())
}

#[async_trait]
impl SessionWorkspaceStorePort for SqliteRuntimeStateStore {
    async fn record_session_storage(
        &self,
        owner: &UserId,
        session: &SessionId,
        bytes: Option<u64>,
        platform_limit: u64,
    ) -> Result<bool> {
        super::team_storage::record_session_storage(self, owner, session, bytes, platform_limit)
            .await
    }
    async fn session_workspace(
        &self,
        owner: &UserId,
        session: &SessionId,
    ) -> Result<Option<SessionWorkspaceState>> {
        let mut tx = self.pool.begin().await?;
        let Some(row) =
            sqlx::query("SELECT * FROM session_containers WHERE owner_id=? AND session_id=?")
                .bind(owner.0.to_string())
                .bind(session.0.to_string())
                .fetch_optional(&mut *tx)
                .await?
        else {
            return Ok(None);
        };
        let rows=sqlx::query("SELECT input_json,size,copied FROM session_input_snapshots WHERE session_id=? ORDER BY input_index").bind(session.0.to_string()).fetch_all(&mut *tx).await?;
        let inputs = rows
            .iter()
            .map(|r| {
                Ok(SessionInputSnapshot {
                    input: serde_json::from_str(r.try_get("input_json")?)?,
                    size: r.try_get::<i64, _>("size")? as u64,
                    copied: r.try_get("copied")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(SessionWorkspaceState {
            state: row.try_get("state")?,
            inputs,
            slot_reserved: row.try_get("slot_reserved")?,
            last_activity: row.try_get("last_activity")?,
            needs_attention: row.try_get("needs_attention")?,
        }))
    }

    async fn freeze_session_inputs(
        &self,
        owner: &UserId,
        session: &SessionId,
        inputs: &[SessionInputSnapshot],
        private_limit: u64,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = session.0.to_string();
        let uid = owner.0.to_string();
        let allowed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions s JOIN team_users u ON u.user_id=s.owner_id JOIN team_workspaces w ON w.workspace_id=s.workspace_id AND w.owner_id=s.owner_id WHERE s.session_id=? AND s.owner_id=? AND u.enabled=1 AND w.archived=0 AND (s.project_id IS NULL OR EXISTS(SELECT 1 FROM team_project_members m JOIN team_projects p ON p.project_id=m.project_id WHERE m.project_id=s.project_id AND m.user_id=s.owner_id AND p.enabled=1)))").bind(&id).bind(&uid).fetch_one(&mut *tx).await?;
        ensure!(allowed, "workspace.not_found");
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM session_containers WHERE session_id=?)",
        )
        .bind(&id)
        .fetch_one(&mut *tx)
        .await?;
        ensure!(!exists, "session.inputs_already_frozen");
        let quota: i64 = sqlx::query_scalar(
            "SELECT u.max_concurrent_sessions FROM team_users u JOIN sessions s ON s.owner_id=u.user_id WHERE u.user_id=? AND u.enabled=1 AND s.session_id=? AND s.governance_stop_required=0 AND (s.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=u.user_id))",
        )
        .bind(&uid)
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        ensure!(quota >= 0, "session.invalid_quota");
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM session_containers WHERE slot_reserved=1")
                .fetch_one(&mut *tx)
                .await?;
        let own: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM session_containers WHERE slot_reserved=1 AND owner_id=?",
        )
        .bind(&uid)
        .fetch_one(&mut *tx)
        .await?;
        let max_global = i64::from(self.max_global_sessions());
        ensure!(
            count < max_global && own < quota,
            "session.container_capacity"
        );
        let additional = inputs.iter().try_fold(0_u64, |sum, i| {
            sum.checked_add(i.size)
                .ok_or_else(|| anyhow::anyhow!("workspace.quota_exceeded"))
        })?;
        super::team_storage::ensure_owner_storage_capacity(
            &mut tx,
            owner,
            additional,
            private_limit,
        )
        .await?;
        sqlx::query("INSERT INTO session_containers(session_id,owner_id,state,slot_reserved,last_activity) VALUES(?,?,'Preparing',1,unixepoch())").bind(&id).bind(&uid).execute(&mut *tx).await?;
        for (index, input) in inputs.iter().enumerate() {
            if let SessionInput::WorkspaceFile {
                file_id,
                version,
                sha256,
                ..
            } = &input.input
            {
                let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workspace_files f JOIN workspace_file_versions v ON v.file_id=f.file_id JOIN sessions s ON s.session_id=? WHERE f.owner_id=? AND f.workspace_id=s.workspace_id AND f.file_id=? AND v.version=? AND v.sha256=? AND v.size=?)").bind(&id).bind(&uid).bind(file_id).bind(*version as i64).bind(sha256).bind(input.size as i64).fetch_one(&mut *tx).await?;
                ensure!(valid, "workspace.not_found");
                sqlx::query("INSERT OR IGNORE INTO workspace_file_references(file_id,version,reference_kind,reference_id) VALUES(?,?,'session',?)").bind(file_id).bind(*version as i64).bind(&id).execute(&mut *tx).await?;
            }
            if let SessionInput::ProjectDocument {
                project_id,
                document_id,
                version,
                sha256,
                ..
            } = &input.input
            {
                let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project_documents d JOIN project_document_versions v ON v.document_id=d.document_id JOIN team_projects p ON p.project_id=d.project_id JOIN team_project_members m ON m.project_id=p.project_id WHERE d.project_id=? AND d.document_id=? AND v.version=? AND v.sha256=? AND v.size=? AND m.user_id=? AND p.enabled=1)")
                    .bind(project_id.0.to_string()).bind(document_id).bind(*version as i64).bind(sha256).bind(input.size as i64).bind(&uid).fetch_one(&mut *tx).await?;
                ensure!(valid, "workspace.not_found");
            }
            sqlx::query("INSERT INTO session_input_snapshots(session_id,input_index,input_json,size) VALUES(?,?,?,?)").bind(&id).bind(index as i64).bind(serde_json::to_string(&input.input)?).bind(input.size as i64).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn mark_session_input_copied(
        &self,
        owner: &UserId,
        session: &SessionId,
        index: usize,
    ) -> Result<()> {
        sqlx::query("UPDATE session_input_snapshots SET copied=1 WHERE session_id=? AND input_index=? AND EXISTS(SELECT 1 FROM session_containers c WHERE c.session_id=session_input_snapshots.session_id AND c.owner_id=? AND c.state='Preparing')").bind(session.0.to_string()).bind(index as i64).bind(owner.0.to_string()).execute(&self.pool).await?;
        Ok(())
    }

    async fn reserve_session_container(&self, owner: &UserId, session: &SessionId) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let id = session.0.to_string();
        let uid = owner.0.to_string();
        let quota: i64 = sqlx::query_scalar(
            "SELECT u.max_concurrent_sessions FROM team_users u JOIN sessions s ON s.owner_id=u.user_id WHERE u.user_id=? AND u.enabled=1 AND s.session_id=? AND s.governance_stop_required=0 AND (s.project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=u.user_id))",
        )
        .bind(&uid)
        .bind(&id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        ensure!(quota >= 0, "session.invalid_quota");
        let reserved:Option<bool>=sqlx::query_scalar("SELECT slot_reserved FROM session_containers WHERE session_id=? AND owner_id=? AND state!='Cleaned'").bind(&id).bind(&uid).fetch_optional(&mut *tx).await?;
        ensure!(reserved.is_some(), "session.not_prepared");
        if reserved == Some(false) {
            let count: i64 =
                sqlx::query_scalar("SELECT count(*) FROM session_containers WHERE slot_reserved=1")
                    .fetch_one(&mut *tx)
                    .await?;
            let own: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM session_containers WHERE slot_reserved=1 AND owner_id=?",
            )
            .bind(&uid)
            .fetch_one(&mut *tx)
            .await?;
            let max_global = i64::from(self.max_global_sessions());
            ensure!(
                count < max_global && own < quota,
                "session.container_capacity"
            );
            sqlx::query(
                "UPDATE session_containers SET slot_reserved=1 WHERE session_id=? AND owner_id=?",
            )
            .bind(&id)
            .bind(&uid)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn set_session_container_state(
        &self,
        owner: &UserId,
        session: &SessionId,
        state: &str,
        release_slot: bool,
    ) -> Result<()> {
        ensure!(
            matches!(state, "Preparing" | "Ready" | "Failed" | "Cleaned"),
            "session.invalid_state"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let result=sqlx::query("UPDATE session_containers SET state=?,slot_reserved=CASE WHEN ? THEN 0 ELSE slot_reserved END WHERE owner_id=? AND session_id=?").bind(state).bind(release_slot).bind(owner.0.to_string()).bind(session.0.to_string()).execute(&mut *tx).await?;
        ensure!(result.rows_affected() == 1, "session.not_prepared");
        if state == "Cleaned" {
            sqlx::query("DELETE FROM workspace_file_references WHERE reference_kind='session' AND reference_id=?").bind(session.0.to_string()).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn touch_session_container(
        &self,
        owner: &UserId,
        session: &SessionId,
        now: i64,
    ) -> Result<()> {
        sqlx::query(
            "UPDATE session_containers SET last_activity=? WHERE owner_id=? AND session_id=?",
        )
        .bind(now)
        .bind(owner.0.to_string())
        .bind(session.0.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
    async fn session_workspace_maintenance(
        &self,
        after: &str,
    ) -> Result<Vec<SessionWorkspaceMaintenance>> {
        let rows=sqlx::query("SELECT c.owner_id,c.session_id,c.last_activity,(EXISTS(SELECT 1 FROM tasks t WHERE t.session_id=c.session_id AND t.lifecycle_state NOT IN ('SUCCEEDED','FAILED','CANCELED','COMPLETED')) OR EXISTS(SELECT 1 FROM scoped_approval_requests_v1 a WHERE a.session_id=c.session_id AND a.lifecycle_state IN ('PENDING','APPROVED')) OR EXISTS(SELECT 1 FROM background_jobs b WHERE b.session_id=c.session_id AND b.lifecycle_state NOT IN ('SUCCEEDED','FAILED','CANCELED','COMPLETED'))) AS busy FROM session_containers c WHERE c.state!='Cleaned' AND c.session_id>? ORDER BY c.session_id LIMIT 100").bind(after).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| {
                Ok(SessionWorkspaceMaintenance {
                    owner_id: UserId(uuid::Uuid::parse_str(r.try_get("owner_id")?)?),
                    session_id: SessionId(uuid::Uuid::parse_str(r.try_get("session_id")?)?),
                    last_activity: r.try_get("last_activity")?,
                    busy: r.try_get("busy")?,
                })
            })
            .collect()
    }
    async fn session_recovery_error(
        &self,
        owner: &UserId,
        session: &SessionId,
    ) -> Result<Option<String>> {
        Ok(sqlx::query_scalar::<_, Option<String>>(
            "SELECT recovery_error FROM session_containers WHERE owner_id=? AND session_id=?",
        )
        .bind(owner.0.to_string())
        .bind(session.0.to_string())
        .fetch_optional(&self.pool)
        .await?
        .flatten())
    }

    async fn set_session_recovery_error(
        &self,
        owner: &UserId,
        session: &SessionId,
        reason: Option<&str>,
    ) -> Result<bool> {
        let result = sqlx::query(
            "UPDATE session_containers SET recovery_error=?1, state=CASE WHEN ?1 IS NULL THEN state ELSE 'Failed' END WHERE owner_id=?2 AND session_id=?3 AND state!='Cleaned' AND recovery_error IS NOT ?1",
        )
        .bind(reason)
        .bind(owner.0.to_string())
        .bind(session.0.to_string())
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    async fn sessions_pending_recovery(
        &self,
        after: &str,
    ) -> Result<Vec<SessionWorkspaceMaintenance>> {
        let rows = sqlx::query(
            "SELECT owner_id,session_id,last_activity FROM session_containers WHERE state!='Cleaned' AND recovery_error IS NOT NULL AND session_id>? ORDER BY session_id LIMIT 100",
        )
        .bind(after)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(SessionWorkspaceMaintenance {
                    owner_id: UserId(uuid::Uuid::parse_str(row.try_get("owner_id")?)?),
                    session_id: SessionId(uuid::Uuid::parse_str(row.try_get("session_id")?)?),
                    last_activity: row.try_get("last_activity")?,
                    busy: false,
                })
            })
            .collect()
    }

    async fn set_session_needs_attention(&self, owner: &UserId, session: &SessionId) -> Result<()> {
        sqlx::query(
            "UPDATE session_containers SET needs_attention=1 WHERE owner_id=? AND session_id=?",
        )
        .bind(owner.0.to_string())
        .bind(session.0.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
