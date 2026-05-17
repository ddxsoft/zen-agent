use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelCapability, ChannelId, ChannelIdentityBinding, ChannelIdentityBindingId,
    ChannelIdentityBindingState, ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind,
    ChannelRiskClass, ChannelState, ChannelThreadBinding, ChannelThreadBindingId,
    ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptId, DeliveryAttemptState,
    EgressEvent, EgressEventId, EgressEventKind, IngressEvent, IngressEventId, IngressEventKind,
    SessionId,
};
use zen_agent_ports::ChannelStorePort;

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

#[async_trait]
impl ChannelStorePort for SqliteRuntimeStateStore {
    async fn upsert_channel(&self, channel: Channel) -> Result<Channel> {
        channel.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channels (
                channel_id, kind, adapter_id, state, risk_class, capabilities_json, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(adapter_id) DO UPDATE SET
                state = excluded.state,
                risk_class = excluded.risk_class,
                capabilities_json = excluded.capabilities_json,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(channel.channel_id.0.to_string())
        .bind(channel.kind.as_str())
        .bind(channel.adapter_id.clone())
        .bind(channel.state.as_str())
        .bind(channel.risk_class.as_str())
        .bind(capabilities_to_json(&channel.capabilities)?)
        .bind(format_timestamp(channel.created_at)?)
        .bind(format_timestamp(channel.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(channel)
    }

    async fn get_channel(&self, channel_id: &ChannelId) -> Result<Option<Channel>> {
        let row = sqlx::query(
            r#"
            SELECT channel_id, kind, adapter_id, state, risk_class, capabilities_json, created_at, updated_at
            FROM channels
            WHERE channel_id = ?1
            "#,
        )
        .bind(channel_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_channel_row).transpose()
    }

    async fn get_channel_by_adapter_id(&self, adapter_id: &str) -> Result<Option<Channel>> {
        let row = sqlx::query(
            r#"
            SELECT channel_id, kind, adapter_id, state, risk_class, capabilities_json, created_at, updated_at
            FROM channels
            WHERE adapter_id = ?1
            "#,
        )
        .bind(adapter_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_channel_row).transpose()
    }

    async fn list_channels(&self) -> Result<Vec<Channel>> {
        let rows = sqlx::query(
            r#"
            SELECT channel_id, kind, adapter_id, state, risk_class, capabilities_json, created_at, updated_at
            FROM channels
            ORDER BY adapter_id ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_channel_row).collect()
    }

    async fn set_channel_enabled(
        &self,
        channel_id: &ChannelId,
        enabled: bool,
    ) -> Result<Option<Channel>> {
        let state = if enabled {
            ChannelState::Enabled
        } else {
            ChannelState::Disabled
        };
        sqlx::query(
            r#"
            UPDATE channels
            SET state = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE channel_id = ?1
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(state.as_str())
        .execute(&self.pool)
        .await?;
        self.get_channel(channel_id).await
    }

    async fn upsert_identity_binding(
        &self,
        binding: ChannelIdentityBinding,
    ) -> Result<ChannelIdentityBinding> {
        binding.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_identity_bindings (
                identity_binding_id, channel_id, external_user_id, workspace_id, state, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(channel_id, external_user_id) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                state = excluded.state,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(binding.identity_binding_id.0.to_string())
        .bind(binding.channel_id.0.to_string())
        .bind(binding.external_user_id.clone())
        .bind(binding.workspace_id.clone())
        .bind(binding.state.as_str())
        .bind(format_timestamp(binding.created_at)?)
        .bind(format_timestamp(binding.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(binding)
    }

    async fn reset_identity_binding(
        &self,
        binding_id: &ChannelIdentityBindingId,
    ) -> Result<Option<ChannelIdentityBinding>> {
        sqlx::query(
            r#"
            UPDATE channel_identity_bindings
            SET state = 'RESET', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE identity_binding_id = ?1
            "#,
        )
        .bind(binding_id.0.to_string())
        .execute(&self.pool)
        .await?;
        let row = sqlx::query(
            r#"
            SELECT identity_binding_id, channel_id, external_user_id, workspace_id, state, created_at, updated_at
            FROM channel_identity_bindings
            WHERE identity_binding_id = ?1
            "#,
        )
        .bind(binding_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_identity_binding_row).transpose()
    }

    async fn get_identity_binding(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
    ) -> Result<Option<ChannelIdentityBinding>> {
        let row = sqlx::query(
            r#"
            SELECT identity_binding_id, channel_id, external_user_id, workspace_id, state, created_at, updated_at
            FROM channel_identity_bindings
            WHERE channel_id = ?1 AND external_user_id = ?2
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_user_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_identity_binding_row).transpose()
    }

    async fn update_identity_binding_state(
        &self,
        binding_id: &ChannelIdentityBindingId,
        state: ChannelIdentityBindingState,
    ) -> Result<Option<ChannelIdentityBinding>> {
        sqlx::query(
            r#"
            UPDATE channel_identity_bindings
            SET state = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE identity_binding_id = ?1
            "#,
        )
        .bind(binding_id.0.to_string())
        .bind(state.as_str())
        .execute(&self.pool)
        .await?;
        get_identity_binding_by_id(&self.pool, binding_id).await
    }

    async fn upsert_thread_binding(
        &self,
        binding: ChannelThreadBinding,
    ) -> Result<ChannelThreadBinding> {
        binding.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_thread_bindings (
                thread_binding_id, channel_id, external_thread_id, session_id, workspace_id, state, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(channel_id, external_thread_id) DO UPDATE SET
                session_id = excluded.session_id,
                workspace_id = excluded.workspace_id,
                state = excluded.state,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(binding.thread_binding_id.0.to_string())
        .bind(binding.channel_id.0.to_string())
        .bind(binding.external_thread_id.clone())
        .bind(binding.session_id.0.to_string())
        .bind(binding.workspace_id.clone())
        .bind(binding.state.as_str())
        .bind(format_timestamp(binding.created_at)?)
        .bind(format_timestamp(binding.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(binding)
    }

    async fn get_thread_binding(
        &self,
        channel_id: &ChannelId,
        external_thread_id: &str,
    ) -> Result<Option<ChannelThreadBinding>> {
        let row = sqlx::query(
            r#"
            SELECT thread_binding_id, channel_id, external_thread_id, session_id, workspace_id, state, created_at, updated_at
            FROM channel_thread_bindings
            WHERE channel_id = ?1 AND external_thread_id = ?2
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_thread_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_thread_binding_row).transpose()
    }

    async fn list_thread_bindings(
        &self,
        channel_id: Option<&ChannelId>,
    ) -> Result<Vec<ChannelThreadBinding>> {
        let rows = if let Some(channel_id) = channel_id {
            sqlx::query(
                r#"
                SELECT thread_binding_id, channel_id, external_thread_id, session_id, workspace_id, state, created_at, updated_at
                FROM channel_thread_bindings
                WHERE channel_id = ?1
                ORDER BY updated_at DESC, thread_binding_id DESC
                "#,
            )
            .bind(channel_id.0.to_string())
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT thread_binding_id, channel_id, external_thread_id, session_id, workspace_id, state, created_at, updated_at
                FROM channel_thread_bindings
                ORDER BY updated_at DESC, thread_binding_id DESC
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_thread_binding_row).collect()
    }

    async fn update_thread_binding_state(
        &self,
        binding_id: &ChannelThreadBindingId,
        state: ChannelThreadBindingState,
    ) -> Result<Option<ChannelThreadBinding>> {
        sqlx::query(
            r#"
            UPDATE channel_thread_bindings
            SET state = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE thread_binding_id = ?1
            "#,
        )
        .bind(binding_id.0.to_string())
        .bind(state.as_str())
        .execute(&self.pool)
        .await?;
        get_thread_binding_by_id(&self.pool, binding_id).await
    }

    async fn rebind_thread(
        &self,
        binding_id: &ChannelThreadBindingId,
        session_id: SessionId,
        workspace_id: String,
    ) -> Result<Option<ChannelThreadBinding>> {
        sqlx::query(
            r#"
            UPDATE channel_thread_bindings
            SET session_id = ?2, workspace_id = ?3, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE thread_binding_id = ?1
            "#,
        )
        .bind(binding_id.0.to_string())
        .bind(session_id.0.to_string())
        .bind(workspace_id)
        .execute(&self.pool)
        .await?;
        get_thread_binding_by_id(&self.pool, binding_id).await
    }

    async fn record_ingress_event(&self, event: IngressEvent) -> Result<IngressEvent> {
        event.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_ingress_events (
                ingress_event_id, channel_id, kind, external_message_id, external_thread_id,
                external_user_id, text, attachments_json, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(channel_id, external_message_id) DO NOTHING
            "#,
        )
        .bind(event.ingress_event_id.0.to_string())
        .bind(event.channel_id.0.to_string())
        .bind(event.kind.as_str())
        .bind(event.external_message_id.clone())
        .bind(event.external_thread_id.clone())
        .bind(event.external_user_id.clone())
        .bind(event.text.clone())
        .bind(event.attachments_json.clone())
        .bind(format_timestamp(event.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(event)
    }

    async fn get_ingress_event_by_external_message_id(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<IngressEvent>> {
        let row = sqlx::query(
            r#"
            SELECT ingress_event_id, channel_id, kind, external_message_id, external_thread_id,
                   external_user_id, text, attachments_json, created_at
            FROM channel_ingress_events
            WHERE channel_id = ?1 AND external_message_id = ?2
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_message_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_ingress_event_row).transpose()
    }

    async fn record_ingress_diagnostic(
        &self,
        diagnostic: ChannelIngressDiagnostic,
    ) -> Result<ChannelIngressDiagnostic> {
        diagnostic.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_ingress_diagnostics (
                ingress_diagnostic_id, channel_id, external_message_id, external_thread_id,
                external_user_id, cursor, payload_hash, received_at, normalized_at,
                duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                binding_decision_id, degraded_marker, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
            "#,
        )
        .bind(diagnostic.ingress_diagnostic_id.0.to_string())
        .bind(diagnostic.channel_id.0.to_string())
        .bind(diagnostic.external_message_id.clone())
        .bind(diagnostic.external_thread_id.clone())
        .bind(diagnostic.external_user_id.clone())
        .bind(diagnostic.cursor.clone())
        .bind(diagnostic.payload_hash.clone())
        .bind(format_timestamp(diagnostic.received_at)?)
        .bind(format_timestamp(diagnostic.normalized_at)?)
        .bind(diagnostic.duplicate_reason.clone())
        .bind(diagnostic.out_of_order_reason.clone())
        .bind(diagnostic.attachment_skipped_reason.clone())
        .bind(
            diagnostic
                .binding_decision_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
        .bind(diagnostic.degraded_marker.clone())
        .bind(format_timestamp(diagnostic.normalized_at)?)
        .execute(&self.pool)
        .await?;
        Ok(diagnostic)
    }

    async fn get_latest_ingress_diagnostic(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<ChannelIngressDiagnostic>> {
        let row = sqlx::query(
            r#"
            SELECT ingress_diagnostic_id, channel_id, external_message_id, external_thread_id,
                   external_user_id, cursor, payload_hash, received_at, normalized_at,
                   duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                   binding_decision_id, degraded_marker, created_at
            FROM channel_ingress_diagnostics
            WHERE channel_id = ?1 AND external_message_id = ?2
            ORDER BY created_at DESC, ingress_diagnostic_id DESC
            LIMIT 1
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(external_message_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_ingress_diagnostic_row).transpose()
    }

    async fn list_ingress_diagnostics(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnostic>> {
        let rows = if let Some(channel_id) = channel_id {
            sqlx::query(
                r#"
                SELECT ingress_diagnostic_id, channel_id, external_message_id, external_thread_id,
                       external_user_id, cursor, payload_hash, received_at, normalized_at,
                       duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                       binding_decision_id, degraded_marker, created_at
                FROM channel_ingress_diagnostics
                WHERE channel_id = ?1
                ORDER BY created_at DESC, ingress_diagnostic_id DESC
                LIMIT ?2
                "#,
            )
            .bind(channel_id.0.to_string())
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT ingress_diagnostic_id, channel_id, external_message_id, external_thread_id,
                       external_user_id, cursor, payload_hash, received_at, normalized_at,
                       duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                       binding_decision_id, degraded_marker, created_at
                FROM channel_ingress_diagnostics
                ORDER BY created_at DESC, ingress_diagnostic_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_ingress_diagnostic_row).collect()
    }

    async fn record_egress_event(&self, event: EgressEvent) -> Result<EgressEvent> {
        event.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_egress_events (
                egress_event_id, channel_id, thread_binding_id, kind, body_text, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
        )
        .bind(event.egress_event_id.0.to_string())
        .bind(event.channel_id.0.to_string())
        .bind(event.thread_binding_id.0.to_string())
        .bind(event.kind.as_str())
        .bind(event.body_text.clone())
        .bind(format_timestamp(event.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(event)
    }

    async fn get_egress_event(
        &self,
        egress_event_id: &EgressEventId,
    ) -> Result<Option<EgressEvent>> {
        let row = sqlx::query(
            r#"
            SELECT egress_event_id, channel_id, thread_binding_id, kind, body_text, created_at
            FROM channel_egress_events
            WHERE egress_event_id = ?1
            "#,
        )
        .bind(egress_event_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_egress_event_row).transpose()
    }

    async fn enqueue_delivery_attempt(&self, attempt: DeliveryAttempt) -> Result<DeliveryAttempt> {
        attempt.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_delivery_attempts (
                delivery_attempt_id, egress_event_id, state, details, retry_count, max_attempts,
                next_attempt_at, last_error, terminal_reason, adapter_payload_hash, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
        )
        .bind(attempt.delivery_attempt_id.0.to_string())
        .bind(attempt.egress_event_id.0.to_string())
        .bind(attempt.state.as_str())
        .bind(attempt.details.clone())
        .bind(i64::from(attempt.retry_count))
        .bind(i64::from(attempt.max_attempts))
        .bind(optional_timestamp(attempt.next_attempt_at)?)
        .bind(attempt.last_error.clone())
        .bind(attempt.terminal_reason.clone())
        .bind(attempt.adapter_payload_hash.clone())
        .bind(format_timestamp(attempt.created_at)?)
        .bind(format_timestamp(attempt.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(attempt)
    }

    async fn get_delivery_attempt(
        &self,
        attempt_id: &DeliveryAttemptId,
    ) -> Result<Option<DeliveryAttempt>> {
        let row = sqlx::query(
            r#"
            SELECT delivery_attempt_id, egress_event_id, state, details, retry_count, max_attempts,
                   next_attempt_at, last_error, terminal_reason, adapter_payload_hash, created_at, updated_at
            FROM channel_delivery_attempts
            WHERE delivery_attempt_id = ?1
            "#,
        )
        .bind(attempt_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_delivery_attempt_row).transpose()
    }

    async fn update_delivery_attempt(&self, attempt: DeliveryAttempt) -> Result<DeliveryAttempt> {
        attempt.validate()?;
        sqlx::query(
            r#"
            UPDATE channel_delivery_attempts
            SET state = ?2,
                details = ?3,
                retry_count = ?4,
                max_attempts = ?5,
                next_attempt_at = ?6,
                last_error = ?7,
                terminal_reason = ?8,
                adapter_payload_hash = ?9,
                updated_at = ?10
            WHERE delivery_attempt_id = ?1
            "#,
        )
        .bind(attempt.delivery_attempt_id.0.to_string())
        .bind(attempt.state.as_str())
        .bind(attempt.details.clone())
        .bind(i64::from(attempt.retry_count))
        .bind(i64::from(attempt.max_attempts))
        .bind(optional_timestamp(attempt.next_attempt_at)?)
        .bind(attempt.last_error.clone())
        .bind(attempt.terminal_reason.clone())
        .bind(attempt.adapter_payload_hash.clone())
        .bind(format_timestamp(attempt.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(attempt)
    }

    async fn list_delivery_attempts(&self, limit: usize) -> Result<Vec<DeliveryAttempt>> {
        let rows = sqlx::query(
            r#"
            SELECT delivery_attempt_id, egress_event_id, state, details, retry_count, max_attempts,
                   next_attempt_at, last_error, terminal_reason, adapter_payload_hash, created_at, updated_at
            FROM channel_delivery_attempts
            ORDER BY created_at DESC, delivery_attempt_id DESC
            LIMIT ?1
            "#,
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_delivery_attempt_row).collect()
    }

    async fn list_due_delivery_attempts(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<DeliveryAttempt>> {
        let rows = sqlx::query(
            r#"
            SELECT delivery_attempt_id, egress_event_id, state, details, retry_count, max_attempts,
                   next_attempt_at, last_error, terminal_reason, adapter_payload_hash, created_at, updated_at
            FROM channel_delivery_attempts
            WHERE state = 'QUEUED'
               OR (state = 'RETRY_SCHEDULED' AND next_attempt_at IS NOT NULL AND next_attempt_at <= ?1)
            ORDER BY updated_at ASC, created_at ASC, delivery_attempt_id ASC
            LIMIT ?2
            "#,
        )
        .bind(format_timestamp(now)?)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_delivery_attempt_row).collect()
    }

    async fn record_binding_decision(
        &self,
        decision: ChannelBindingDecision,
    ) -> Result<ChannelBindingDecision> {
        decision.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_binding_decisions (
                binding_decision_id, channel_id, external_user_id, external_thread_id,
                identity_binding_id, thread_binding_id, decision_kind, reason, operator_id, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
        )
        .bind(decision.binding_decision_id.0.to_string())
        .bind(decision.channel_id.0.to_string())
        .bind(decision.external_user_id.clone())
        .bind(decision.external_thread_id.clone())
        .bind(
            decision
                .identity_binding_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
        .bind(
            decision
                .thread_binding_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
        .bind(decision.decision_kind.as_str())
        .bind(decision.reason.clone())
        .bind(decision.operator_id.clone())
        .bind(format_timestamp(decision.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(decision)
    }

    async fn get_binding_decision(
        &self,
        decision_id: &ChannelBindingDecisionId,
    ) -> Result<Option<ChannelBindingDecision>> {
        let row = sqlx::query(
            r#"
            SELECT binding_decision_id, channel_id, external_user_id, external_thread_id,
                   identity_binding_id, thread_binding_id, decision_kind, reason, operator_id, created_at
            FROM channel_binding_decisions
            WHERE binding_decision_id = ?1
            "#,
        )
        .bind(decision_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_binding_decision_row).transpose()
    }

    async fn list_binding_decisions(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecision>> {
        let rows = if let Some(channel_id) = channel_id {
            sqlx::query(
                r#"
                SELECT binding_decision_id, channel_id, external_user_id, external_thread_id,
                       identity_binding_id, thread_binding_id, decision_kind, reason, operator_id, created_at
                FROM channel_binding_decisions
                WHERE channel_id = ?1
                ORDER BY created_at DESC, binding_decision_id DESC
                LIMIT ?2
                "#,
            )
            .bind(channel_id.0.to_string())
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT binding_decision_id, channel_id, external_user_id, external_thread_id,
                       identity_binding_id, thread_binding_id, decision_kind, reason, operator_id, created_at
                FROM channel_binding_decisions
                ORDER BY created_at DESC, binding_decision_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_binding_decision_row).collect()
    }
}

fn map_channel_row(row: sqlx::sqlite::SqliteRow) -> Result<Channel> {
    Ok(Channel {
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        kind: parse_channel_kind(row.get::<&str, _>("kind"))?,
        adapter_id: row.get("adapter_id"),
        state: parse_channel_state(row.get::<&str, _>("state"))?,
        risk_class: parse_risk_class(row.get::<&str, _>("risk_class"))?,
        capabilities: parse_capabilities(row.get::<&str, _>("capabilities_json"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_identity_binding_row(row: sqlx::sqlite::SqliteRow) -> Result<ChannelIdentityBinding> {
    Ok(ChannelIdentityBinding {
        identity_binding_id: ChannelIdentityBindingId(Uuid::parse_str(
            row.get::<&str, _>("identity_binding_id"),
        )?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        external_user_id: row.get("external_user_id"),
        workspace_id: row.get("workspace_id"),
        state: parse_identity_state(row.get::<&str, _>("state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_thread_binding_row(row: sqlx::sqlite::SqliteRow) -> Result<ChannelThreadBinding> {
    Ok(ChannelThreadBinding {
        thread_binding_id: ChannelThreadBindingId(Uuid::parse_str(
            row.get::<&str, _>("thread_binding_id"),
        )?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        external_thread_id: row.get("external_thread_id"),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        workspace_id: row.get("workspace_id"),
        state: parse_thread_state(row.get::<&str, _>("state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_ingress_event_row(row: sqlx::sqlite::SqliteRow) -> Result<IngressEvent> {
    Ok(IngressEvent {
        ingress_event_id: IngressEventId(Uuid::parse_str(row.get::<&str, _>("ingress_event_id"))?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        kind: parse_ingress_kind(row.get::<&str, _>("kind"))?,
        external_message_id: row.get("external_message_id"),
        external_thread_id: row.get("external_thread_id"),
        external_user_id: row.get("external_user_id"),
        text: row.get("text"),
        attachments_json: row.get("attachments_json"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn map_binding_decision_row(row: sqlx::sqlite::SqliteRow) -> Result<ChannelBindingDecision> {
    Ok(ChannelBindingDecision {
        binding_decision_id: ChannelBindingDecisionId(Uuid::parse_str(
            row.get::<&str, _>("binding_decision_id"),
        )?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        external_user_id: row.get("external_user_id"),
        external_thread_id: row.get("external_thread_id"),
        identity_binding_id: match row.get::<Option<String>, _>("identity_binding_id") {
            Some(value) => Some(ChannelIdentityBindingId(Uuid::parse_str(&value)?)),
            None => None,
        },
        thread_binding_id: match row.get::<Option<String>, _>("thread_binding_id") {
            Some(value) => Some(ChannelThreadBindingId(Uuid::parse_str(&value)?)),
            None => None,
        },
        decision_kind: parse_binding_decision_kind(row.get::<&str, _>("decision_kind"))?,
        reason: row.get("reason"),
        operator_id: row.get("operator_id"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn map_ingress_diagnostic_row(row: sqlx::sqlite::SqliteRow) -> Result<ChannelIngressDiagnostic> {
    Ok(ChannelIngressDiagnostic {
        ingress_diagnostic_id: ChannelIngressDiagnosticId(Uuid::parse_str(
            row.get::<&str, _>("ingress_diagnostic_id"),
        )?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        external_message_id: row.get("external_message_id"),
        external_thread_id: row.get("external_thread_id"),
        external_user_id: row.get("external_user_id"),
        cursor: row.get("cursor"),
        payload_hash: row.get("payload_hash"),
        received_at: parse_timestamp(row.get::<&str, _>("received_at"))?,
        normalized_at: parse_timestamp(row.get::<&str, _>("normalized_at"))?,
        duplicate_reason: row.get("duplicate_reason"),
        out_of_order_reason: row.get("out_of_order_reason"),
        attachment_skipped_reason: row.get("attachment_skipped_reason"),
        binding_decision_id: match row.get::<Option<String>, _>("binding_decision_id") {
            Some(value) => Some(ChannelBindingDecisionId(Uuid::parse_str(&value)?)),
            None => None,
        },
        degraded_marker: row.get("degraded_marker"),
    })
}

fn map_delivery_attempt_row(row: sqlx::sqlite::SqliteRow) -> Result<DeliveryAttempt> {
    Ok(DeliveryAttempt {
        delivery_attempt_id: DeliveryAttemptId(Uuid::parse_str(
            row.get::<&str, _>("delivery_attempt_id"),
        )?),
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        state: parse_delivery_state(row.get::<&str, _>("state"))?,
        details: row.get("details"),
        retry_count: row.get::<i64, _>("retry_count") as u32,
        max_attempts: row.get::<i64, _>("max_attempts") as u32,
        next_attempt_at: parse_optional_timestamp(row.get::<Option<&str>, _>("next_attempt_at"))?,
        last_error: row.get("last_error"),
        terminal_reason: row.get("terminal_reason"),
        adapter_payload_hash: row.get("adapter_payload_hash"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_egress_event_row(row: sqlx::sqlite::SqliteRow) -> Result<EgressEvent> {
    Ok(EgressEvent {
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        thread_binding_id: ChannelThreadBindingId(Uuid::parse_str(
            row.get::<&str, _>("thread_binding_id"),
        )?),
        kind: parse_egress_kind(row.get::<&str, _>("kind"))?,
        body_text: row.get("body_text"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn capabilities_to_json(capabilities: &[ChannelCapability]) -> Result<String> {
    let values: Vec<&str> = capabilities.iter().map(ChannelCapability::as_str).collect();
    Ok(serde_json::to_string(&values)?)
}

fn parse_capabilities(value: &str) -> Result<Vec<ChannelCapability>> {
    let values: Vec<String> = serde_json::from_str(value)?;
    values
        .into_iter()
        .map(|value| parse_capability(&value))
        .collect()
}

fn parse_channel_kind(value: &str) -> Result<ChannelKind> {
    match value {
        "FEISHU" => Ok(ChannelKind::Feishu),
        "EMAIL" => Ok(ChannelKind::Email),
        _ => Err(anyhow!("unknown channel kind: {value}")),
    }
}

fn parse_channel_state(value: &str) -> Result<ChannelState> {
    match value {
        "DISABLED" => Ok(ChannelState::Disabled),
        "ENABLED" => Ok(ChannelState::Enabled),
        _ => Err(anyhow!("unknown channel state: {value}")),
    }
}

fn parse_capability(value: &str) -> Result<ChannelCapability> {
    match value {
        "INBOUND_TEXT" => Ok(ChannelCapability::InboundText),
        "OUTBOUND_TEXT" => Ok(ChannelCapability::OutboundText),
        _ => Err(anyhow!("unknown channel capability: {value}")),
    }
}

fn parse_risk_class(value: &str) -> Result<ChannelRiskClass> {
    match value {
        "TEAM_COLLABORATION" => Ok(ChannelRiskClass::TeamCollaboration),
        "ASYNC_PERSONAL" => Ok(ChannelRiskClass::AsyncPersonal),
        _ => Err(anyhow!("unknown channel risk class: {value}")),
    }
}

fn parse_identity_state(value: &str) -> Result<ChannelIdentityBindingState> {
    match value {
        "UNBOUND" => Ok(ChannelIdentityBindingState::Unbound),
        "REVIEW_NEEDED" => Ok(ChannelIdentityBindingState::ReviewNeeded),
        "ACTIVE" => Ok(ChannelIdentityBindingState::Active),
        "REJECTED" => Ok(ChannelIdentityBindingState::Rejected),
        "RESET" => Ok(ChannelIdentityBindingState::Reset),
        _ => Err(anyhow!("unknown channel identity binding state: {value}")),
    }
}

fn parse_thread_state(value: &str) -> Result<ChannelThreadBindingState> {
    match value {
        "UNBOUND" => Ok(ChannelThreadBindingState::Unbound),
        "REVIEW_NEEDED" => Ok(ChannelThreadBindingState::ReviewNeeded),
        "ACTIVE" => Ok(ChannelThreadBindingState::Active),
        "REJECTED" => Ok(ChannelThreadBindingState::Rejected),
        "RESET" => Ok(ChannelThreadBindingState::Reset),
        "CLOSED" => Ok(ChannelThreadBindingState::Closed),
        _ => Err(anyhow!("unknown channel thread binding state: {value}")),
    }
}

fn parse_binding_decision_kind(value: &str) -> Result<ChannelBindingDecisionKind> {
    match value {
        "OBSERVED" => Ok(ChannelBindingDecisionKind::Observed),
        "APPROVED" => Ok(ChannelBindingDecisionKind::Approved),
        "REJECTED" => Ok(ChannelBindingDecisionKind::Rejected),
        "RESET" => Ok(ChannelBindingDecisionKind::Reset),
        "REBOUND" => Ok(ChannelBindingDecisionKind::Rebound),
        _ => Err(anyhow!("unknown channel binding decision kind: {value}")),
    }
}

fn parse_ingress_kind(value: &str) -> Result<IngressEventKind> {
    match value {
        "MESSAGE_RECEIVED" => Ok(IngressEventKind::MessageReceived),
        _ => Err(anyhow!("unknown channel ingress event kind: {value}")),
    }
}

#[allow(dead_code)]
fn parse_egress_kind(value: &str) -> Result<EgressEventKind> {
    match value {
        "ASSISTANT_RESPONSE" => Ok(EgressEventKind::AssistantResponse),
        _ => Err(anyhow!("unknown channel egress event kind: {value}")),
    }
}

fn parse_delivery_state(value: &str) -> Result<DeliveryAttemptState> {
    match value {
        "QUEUED" => Ok(DeliveryAttemptState::Queued),
        "IN_PROGRESS" => Ok(DeliveryAttemptState::InProgress),
        "SENT" => Ok(DeliveryAttemptState::Sent),
        "RETRY_SCHEDULED" => Ok(DeliveryAttemptState::RetryScheduled),
        "DEGRADED" => Ok(DeliveryAttemptState::Degraded),
        "FAILED" => Ok(DeliveryAttemptState::Failed),
        "CANCELED" => Ok(DeliveryAttemptState::Canceled),
        _ => Err(anyhow!("unknown channel delivery attempt state: {value}")),
    }
}

fn optional_timestamp(value: Option<OffsetDateTime>) -> Result<Option<String>> {
    value.map(format_timestamp).transpose()
}

fn parse_optional_timestamp(value: Option<&str>) -> Result<Option<OffsetDateTime>> {
    value.map(parse_timestamp).transpose()
}

async fn get_identity_binding_by_id(
    pool: &sqlx::SqlitePool,
    binding_id: &ChannelIdentityBindingId,
) -> Result<Option<ChannelIdentityBinding>> {
    let row = sqlx::query(
        r#"
        SELECT identity_binding_id, channel_id, external_user_id, workspace_id, state, created_at, updated_at
        FROM channel_identity_bindings
        WHERE identity_binding_id = ?1
        "#,
    )
    .bind(binding_id.0.to_string())
    .fetch_optional(pool)
    .await?;
    row.map(map_identity_binding_row).transpose()
}

async fn get_thread_binding_by_id(
    pool: &sqlx::SqlitePool,
    binding_id: &ChannelThreadBindingId,
) -> Result<Option<ChannelThreadBinding>> {
    let row = sqlx::query(
        r#"
        SELECT thread_binding_id, channel_id, external_thread_id, session_id, workspace_id, state, created_at, updated_at
        FROM channel_thread_bindings
        WHERE thread_binding_id = ?1
        "#,
    )
    .bind(binding_id.0.to_string())
    .fetch_optional(pool)
    .await?;
    row.map(map_thread_binding_row).transpose()
}
