use anyhow::{ensure, Result};
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelDeliveryGovernancePolicy, ChannelDeliveryLimitEvidence, ChannelDeliveryQuotaUsage,
    ChannelDeliveryRateWindow, ChannelId,
};
use zen_agent_ports::{
    ChannelDeliveryAdmissionOutcome, ChannelDeliveryAdmissionRequest,
    ChannelDeliveryGovernanceStatePort, RecordChannelDeliveryQuotaChargeRequest,
};

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl ChannelDeliveryGovernanceStatePort for SqliteRuntimeStateStore {
    async fn upsert_channel_delivery_governance_policy(
        &self,
        channel_id: &ChannelId,
        policy: ChannelDeliveryGovernancePolicy,
        now: OffsetDateTime,
    ) -> Result<ChannelDeliveryGovernancePolicy> {
        policy.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_delivery_governance_policies (
                channel_id, enforcement_enabled, rate_window_seconds, rate_max_messages,
                rate_max_body_bytes, quota_window_seconds, quota_max_messages,
                quota_max_body_bytes, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(channel_id) DO UPDATE SET
                enforcement_enabled = excluded.enforcement_enabled,
                rate_window_seconds = excluded.rate_window_seconds,
                rate_max_messages = excluded.rate_max_messages,
                rate_max_body_bytes = excluded.rate_max_body_bytes,
                quota_window_seconds = excluded.quota_window_seconds,
                quota_max_messages = excluded.quota_max_messages,
                quota_max_body_bytes = excluded.quota_max_body_bytes,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(i64::from(policy.enforcement_enabled))
        .bind(i64::from(policy.rate_window_seconds))
        .bind(i64::try_from(policy.rate_max_messages)?)
        .bind(i64::try_from(policy.rate_max_body_bytes)?)
        .bind(i64::from(policy.quota_window_seconds))
        .bind(i64::try_from(policy.quota_max_messages)?)
        .bind(i64::try_from(policy.quota_max_body_bytes)?)
        .bind(format_timestamp(now)?)
        .execute(&self.pool)
        .await?;
        Ok(policy)
    }

    async fn get_channel_delivery_governance_policy(
        &self,
        channel_id: &ChannelId,
    ) -> Result<Option<ChannelDeliveryGovernancePolicy>> {
        let row = sqlx::query(
            r#"
            SELECT enforcement_enabled, rate_window_seconds, rate_max_messages,
                   rate_max_body_bytes, quota_window_seconds, quota_max_messages,
                   quota_max_body_bytes
            FROM channel_delivery_governance_policies
            WHERE channel_id = ?1
            "#,
        )
        .bind(channel_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_policy_row).transpose()
    }

    async fn admit_or_expand_channel_delivery(
        &self,
        request: ChannelDeliveryAdmissionRequest,
    ) -> Result<ChannelDeliveryAdmissionOutcome> {
        request.validate()?;
        if !request.policy.enforcement_enabled {
            return Ok(ChannelDeliveryAdmissionOutcome {
                rate: ChannelDeliveryLimitEvidence::allowed(),
                quota: ChannelDeliveryLimitEvidence::allowed(),
                charged_message_count: 0,
                charged_body_bytes: 0,
                replayed: false,
            });
        }
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;
        let result = admit_or_expand_locked(&mut connection, &request).await;
        finish_transaction(&mut connection, result).await
    }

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

async fn finish_transaction<T>(connection: &mut SqliteConnection, result: Result<T>) -> Result<T> {
    match result {
        Ok(value) => {
            sqlx::query("COMMIT").execute(connection).await?;
            Ok(value)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(connection).await;
            Err(error)
        }
    }
}

fn aligned_window(
    now: OffsetDateTime,
    window_seconds: u32,
) -> Result<(OffsetDateTime, OffsetDateTime)> {
    let seconds = i64::from(window_seconds);
    let started_at =
        OffsetDateTime::from_unix_timestamp(now.unix_timestamp().div_euclid(seconds) * seconds)?;
    Ok((started_at, started_at + time::Duration::seconds(seconds)))
}

async fn admit_or_expand_locked(
    connection: &mut SqliteConnection,
    request: &ChannelDeliveryAdmissionRequest,
) -> Result<ChannelDeliveryAdmissionOutcome> {
    let existing = sqlx::query(
        r#"
        SELECT workspace_id, channel_id, message_count, body_bytes
        FROM channel_delivery_quota_charges
        WHERE delivery_attempt_id = ?1
        "#,
    )
    .bind(request.delivery_attempt_id.0.to_string())
    .fetch_optional(&mut *connection)
    .await?;

    let (old_message_count, old_body_bytes) = if let Some(row) = existing.as_ref() {
        ensure!(
            row.get::<&str, _>("workspace_id") == request.workspace_id,
            "delivery admission replay workspace must match original charge"
        );
        ensure!(
            row.get::<&str, _>("channel_id") == request.channel_id.0.to_string(),
            "delivery admission replay channel must match original charge"
        );
        (
            u64::try_from(row.get::<i64, _>("message_count"))?,
            u64::try_from(row.get::<i64, _>("body_bytes"))?,
        )
    } else {
        (0, 0)
    };

    if old_body_bytes >= request.body_bytes {
        return Ok(ChannelDeliveryAdmissionOutcome {
            rate: ChannelDeliveryLimitEvidence::allowed(),
            quota: ChannelDeliveryLimitEvidence::allowed(),
            charged_message_count: old_message_count,
            charged_body_bytes: old_body_bytes,
            replayed: true,
        });
    }

    let message_delta = u64::from(existing.is_none());
    let body_delta = request.body_bytes - old_body_bytes;
    let (rate_started_at, rate_ends_at) =
        aligned_window(request.now, request.policy.rate_window_seconds)?;
    let (quota_started_at, quota_ends_at) =
        aligned_window(request.now, request.policy.quota_window_seconds)?;

    let rate_row = sqlx::query(
        r#"
        SELECT message_count, body_bytes
        FROM channel_delivery_rate_windows
        WHERE workspace_id = ?1 AND channel_id = ?2 AND window_started_at = ?3
        "#,
    )
    .bind(&request.workspace_id)
    .bind(request.channel_id.0.to_string())
    .bind(format_timestamp(rate_started_at)?)
    .fetch_optional(&mut *connection)
    .await?;
    let (rate_messages, rate_bytes) = rate_row
        .map(|row| {
            Ok::<_, anyhow::Error>((
                u64::try_from(row.get::<i64, _>("message_count"))?,
                u64::try_from(row.get::<i64, _>("body_bytes"))?,
            ))
        })
        .transpose()?
        .unwrap_or((0, 0));
    let next_rate_messages = rate_messages
        .checked_add(message_delta)
        .ok_or_else(|| anyhow::anyhow!("delivery rate message count overflow"))?;
    let next_rate_bytes = rate_bytes
        .checked_add(body_delta)
        .ok_or_else(|| anyhow::anyhow!("delivery rate body bytes overflow"))?;

    let quota_row = sqlx::query(
        r#"
        SELECT COALESCE(SUM(message_count), 0) AS message_count,
               COALESCE(SUM(body_bytes), 0) AS body_bytes
        FROM channel_delivery_quota_charges
        WHERE workspace_id = ?1 AND channel_id = ?2
          AND created_at >= ?3 AND created_at < ?4
        "#,
    )
    .bind(&request.workspace_id)
    .bind(request.channel_id.0.to_string())
    .bind(format_timestamp(quota_started_at)?)
    .bind(format_timestamp(quota_ends_at)?)
    .fetch_one(&mut *connection)
    .await?;
    let quota_messages = u64::try_from(quota_row.get::<i64, _>("message_count"))?;
    let quota_bytes = u64::try_from(quota_row.get::<i64, _>("body_bytes"))?;
    let next_quota_messages = quota_messages
        .checked_add(message_delta)
        .ok_or_else(|| anyhow::anyhow!("delivery quota message count overflow"))?;
    let next_quota_bytes = quota_bytes
        .checked_add(body_delta)
        .ok_or_else(|| anyhow::anyhow!("delivery quota body bytes overflow"))?;

    let rate_allowed = next_rate_messages <= request.policy.rate_max_messages
        && next_rate_bytes <= request.policy.rate_max_body_bytes;
    let quota_allowed = next_quota_messages <= request.policy.quota_max_messages
        && next_quota_bytes <= request.policy.quota_max_body_bytes;
    let rate = if rate_allowed {
        ChannelDeliveryLimitEvidence::allowed()
    } else {
        ChannelDeliveryLimitEvidence::blocked(rate_ends_at)
    };
    let quota = if quota_allowed {
        ChannelDeliveryLimitEvidence::allowed()
    } else {
        ChannelDeliveryLimitEvidence::blocked(quota_ends_at)
    };
    if !rate_allowed || !quota_allowed {
        return Ok(ChannelDeliveryAdmissionOutcome {
            rate,
            quota,
            charged_message_count: old_message_count,
            charged_body_bytes: old_body_bytes,
            replayed: false,
        });
    }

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
    .bind(&request.workspace_id)
    .bind(request.channel_id.0.to_string())
    .bind(format_timestamp(rate_started_at)?)
    .bind(format_timestamp(rate_ends_at)?)
    .bind(i64::try_from(next_rate_messages)?)
    .bind(i64::try_from(next_rate_bytes)?)
    .bind(format_timestamp(request.now)?)
    .execute(&mut *connection)
    .await?;

    if existing.is_some() {
        sqlx::query(
            "UPDATE channel_delivery_quota_charges SET body_bytes = ?1 WHERE delivery_attempt_id = ?2",
        )
        .bind(i64::try_from(request.body_bytes)?)
        .bind(request.delivery_attempt_id.0.to_string())
        .execute(&mut *connection)
        .await?;
    } else {
        sqlx::query(
            r#"
            INSERT INTO channel_delivery_quota_charges (
                quota_charge_id, delivery_attempt_id, workspace_id, channel_id,
                message_count, body_bytes, created_at
            ) VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6)
            "#,
        )
        .bind(Uuid::new_v4().to_string())
        .bind(request.delivery_attempt_id.0.to_string())
        .bind(&request.workspace_id)
        .bind(request.channel_id.0.to_string())
        .bind(i64::try_from(request.body_bytes)?)
        .bind(format_timestamp(request.now)?)
        .execute(&mut *connection)
        .await?;
    }

    Ok(ChannelDeliveryAdmissionOutcome {
        rate,
        quota,
        charged_message_count: 1,
        charged_body_bytes: request.body_bytes,
        replayed: false,
    })
}

fn map_policy_row(row: SqliteRow) -> Result<ChannelDeliveryGovernancePolicy> {
    let policy = ChannelDeliveryGovernancePolicy {
        enforcement_enabled: row.get::<i64, _>("enforcement_enabled") != 0,
        rate_window_seconds: u32::try_from(row.get::<i64, _>("rate_window_seconds"))?,
        rate_max_messages: u64::try_from(row.get::<i64, _>("rate_max_messages"))?,
        rate_max_body_bytes: u64::try_from(row.get::<i64, _>("rate_max_body_bytes"))?,
        quota_window_seconds: u32::try_from(row.get::<i64, _>("quota_window_seconds"))?,
        quota_max_messages: u64::try_from(row.get::<i64, _>("quota_max_messages"))?,
        quota_max_body_bytes: u64::try_from(row.get::<i64, _>("quota_max_body_bytes"))?,
    };
    policy.validate()?;
    Ok(policy)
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
