use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{SessionId, SessionLifecycleState, SessionRecord};
use zen_agent_ports::{SessionListQuery, SessionStorePort};

use super::SqliteRuntimeStateStore;

#[async_trait]
impl SessionStorePort for SqliteRuntimeStateStore {
    async fn create_session(&self, session: SessionRecord) -> Result<SessionRecord> {
        sqlx::query(
            r#"
            INSERT INTO sessions (session_id, workspace_id, lifecycle_state, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5)
            "#,
        )
        .bind(session.session_id.0.to_string())
        .bind(session.workspace_id.clone())
        .bind(session.lifecycle_state.as_str())
        .bind(format_timestamp(session.created_at)?)
        .bind(format_timestamp(session.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(session)
    }

    async fn get_session(&self, session_id: &SessionId) -> Result<Option<SessionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT session_id, workspace_id, lifecycle_state, created_at, updated_at
            FROM sessions
            WHERE session_id = ?1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_session_row).transpose()
    }

    async fn update_session(&self, session: SessionRecord) -> Result<SessionRecord> {
        sqlx::query(
            r#"
            UPDATE sessions
            SET workspace_id = ?2, lifecycle_state = ?3, updated_at = ?4
            WHERE session_id = ?1
            "#,
        )
        .bind(session.session_id.0.to_string())
        .bind(session.workspace_id.clone())
        .bind(session.lifecycle_state.as_str())
        .bind(format_timestamp(session.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(session)
    }

    async fn list_sessions(&self, query: SessionListQuery) -> Result<Vec<SessionRecord>> {
        let limit = query.bounded_limit() as i64;
        let rows = if let Some(status) = query.status_filter {
            sqlx::query(
                r#"
                SELECT s.session_id, s.workspace_id, s.lifecycle_state, s.created_at, s.updated_at
                FROM sessions s
                LEFT JOIN (
                    SELECT session_id, MAX(recorded_at) AS latest_event_at
                    FROM runtime_events
                    GROUP BY session_id
                ) e ON e.session_id = s.session_id
                WHERE s.lifecycle_state = ?1
                ORDER BY COALESCE(e.latest_event_at, s.updated_at) DESC,
                         s.updated_at DESC,
                         s.created_at DESC,
                         s.session_id DESC
                LIMIT ?2
                "#,
            )
            .bind(status.as_str())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT s.session_id, s.workspace_id, s.lifecycle_state, s.created_at, s.updated_at
                FROM sessions s
                LEFT JOIN (
                    SELECT session_id, MAX(recorded_at) AS latest_event_at
                    FROM runtime_events
                    GROUP BY session_id
                ) e ON e.session_id = s.session_id
                ORDER BY COALESCE(e.latest_event_at, s.updated_at) DESC,
                         s.updated_at DESC,
                         s.created_at DESC,
                         s.session_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };

        rows.into_iter().map(map_session_row).collect()
    }
}

fn map_session_row(row: sqlx::sqlite::SqliteRow) -> Result<SessionRecord> {
    Ok(SessionRecord {
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        workspace_id: row.get("workspace_id"),
        lifecycle_state: parse_lifecycle_state(row.get::<&str, _>("lifecycle_state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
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

pub(crate) fn parse_timestamp(value: &str) -> Result<OffsetDateTime> {
    Ok(OffsetDateTime::parse(value, &Rfc3339)?)
}
