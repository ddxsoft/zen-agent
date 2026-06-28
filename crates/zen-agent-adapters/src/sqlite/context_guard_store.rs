use anyhow::Result;
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{ContextGuardState, SessionId};
use zen_agent_ports::ContextGuardStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl ContextGuardStorePort for SqliteRuntimeStateStore {
    async fn upsert_context_guard_state(
        &self,
        state: ContextGuardState,
    ) -> Result<ContextGuardState> {
        sqlx::query(
            r#"
            INSERT INTO context_guard_states (
                session_id,
                compaction_disabled,
                consecutive_compaction_failures,
                last_utilization_pct,
                last_failure_reason,
                updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(session_id) DO UPDATE SET
                compaction_disabled = excluded.compaction_disabled,
                consecutive_compaction_failures = excluded.consecutive_compaction_failures,
                last_utilization_pct = excluded.last_utilization_pct,
                last_failure_reason = excluded.last_failure_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(state.session_id.0.to_string())
        .bind(if state.compaction_disabled {
            1_i64
        } else {
            0_i64
        })
        .bind(i64::from(state.consecutive_compaction_failures))
        .bind(state.last_utilization_pct.map(i64::from))
        .bind(state.last_failure_reason.as_deref())
        .bind(format_timestamp(state.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(state)
    }

    async fn get_context_guard_state(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ContextGuardState>> {
        let row = sqlx::query(
            r#"
            SELECT session_id,
                   compaction_disabled,
                   consecutive_compaction_failures,
                   last_utilization_pct,
                   last_failure_reason,
                   updated_at
            FROM context_guard_states
            WHERE session_id = ?1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(map_context_guard_state_row).transpose()
    }
}

fn map_context_guard_state_row(row: sqlx::sqlite::SqliteRow) -> Result<ContextGuardState> {
    Ok(ContextGuardState {
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        compaction_disabled: row.get::<i64, _>("compaction_disabled") != 0,
        consecutive_compaction_failures: row
            .get::<i64, _>("consecutive_compaction_failures")
            .try_into()
            .unwrap_or(u8::MAX),
        last_utilization_pct: row
            .get::<Option<i64>, _>("last_utilization_pct")
            .map(|value| value.try_into().unwrap_or(u8::MAX)),
        last_failure_reason: row.get::<Option<String>, _>("last_failure_reason"),
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}
