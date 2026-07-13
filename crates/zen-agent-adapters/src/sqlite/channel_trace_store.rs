use anyhow::Result;
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{ChannelId, ChannelTraceId, ChannelTraceRecord};
use zen_agent_ports::{ChannelTraceQuery, ChannelTraceStorePort};

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl ChannelTraceStorePort for SqliteRuntimeStateStore {
    async fn record_channel_trace(&self, trace: ChannelTraceRecord) -> Result<ChannelTraceRecord> {
        trace.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_traces (
                channel_trace_id, channel_id, external_message_id, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(channel_id, external_message_id) DO NOTHING
            "#,
        )
        .bind(trace.channel_trace_id.0.to_string())
        .bind(trace.channel_id.0.to_string())
        .bind(&trace.external_message_id)
        .bind(format_timestamp(trace.created_at)?)
        .bind(format_timestamp(trace.updated_at)?)
        .execute(&self.pool)
        .await?;

        self.get_channel_trace_by_ingress_identity(&trace.channel_id, &trace.external_message_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("channel trace insert did not produce a stored row"))
    }

    async fn get_channel_trace(
        &self,
        trace_id: &ChannelTraceId,
    ) -> Result<Option<ChannelTraceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT channel_trace_id, channel_id, external_message_id, created_at, updated_at
            FROM channel_traces
            WHERE channel_trace_id = ?1
            "#,
        )
        .bind(trace_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_channel_trace_row).transpose()
    }

    async fn get_channel_trace_by_ingress_identity(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<ChannelTraceRecord>> {
        let row = sqlx::query(
            r#"
            SELECT channel_trace_id, channel_id, external_message_id, created_at, updated_at
            FROM channel_traces
            WHERE channel_id = ?1 AND external_message_id = ?2
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_message_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_channel_trace_row).transpose()
    }

    async fn list_channel_traces(
        &self,
        query: ChannelTraceQuery,
    ) -> Result<Vec<ChannelTraceRecord>> {
        let limit = i64::try_from(query.bounded_limit())?;
        let rows = if let Some(channel_id) = query.channel_id {
            sqlx::query(
                r#"
                SELECT channel_trace_id, channel_id, external_message_id, created_at, updated_at
                FROM channel_traces
                WHERE channel_id = ?1
                ORDER BY created_at DESC, channel_trace_id DESC
                LIMIT ?2
                "#,
            )
            .bind(channel_id.0.to_string())
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT channel_trace_id, channel_id, external_message_id, created_at, updated_at
                FROM channel_traces
                ORDER BY created_at DESC, channel_trace_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_channel_trace_row).collect()
    }
}

fn map_channel_trace_row(row: SqliteRow) -> Result<ChannelTraceRecord> {
    let trace = ChannelTraceRecord {
        channel_trace_id: ChannelTraceId(Uuid::parse_str(row.get::<&str, _>("channel_trace_id"))?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        external_message_id: row.get("external_message_id"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    trace.validate()?;
    Ok(trace)
}
