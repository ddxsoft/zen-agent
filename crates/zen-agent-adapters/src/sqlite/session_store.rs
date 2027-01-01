use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use std::path::{Path, PathBuf};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ExecutionOrigin, SessionAuthorityRestriction, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{SessionListQuery, SessionStorePort};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl SessionStorePort for SqliteRuntimeStateStore {
    async fn is_internal_subagent_session(&self, id: &SessionId) -> Result<bool> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE session_id = ? AND session_kind = 'subagent')",
        ).bind(id.0.to_string()).fetch_one(&self.read_pool).await?)
    }

    async fn freeze_session_repository(
        &self,
        owner: &zen_agent_domain::UserId,
        id: &SessionId,
        snapshot: &zen_agent_domain::SessionRepositorySnapshot,
    ) -> Result<()> {
        anyhow::ensure!(
            zen_agent_domain::valid_repository_sha(&snapshot.base_sha)
                && snapshot.head_branch == format!("zen/{}/{}", owner.0, id.0),
            "repository.invalid_snapshot"
        );
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let workspace: String = sqlx::query_scalar(
            "SELECT workspace_id FROM sessions WHERE session_id=? AND owner_id=?",
        )
        .bind(id.0.to_string())
        .bind(owner.0.to_string())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| anyhow!("workspace.not_found"))?;
        super::repository::scope(&mut tx, owner, &zen_agent_domain::WorkspaceId(workspace)).await?;
        let result=sqlx::query("UPDATE sessions SET repository_binding_id=?,repository_binding_version=?,base_sha=?,head_branch=? WHERE session_id=? AND owner_id=? AND repository_binding_id IS NULL AND repository_binding_version IS NULL AND base_sha IS NULL AND head_branch IS NULL AND EXISTS(SELECT 1 FROM session_containers c WHERE c.session_id=sessions.session_id AND c.owner_id=sessions.owner_id AND c.state='Preparing') AND EXISTS(SELECT 1 FROM repository_bindings b JOIN repository_credentials rc ON rc.credential_id=json_extract(b.body,'$.credential_id') AND rc.owner_id=b.owner_id WHERE b.workspace_id=sessions.workspace_id AND b.owner_id=sessions.owner_id AND b.active=1 AND b.binding_id=? AND b.binding_version=? AND rc.credential_version=? AND rc.revoked=0 AND (rc.project_id IS NULL OR rc.project_id IS sessions.project_id))")
            .bind(snapshot.binding_id.0.to_string()).bind(i64::try_from(snapshot.binding_version)?).bind(&snapshot.base_sha).bind(&snapshot.head_branch).bind(id.0.to_string()).bind(owner.0.to_string()).bind(snapshot.binding_id.0.to_string()).bind(i64::try_from(snapshot.binding_version)?).bind(i64::try_from(snapshot.credential_version)?).execute(&mut *tx).await?;
        anyhow::ensure!(
            result.rows_affected() == 1,
            "repository.snapshot_already_frozen_or_changed"
        );
        tx.commit().await?;
        Ok(())
    }
    async fn authorize_execution(
        &self,
        task: &zen_agent_domain::TaskRecord,
        actor: Option<&zen_agent_domain::ActorContext>,
    ) -> Result<()> {
        super::team_execution::authorize_task(&mut *self.pool.acquire().await?, task, actor).await
    }
    async fn restore_execution_actor(
        &self,
        task: &zen_agent_domain::TaskId,
    ) -> Result<Option<zen_agent_domain::ActorContext>> {
        super::team_execution::restore_actor(&self.pool, task).await
    }

    async fn get_session_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        let row = sqlx::query("SELECT s.* FROM sessions s WHERE s.owner_id=?1 AND s.governance_stop_required=0 AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) AND s.session_id=?2").bind(owner.0.to_string()).bind(id.0.to_string()).fetch_optional(&self.read_pool).await?;
        row.map(map_session_row).transpose()
    }
    async fn list_sessions_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        query: SessionListQuery,
        after: Option<&SessionId>,
    ) -> Result<Vec<SessionRecord>> {
        self.list_sessions_for_owner_in_workspace(owner, None, query, after)
            .await
    }
    async fn list_sessions_for_owner_in_workspace(
        &self,
        owner: &zen_agent_domain::UserId,
        workspace_id: Option<&str>,
        query: SessionListQuery,
        after: Option<&SessionId>,
    ) -> Result<Vec<SessionRecord>> {
        let rows = sqlx::query("SELECT s.* FROM sessions s LEFT JOIN sessions c ON c.session_id=?4 AND c.owner_id=?1 AND c.session_kind='user' WHERE s.owner_id=?1 AND s.session_kind='user' AND s.governance_stop_required=0 AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) AND (?2 IS NULL OR s.workspace_id=?2) AND (?3 IS NULL OR s.lifecycle_state=?3) AND (?4 IS NULL OR (c.session_id IS NOT NULL AND (julianday(s.created_at)<julianday(c.created_at) OR (julianday(s.created_at)=julianday(c.created_at) AND s.session_id<c.session_id)))) ORDER BY julianday(s.created_at) DESC, s.session_id DESC LIMIT ?5")
            .bind(owner.0.to_string())
            .bind(workspace_id)
            .bind(query.status_filter.as_ref().map(|state| state.as_str()))
            .bind(after.map(|id| id.0.to_string()))
            .bind(query.bounded_limit() as i64)
            .fetch_all(&self.read_pool)
            .await?;
        rows.into_iter().map(map_session_row).collect()
    }

    async fn list_history_session_candidates_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        workspace: &str,
        project: Option<&zen_agent_domain::ProjectId>,
        after: Option<&SessionId>,
        limit: u16,
    ) -> Result<Vec<SessionRecord>> {
        let rows=sqlx::query("SELECT * FROM sessions WHERE owner_id=?1 AND workspace_id=?2 AND project_id IS ?3 AND session_id>?4 AND session_kind='user' AND (owner_id='00000000-0000-0000-0000-000000000000' OR EXISTS(SELECT 1 FROM team_users WHERE user_id=sessions.owner_id AND enabled=1)) AND (project_id IS NULL OR EXISTS(SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=sessions.project_id AND p.enabled=1 AND m.user_id=sessions.owner_id)) ORDER BY session_id LIMIT ?5").bind(owner.0.to_string()).bind(workspace).bind(project.map(|id|id.0.to_string())).bind(after.map(|id|id.0.to_string()).unwrap_or_default()).bind(i64::from(limit.clamp(1,128))).fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_session_row).collect()
    }
    async fn list_history_session_candidates(
        &self,
        workspace_id: &str,
        after: Option<&SessionId>,
        limit: u16,
    ) -> Result<Vec<SessionRecord>> {
        anyhow::ensure!(
            (1..=128).contains(&limit),
            "history.invalid_scope_page_limit"
        );
        let rows = sqlx::query("SELECT owner_id,project_id,repository_binding_id,repository_binding_version,base_sha,head_branch,session_id,workspace_id,lifecycle_state,created_at,updated_at,authorization_root,working_directory FROM sessions WHERE workspace_id=?1 AND session_kind='user' AND session_id>?2 ORDER BY session_id LIMIT ?3")
            .bind(workspace_id).bind(after.map(|id| id.0.to_string()).unwrap_or_default())
            .bind(i64::from(limit)).fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_session_row).collect()
    }

    async fn session_authority_restriction(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionAuthorityRestriction> {
        let value: String = sqlx::query_scalar(
            "SELECT ingress_authority_restriction FROM sessions WHERE session_id=?",
        )
        .bind(session_id.0.to_string())
        .fetch_one(&self.read_pool)
        .await?;
        SessionAuthorityRestriction::from_persistence(&value)
    }

    async fn restrict_session_ingress(
        &self,
        session_id: &SessionId,
        origin: Option<ExecutionOrigin>,
    ) -> Result<SessionAuthorityRestriction> {
        if origin == Some(ExecutionOrigin::LocalInteractive) {
            anyhow::bail!("session.ingress_restriction.promotion_denied");
        }
        // RETURNING observes the winner of this write, not a racy later lookup.
        let value: String = sqlx::query_scalar("UPDATE sessions SET ingress_authority_restriction=CASE WHEN ingress_authority_restriction IN ('local_capable','unclassified') THEN ? ELSE ingress_authority_restriction END WHERE session_id=? RETURNING ingress_authority_restriction")
            .bind(origin.map(ExecutionOrigin::as_str).unwrap_or("unclassified")).bind(session_id.0.to_string()).fetch_one(&self.pool).await?;
        SessionAuthorityRestriction::from_persistence(&value)
    }

    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord> {
        sqlx::query(
            r#"
            INSERT INTO sessions (
                session_id, workspace_id, lifecycle_state, created_at, updated_at,
                authorization_root, working_directory, ingress_authority_restriction,owner_id,project_id,repository_binding_id,repository_binding_version,base_sha,head_branch
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, CASE WHEN ?8='00000000-0000-0000-0000-000000000000' THEN 'local_capable' ELSE 'unclassified' END,?8,?9,?10,?11,?12,?13)
            "#,
        )
        .bind(session.session_id.0.to_string())
        .bind(session.workspace_id.clone())
        .bind(session.lifecycle_state.as_str())
        .bind(format_timestamp(session.created_at)?)
        .bind(format_timestamp(session.updated_at)?)
        .bind(path_text(&session.authorization_root)?)
        .bind(path_text(&session.working_directory)?)
        .bind(session.owner_id.0.to_string())
        .bind(session.project_id.map(|id| id.0.to_string()))
        .bind(session.repository_binding_id.map(|id| id.0.to_string()))
        .bind(session.repository_binding_version.map(i64::try_from).transpose()?)
        .bind(&session.base_sha)
        .bind(&session.head_branch)
        .execute(&self.pool)
        .await?;

        Ok(session)
    }

    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT owner_id,project_id,repository_binding_id,repository_binding_version,base_sha,head_branch,session_id, workspace_id, lifecycle_state, created_at, updated_at,
                   authorization_root, working_directory
            FROM sessions
            WHERE session_id = ?1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_session_row).transpose()
    }

    async fn get_local_session_for_readiness(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<SessionRecord>> {
        let row = sqlx::query(
            "SELECT * FROM sessions WHERE session_id = ?1 AND owner_id = ?2
               AND project_id IS NULL AND session_kind = 'user'",
        )
        .bind(session_id.0.to_string())
        .bind(zen_agent_domain::UserId::local_single_user().0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.map(map_session_row).transpose()
    }

    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord> {
        let result = sqlx::query(
            r#"
            UPDATE sessions
            SET lifecycle_state = ?3, updated_at = ?4,
                authorization_root = ?5, working_directory = ?6
            WHERE session_id = ?1 AND workspace_id=?2 AND owner_id=?7 AND project_id IS ?8
              AND repository_binding_id IS ?9 AND repository_binding_version IS ?10
              AND base_sha IS ?11 AND head_branch IS ?12
            "#,
        )
        .bind(session.session_id.0.to_string())
        .bind(session.workspace_id.clone())
        .bind(session.lifecycle_state.as_str())
        .bind(format_timestamp(session.updated_at)?)
        .bind(path_text(&session.authorization_root)?)
        .bind(path_text(&session.working_directory)?)
        .bind(session.owner_id.0.to_string())
        .bind(session.project_id.map(|id| id.0.to_string()))
        .bind(session.repository_binding_id.map(|id| id.0.to_string()))
        .bind(
            session
                .repository_binding_version
                .map(i64::try_from)
                .transpose()?,
        )
        .bind(&session.base_sha)
        .bind(&session.head_branch)
        .execute(&self.pool)
        .await?;

        anyhow::ensure!(
            result.rows_affected() == 1,
            "session.ownership_immutable_or_not_found"
        );
        Ok(session)
    }

    async fn list_sessions(&self, query: SessionListQuery) -> Result<Vec<SessionRecord>> {
        let limit = query.bounded_limit() as i64;
        let rows = if let Some(status) = query.status_filter {
            sqlx::query(
                r#"
                SELECT s.owner_id,s.project_id,s.repository_binding_id,s.repository_binding_version,s.base_sha,s.head_branch,s.session_id, s.workspace_id, s.lifecycle_state, s.created_at, s.updated_at,
                       s.authorization_root, s.working_directory
                FROM sessions s
                LEFT JOIN (
                    SELECT session_id, MAX(recorded_at) AS latest_event_at
                    FROM runtime_events
                    GROUP BY session_id
                ) e ON e.session_id = s.session_id
                WHERE s.lifecycle_state = ?1 AND s.session_kind = 'user'
                ORDER BY COALESCE(e.latest_event_at, s.updated_at) DESC,
                         s.updated_at DESC,
                         s.created_at DESC,
                         s.session_id DESC
                LIMIT ?2
                "#,
            )
            .bind(status.as_str())
            .bind(limit)
            .fetch_all(&self.read_pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT s.owner_id,s.project_id,s.repository_binding_id,s.repository_binding_version,s.base_sha,s.head_branch,s.session_id, s.workspace_id, s.lifecycle_state, s.created_at, s.updated_at,
                       s.authorization_root, s.working_directory
                FROM sessions s
                LEFT JOIN (
                    SELECT session_id, MAX(recorded_at) AS latest_event_at
                    FROM runtime_events
                    GROUP BY session_id
                ) e ON e.session_id = s.session_id
                WHERE s.session_kind = 'user'
                ORDER BY COALESCE(e.latest_event_at, s.updated_at) DESC,
                         s.updated_at DESC,
                         s.created_at DESC,
                         s.session_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit)
            .fetch_all(&self.read_pool)
            .await?
        };

        rows.into_iter().map(map_session_row).collect()
    }

    async fn list_user_sessions_for_workspace(
        &self,
        workspace_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SessionRecord>> {
        let limit = i64::try_from(limit.clamp(1, 128))?;
        let rows = sqlx::query(
            r#"
            SELECT s.owner_id,s.project_id,s.repository_binding_id,s.repository_binding_version,s.base_sha,s.head_branch,s.session_id, s.workspace_id, s.lifecycle_state, s.created_at, s.updated_at,
                   s.authorization_root, s.working_directory
            FROM sessions s
            LEFT JOIN (
                SELECT session_id, MAX(recorded_at) AS latest_event_at
                FROM runtime_events
                GROUP BY session_id
            ) e ON e.session_id = s.session_id
            WHERE s.session_kind = 'user'
              AND (?1 IS NULL OR s.workspace_id = ?1)
            ORDER BY COALESCE(e.latest_event_at, s.updated_at) DESC,
                     s.updated_at DESC,
                     s.created_at DESC,
                     s.session_id DESC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;
        rows.into_iter().map(map_session_row).collect()
    }

    async fn rollback_unprepared_session(
        &self,
        owner: &zen_agent_domain::UserId,
        session_id: &SessionId,
    ) -> Result<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let sid = session_id.0.to_string();
        let uid = owner.0.to_string();
        let eligible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sessions s WHERE s.session_id = ?1 AND s.owner_id = ?2 AND NOT EXISTS (SELECT 1 FROM session_containers c WHERE c.session_id = ?1) AND NOT EXISTS (SELECT 1 FROM tasks t WHERE t.session_id = ?1))",
        )
        .bind(&sid)
        .bind(&uid)
        .fetch_one(&mut *tx)
        .await?;
        if eligible {
            sqlx::query("DELETE FROM runtime_events WHERE session_id = ?1")
                .bind(&sid)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM sessions WHERE session_id = ?1 AND owner_id = ?2")
                .bind(&sid)
                .bind(&uid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

impl SqliteRuntimeStateStore {
    pub async fn backfill_session_workspace_bindings(&self, canonical_root: &Path) -> Result<u64> {
        let canonical_root = path_text(canonical_root)?;
        let result = sqlx::query(
            r#"
            UPDATE sessions
            SET authorization_root = CASE
                    WHEN authorization_root IS NULL OR TRIM(authorization_root) = '' THEN ?1
                    ELSE authorization_root
                END,
                working_directory = CASE
                    WHEN working_directory IS NULL OR TRIM(working_directory) = '' THEN ?1
                    ELSE working_directory
                END
            WHERE authorization_root IS NULL OR TRIM(authorization_root) = ''
               OR working_directory IS NULL OR TRIM(working_directory) = ''
            "#,
        )
        .bind(canonical_root)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}

fn map_session_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionRecord> {
    Ok(SessionRecord {
        owner_id: zen_agent_domain::UserId(Uuid::parse_str(row.try_get("owner_id")?)?),
        project_id: row
            .try_get::<Option<String>, _>("project_id")?
            .map(|s| Uuid::parse_str(&s).map(zen_agent_domain::ProjectId))
            .transpose()?,
        repository_binding_id: row
            .try_get::<Option<String>, _>("repository_binding_id")?
            .map(|s| Uuid::parse_str(&s).map(zen_agent_domain::RepositoryBindingId))
            .transpose()?,
        repository_binding_version: row
            .try_get::<Option<i64>, _>("repository_binding_version")?
            .map(u64::try_from)
            .transpose()?,
        base_sha: row.try_get("base_sha")?,
        head_branch: row.try_get("head_branch")?,
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        workspace_id: row.get("workspace_id"),
        authorization_root: required_path(&row, "authorization_root")?,
        working_directory: required_path(&row, "working_directory")?,
        lifecycle_state: parse_lifecycle_state(row.get::<&str, _>("lifecycle_state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn required_path(row: &sqlx::sqlite::SqliteRow, column: &str) -> Result<PathBuf> {
    let value = row
        .try_get::<Option<String>, _>(column)?
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("session workspace binding column is blank: {column}"))?;
    Ok(PathBuf::from(value))
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("session workspace binding path is not valid UTF-8"))
}

fn parse_lifecycle_state(value: &str) -> Result<SessionLifecycleState> {
    match value {
        "IDLE" => Ok(SessionLifecycleState::Idle),
        "INTERRUPTED" => Ok(SessionLifecycleState::Interrupted),
        _ => Err(anyhow!("unknown lifecycle_state: {value}")),
    }
}

pub(crate) fn format_timestamp(value: OffsetDateTime) -> Result<String> {
    Ok(value.format(&Rfc3339)?)
}

// Lease predicates rely on the same lexical and chronological order.
pub(super) fn format_lease_timestamp(value: OffsetDateTime) -> Result<String> {
    Ok(value
        .to_offset(time::UtcOffset::UTC)
        .format(time::macros::format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z"
        ))?)
}

pub(crate) fn parse_timestamp(value: &str) -> Result<OffsetDateTime> {
    Ok(OffsetDateTime::parse(value, &Rfc3339)?)
}
