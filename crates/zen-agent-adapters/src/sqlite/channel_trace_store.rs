use anyhow::Result;
use async_trait::async_trait;
use sqlx::sqlite::SqliteRow;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{ChannelId, ChannelTraceId, ChannelTraceRecord};
use zen_agent_ports::{ChannelTraceProjectionRecord, ChannelTraceQuery, ChannelTraceStorePort};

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

    async fn inspect_channel_trace(
        &self,
        trace_id: &ChannelTraceId,
    ) -> Result<Option<ChannelTraceProjectionRecord>> {
        let Some(trace) = self.get_channel_trace(trace_id).await? else {
            return Ok(None);
        };
        let trace_value = trace_id.0.to_string();
        let channel = sqlx::query("SELECT adapter_id, kind FROM channels WHERE channel_id = ?1")
            .bind(trace.channel_id.0.to_string())
            .fetch_one(&self.pool)
            .await?;
        let diagnostic = sqlx::query(
            r#"
            SELECT duplicate_reason, degraded_marker, command_kind, command_outcome, normalized_at
            FROM channel_ingress_diagnostics
            WHERE channel_trace_id = ?1
            ORDER BY normalized_at DESC, ingress_diagnostic_id DESC
            LIMIT 1
            "#,
        )
        .bind(&trace_value)
        .fetch_optional(&self.pool)
        .await?;
        let decision = sqlx::query(
            r#"
            SELECT decision_kind, created_at
            FROM channel_binding_decisions
            WHERE channel_trace_id = ?1
            ORDER BY created_at DESC, binding_decision_id DESC
            LIMIT 1
            "#,
        )
        .bind(&trace_value)
        .fetch_optional(&self.pool)
        .await?;
        let runtime = sqlx::query(
            r#"
            SELECT session_id, json_extract(payload_json, '$.task_id') AS task_id
            FROM runtime_events
            WHERE event_kind = 'ChannelPromptEvidenceRecorded'
              AND json_extract(payload_json, '$.channel_trace_id') = ?1
            ORDER BY recorded_at DESC, event_id DESC
            LIMIT 1
            "#,
        )
        .bind(&trace_value)
        .fetch_optional(&self.pool)
        .await?;
        let delivery = sqlx::query(
            r#"
            SELECT e.egress_event_id, e.created_at AS egress_created_at,
                   a.delivery_attempt_id, a.state, a.governance_reason_code,
                   a.provider_message_id_summary, a.adapter_payload_hash,
                   a.updated_at AS delivery_updated_at
            FROM channel_egress_events e
            LEFT JOIN channel_delivery_attempts a ON a.egress_event_id = e.egress_event_id
            WHERE e.channel_trace_id = ?1
            ORDER BY e.created_at DESC, e.egress_event_id DESC,
                     a.created_at DESC, a.delivery_attempt_id DESC
            LIMIT 1
            "#,
        )
        .bind(&trace_value)
        .fetch_optional(&self.pool)
        .await?;

        let ingress_disposition = diagnostic.as_ref().map(|row| {
            if row.get::<Option<String>, _>("duplicate_reason").is_some() {
                "DUPLICATE".to_owned()
            } else if row.get::<Option<String>, _>("degraded_marker").is_some() {
                "DEGRADED".to_owned()
            } else {
                "ACCEPTED".to_owned()
            }
        });
        let binding_decision_kind = decision
            .as_ref()
            .map(|row| row.get::<String, _>("decision_kind"));
        let binding_reason_summary = binding_decision_kind
            .as_ref()
            .map(|kind| format!("binding:{}", kind.to_ascii_lowercase()));
        let command_kind = diagnostic
            .as_ref()
            .and_then(|row| row.get::<Option<String>, _>("command_kind"));
        let command_outcome = diagnostic
            .as_ref()
            .and_then(|row| row.get::<Option<String>, _>("command_outcome"));
        let pairing_outcome = command_kind
            .as_deref()
            .filter(|kind| matches!(*kind, "pairing_approve" | "pairing_reject"))
            .and(command_outcome.clone());

        Ok(Some(ChannelTraceProjectionRecord {
            trace,
            adapter_id: channel.get("adapter_id"),
            channel_kind: channel.get("kind"),
            ingress_disposition,
            binding_decision_kind,
            binding_reason_summary,
            session_id_summary: runtime
                .as_ref()
                .map(|row| summarize_identifier("session", row.get::<&str, _>("session_id"))),
            task_id_summary: runtime.as_ref().and_then(|row| {
                row.get::<Option<String>, _>("task_id")
                    .map(|value| summarize_identifier("task", &value))
            }),
            command_outcome,
            pairing_outcome,
            egress_event_id: delivery
                .as_ref()
                .map(|row| row.get::<String, _>("egress_event_id")),
            delivery_attempt_id: delivery
                .as_ref()
                .and_then(|row| row.get::<Option<String>, _>("delivery_attempt_id")),
            delivery_state: delivery
                .as_ref()
                .and_then(|row| row.get::<Option<String>, _>("state")),
            governance_reason_code: delivery
                .as_ref()
                .and_then(|row| row.get::<Option<String>, _>("governance_reason_code")),
            provider_message_id_summary: delivery
                .as_ref()
                .and_then(|row| row.get::<Option<String>, _>("provider_message_id_summary")),
            adapter_payload_hash: delivery
                .as_ref()
                .and_then(|row| row.get::<Option<String>, _>("adapter_payload_hash")),
            ingress_recorded_at: diagnostic
                .as_ref()
                .map(|row| parse_timestamp(row.get::<&str, _>("normalized_at")))
                .transpose()?,
            binding_decided_at: decision
                .as_ref()
                .map(|row| parse_timestamp(row.get::<&str, _>("created_at")))
                .transpose()?,
            egress_created_at: delivery
                .as_ref()
                .map(|row| parse_timestamp(row.get::<&str, _>("egress_created_at")))
                .transpose()?,
            delivery_updated_at: delivery
                .as_ref()
                .and_then(|row| row.get::<Option<String>, _>("delivery_updated_at"))
                .map(|value| parse_timestamp(&value))
                .transpose()?,
        }))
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

fn summarize_identifier(prefix: &str, value: &str) -> String {
    let suffix = value
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    format!("{prefix}:***{suffix}")
}
