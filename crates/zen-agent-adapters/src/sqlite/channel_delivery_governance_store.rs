use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{ChannelDeliveryQuotaUsage, ChannelDeliveryRateWindow, ChannelId};
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, RecordChannelDeliveryQuotaChargeRequest,
};

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl ChannelDeliveryGovernanceStatePort for SqliteRuntimeStateStore {
    async fn upsert_channel_delivery_rate_window(
        &self,
        window: ChannelDeliveryRateWindow,
    ) -> Result<ChannelDeliveryRateWindow> {
        window.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_delivery_rate_windows (
                workspace_id, channel_id, window_started_at, window_ends_at,
                message_count, body_bytes, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(workspace_id, channel_id, window_started_at) DO UPDATE SET
                window_ends_at = excluded.window_ends_at,
                message_count = excluded.message_count,
                body_bytes = excluded.body_bytes,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(&window.workspace_id)
        .bind(window.channel_id.0.to_string())
        .bind(format_timestamp(window.window_started_at)?)
        .bind(format_timestamp(window.window_ends_at)?)
        .bind(i64::try_from(window.message_count)?)
        .bind(i64::try_from(window.body_bytes)?)
        .bind(format_timestamp(window.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(window)
    }

    async fn get_channel_delivery_rate_window(
        &self,
        workspace_id: &str,
        channel_id: &ChannelId,
        window_started_at: OffsetDateTime,
    ) -> Result<Option<ChannelDeliveryRateWindow>> {
        ensure!(
            !workspace_id.trim().is_empty(),
            "channel delivery rate workspace id must not be empty"
        );
        let row = sqlx::query(
            r#"
            SELECT workspace_id, channel_id, window_started_at, window_ends_at,
                   message_count, body_bytes, updated_at
            FROM channel_delivery_rate_windows
            WHERE workspace_id = ?1 AND channel_id = ?2 AND window_started_at = ?3
            "#,
        )
        .bind(workspace_id)
        .bind(channel_id.0.to_string())
        .bind(format_timestamp(window_started_at)?)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_rate_window_row).transpose()
    }

    async fn record_channel_delivery_quota_charge_if_absent(
        &self,
        request: RecordChannelDeliveryQuotaChargeRequest,
    ) -> Result<bool> {
        request.validate()?;
        let result = sqlx::query(
            r#"
            INSERT INTO channel_delivery_quota_charges (
                quota_charge_id, delivery_attempt_id, workspace_id, channel_id,
                message_count, body_bytes, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(delivery_attempt_id) DO NOTHING
            "#,
        )
        .bind(request.quota_charge_id.0.to_string())
        .bind(request.delivery_attempt_id.0.to_string())
        .bind(&request.workspace_id)
        .bind(request.channel_id.0.to_string())
        .bind(i64::try_from(request.message_count)?)
        .bind(i64::try_from(request.body_bytes)?)
        .bind(format_timestamp(request.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    async fn get_channel_delivery_quota_usage(
        &self,
        workspace_id: &str,
        channel_id: &ChannelId,
        window_started_at: OffsetDateTime,
        window_ends_at: OffsetDateTime,
    ) -> Result<ChannelDeliveryQuotaUsage> {
        ensure!(
            !workspace_id.trim().is_empty(),
            "channel delivery quota workspace id must not be empty"
        );
        ensure!(
            window_ends_at > window_started_at,
            "channel delivery quota window end must follow start"
        );
        let row = sqlx::query(
            r#"
            SELECT COALESCE(SUM(message_count), 0) AS message_count,
                   COALESCE(SUM(body_bytes), 0) AS body_bytes
            FROM channel_delivery_quota_charges
            WHERE workspace_id = ?1 AND channel_id = ?2
              AND created_at >= ?3 AND created_at < ?4
            "#,
        )
        .bind(workspace_id)
        .bind(channel_id.0.to_string())
        .bind(format_timestamp(window_started_at)?)
        .bind(format_timestamp(window_ends_at)?)
        .fetch_one(&self.pool)
        .await?;
        Ok(ChannelDeliveryQuotaUsage {
            message_count: u64::try_from(row.get::<i64, _>("message_count"))?,
            body_bytes: u64::try_from(row.get::<i64, _>("body_bytes"))?,
        })
    }
}

fn map_rate_window_row(row: SqliteRow) -> Result<ChannelDeliveryRateWindow> {
    let window = ChannelDeliveryRateWindow {
        workspace_id: row.get("workspace_id"),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        window_started_at: parse_timestamp(row.get::<&str, _>("window_started_at"))?,
        window_ends_at: parse_timestamp(row.get::<&str, _>("window_ends_at"))?,
        message_count: u64::try_from(row.get::<i64, _>("message_count"))?,
        body_bytes: u64::try_from(row.get::<i64, _>("body_bytes"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    };
    window.validate()?;
    Ok(window)
}
