use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelCapability, ChannelDeliveryPurpose, ChannelDeliverySourceEvidence,
    ChannelDeliveryWorkerLeaseRecord, ChannelId, ChannelIdentityBinding, ChannelIdentityBindingId,
    ChannelIdentityBindingState, ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind,
    ChannelPairingPolicy, ChannelRiskClass, ChannelState, ChannelTaskDeliveryLink,
    ChannelTaskDeliveryLinkId, ChannelThreadBinding, ChannelThreadBindingId,
    ChannelThreadBindingState, ChannelTraceId, DeliveryAttempt, DeliveryAttemptId,
    DeliveryAttemptState, EgressEvent, EgressEventId, EgressEventKind, FeishuCallbackEventMode,
    FeishuCallbackEvidence, FeishuCallbackReceipt, FeishuCallbackReceiptId,
    FeishuChannelCheckEvidence, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, IngressEvent, IngressEventId,
    IngressEventKind, SessionId, TaskId,
};
use zen_agent_ports::{
    ChannelControlDeliveryEnqueueOutcome, ChannelControlDeliveryEnqueueRequest, ChannelStorePort,
    ChannelWorkerLeaseAcquireRequest, ChannelWorkerLeaseAcquireResult, ChannelWorkerLeasePort,
    ChannelWorkerLeaseTickRecordRequest, LatestChannelDeliveryRecord,
};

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
                channel_id, kind, adapter_id, state, risk_class, capabilities_json,
                pairing_enabled, pairing_ttl_seconds, pairing_max_attempts, pairing_key_ref,
                im_controls_enabled, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(adapter_id) DO UPDATE SET
                state = excluded.state,
                risk_class = excluded.risk_class,
                capabilities_json = excluded.capabilities_json,
                pairing_enabled = excluded.pairing_enabled,
                pairing_ttl_seconds = excluded.pairing_ttl_seconds,
                pairing_max_attempts = excluded.pairing_max_attempts,
                pairing_key_ref = excluded.pairing_key_ref,
                im_controls_enabled = excluded.im_controls_enabled,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(channel.channel_id.0.to_string())
        .bind(channel.kind.as_str())
        .bind(channel.adapter_id.clone())
        .bind(channel.state.as_str())
        .bind(channel.risk_class.as_str())
        .bind(capabilities_to_json(&channel.capabilities)?)
        .bind(channel.pairing_policy.enabled)
        .bind(i64::from(channel.pairing_policy.ttl_seconds))
        .bind(i64::from(channel.pairing_policy.max_attempts))
        .bind(channel.pairing_policy.code_derivation_key_ref.clone())
        .bind(channel.im_controls_enabled)
        .bind(format_timestamp(channel.created_at)?)
        .bind(format_timestamp(channel.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(channel)
    }

    async fn get_channel(&self, channel_id: &ChannelId) -> Result<Option<Channel>> {
        let row = sqlx::query(
            r#"
            SELECT channel_id, kind, adapter_id, state, risk_class, capabilities_json,
                   pairing_enabled, pairing_ttl_seconds, pairing_max_attempts, pairing_key_ref,
                   im_controls_enabled, created_at, updated_at
            FROM channels
            WHERE channel_id = ?1
            "#,
        )
        .bind(channel_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_channel_row).transpose()
    }

    async fn update_channel_pairing_policy(
        &self,
        channel_id: &ChannelId,
        policy: ChannelPairingPolicy,
    ) -> Result<Option<Channel>> {
        policy.validate()?;
        sqlx::query(
            r#"
            UPDATE channels
            SET pairing_enabled = ?2,
                pairing_ttl_seconds = ?3,
                pairing_max_attempts = ?4,
                pairing_key_ref = ?5,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE channel_id = ?1
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(policy.enabled)
        .bind(i64::from(policy.ttl_seconds))
        .bind(i64::from(policy.max_attempts))
        .bind(policy.code_derivation_key_ref)
        .execute(&self.pool)
        .await?;
        self.get_channel(channel_id).await
    }

    async fn update_channel_im_controls_enabled(
        &self,
        channel_id: &ChannelId,
        enabled: bool,
    ) -> Result<Option<Channel>> {
        sqlx::query(
            r#"
            UPDATE channels
            SET im_controls_enabled = ?2,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
            WHERE channel_id = ?1
            "#,
        )
        .bind(channel_id.0.to_string())
        .bind(enabled)
        .execute(&self.pool)
        .await?;
        self.get_channel(channel_id).await
    }

    async fn get_channel_by_adapter_id(&self, adapter_id: &str) -> Result<Option<Channel>> {
        let row = sqlx::query(
            r#"
            SELECT channel_id, kind, adapter_id, state, risk_class, capabilities_json,
                   pairing_enabled, pairing_ttl_seconds, pairing_max_attempts, pairing_key_ref,
                   im_controls_enabled, created_at, updated_at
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
            SELECT channel_id, kind, adapter_id, state, risk_class, capabilities_json,
                   pairing_enabled, pairing_ttl_seconds, pairing_max_attempts, pairing_key_ref,
                   im_controls_enabled, created_at, updated_at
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
                ingress_event_id, channel_trace_id, channel_id, kind, external_message_id,
                external_thread_id, external_user_id, text, attachments_json, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(channel_id, external_message_id) DO NOTHING
            "#,
        )
        .bind(event.ingress_event_id.0.to_string())
        .bind(
            event
                .channel_trace_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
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
        // A conflict is an existing persistent claim, not a newly accepted UUID.
        self.get_ingress_event_by_external_message_id(&event.channel_id, &event.external_message_id)
            .await?
            .ok_or_else(|| anyhow!("channel.ingress.claim_missing"))
    }

    async fn channel_task_id_for_ingress(
        &self,
        ingress_id: &IngressEventId,
        session_id: &SessionId,
    ) -> Result<Option<TaskId>> {
        // Bound the lookup to the trusted session (existing session/sequence
        // index). Never recover an exact ID from the masked operator projection.
        let rows = sqlx::query(
            "SELECT DISTINCT json_extract(payload_json, '$.task_id') AS task_id
             FROM runtime_events WHERE session_id = ?1
             AND event_kind = 'ChannelPromptEvidenceRecorded'
             AND json_extract(payload_json, '$.source_ingress_event_id') = ?2 LIMIT 2",
        )
        .bind(session_id.0.to_string())
        .bind(ingress_id.0.to_string())
        .fetch_all(&self.pool)
        .await?;
        ensure!(rows.len() <= 1, "channel.ingress.receipt_conflict");
        rows.first()
            .map(|row| {
                let value: String = row.try_get("task_id")?;
                Ok(TaskId(Uuid::parse_str(&value)?))
            })
            .transpose()
    }

    async fn get_ingress_event_by_external_message_id(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<IngressEvent>> {
        let row = sqlx::query(
            r#"
            SELECT ingress_event_id, channel_trace_id, channel_id, kind, external_message_id, external_thread_id,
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
                ingress_diagnostic_id, channel_trace_id, channel_id, external_message_id, external_thread_id,
                external_user_id, cursor, payload_hash, received_at, normalized_at,
                duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                binding_decision_id, degraded_marker, command_kind, command_outcome, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
            "#,
        )
        .bind(diagnostic.ingress_diagnostic_id.0.to_string())
        .bind(diagnostic.channel_trace_id.as_ref().map(|value| value.0.to_string()))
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
        .bind(diagnostic.command_kind.clone())
        .bind(diagnostic.command_outcome.clone())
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
            SELECT ingress_diagnostic_id, channel_trace_id, channel_id, external_message_id, external_thread_id,
                   external_user_id, cursor, payload_hash, received_at, normalized_at,
                   duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                   binding_decision_id, degraded_marker, command_kind, command_outcome, created_at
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
                SELECT ingress_diagnostic_id, channel_trace_id, channel_id, external_message_id, external_thread_id,
                       external_user_id, cursor, payload_hash, received_at, normalized_at,
                       duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                       binding_decision_id, degraded_marker, command_kind, command_outcome, created_at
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
                SELECT ingress_diagnostic_id, channel_trace_id, channel_id, external_message_id, external_thread_id,
                       external_user_id, cursor, payload_hash, received_at, normalized_at,
                       duplicate_reason, out_of_order_reason, attachment_skipped_reason,
                       binding_decision_id, degraded_marker, command_kind, command_outcome, created_at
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
                egress_event_id, channel_trace_id, channel_id, thread_binding_id, kind,
                delivery_purpose, delivery_reference_id, source_workspace_id, source_reference_id,
                scheduler_allowed, autonomy_allowed, delegation_allowed, body_text, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
            "#,
        )
        .bind(event.egress_event_id.0.to_string())
        .bind(
            event
                .channel_trace_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
        .bind(event.channel_id.0.to_string())
        .bind(event.thread_binding_id.0.to_string())
        .bind(event.kind.as_str())
        .bind(event.delivery_purpose.as_str())
        .bind(event.delivery_reference_id.clone())
        .bind(
            event
                .source_evidence
                .as_ref()
                .map(|value| value.workspace_id.clone()),
        )
        .bind(
            event
                .source_evidence
                .as_ref()
                .and_then(|value| value.source_reference_id.clone()),
        )
        .bind(
            event
                .source_evidence
                .as_ref()
                .map(|value| i64::from(value.scheduler_allowed)),
        )
        .bind(
            event
                .source_evidence
                .as_ref()
                .map(|value| i64::from(value.autonomy_allowed)),
        )
        .bind(
            event
                .source_evidence
                .as_ref()
                .map(|value| i64::from(value.delegation_allowed)),
        )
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
            SELECT egress_event_id, channel_trace_id, channel_id, thread_binding_id, kind,
                   delivery_purpose, delivery_reference_id, source_workspace_id,
                   source_reference_id, scheduler_allowed, autonomy_allowed, delegation_allowed,
                   body_text, created_at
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
                delivery_attempt_id, channel_trace_id, egress_event_id, state, details, retry_count,
                max_attempts, next_attempt_at, last_error, terminal_reason, adapter_payload_hash,
                provider_message_id_summary, governance_decision, governance_reason_code,
                next_eligible_at, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
            "#,
        )
        .bind(attempt.delivery_attempt_id.0.to_string())
        .bind(
            attempt
                .channel_trace_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
        .bind(attempt.egress_event_id.0.to_string())
        .bind(attempt.state.as_str())
        .bind(attempt.details.clone())
        .bind(i64::from(attempt.retry_count))
        .bind(i64::from(attempt.max_attempts))
        .bind(optional_timestamp(attempt.next_attempt_at)?)
        .bind(attempt.last_error.clone())
        .bind(attempt.terminal_reason.clone())
        .bind(attempt.adapter_payload_hash.clone())
        .bind(attempt.provider_message_id_summary.clone())
        .bind(attempt.governance_decision.clone())
        .bind(attempt.governance_reason_code.clone())
        .bind(optional_timestamp(attempt.next_eligible_at)?)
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
            SELECT delivery_attempt_id, channel_trace_id, egress_event_id, state, details, retry_count,
                   max_attempts, next_attempt_at, last_error, terminal_reason, adapter_payload_hash,
                   provider_message_id_summary, governance_decision, governance_reason_code,
                   next_eligible_at, created_at, updated_at
            FROM channel_delivery_attempts
            WHERE delivery_attempt_id = ?1
            "#,
        )
        .bind(attempt_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_delivery_attempt_row).transpose()
    }

    async fn get_latest_delivery_for_thread(
        &self,
        thread_binding_id: &ChannelThreadBindingId,
    ) -> Result<Option<LatestChannelDeliveryRecord>> {
        let row = sqlx::query(
            r#"
            SELECT a.delivery_attempt_id, a.channel_trace_id, a.egress_event_id, a.state,
                   a.details, a.retry_count, a.max_attempts, a.next_attempt_at, a.last_error,
                   a.terminal_reason, a.adapter_payload_hash, a.provider_message_id_summary,
                   a.governance_decision, a.governance_reason_code, a.next_eligible_at,
                   a.created_at, a.updated_at, e.delivery_purpose
            FROM channel_egress_events e
            JOIN channel_delivery_attempts a ON a.egress_event_id = e.egress_event_id
            WHERE e.thread_binding_id = ?1
            ORDER BY a.updated_at DESC, a.delivery_attempt_id DESC
            LIMIT 1
            "#,
        )
        .bind(thread_binding_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(|row| {
            let delivery_purpose = parse_delivery_purpose(row.get::<&str, _>("delivery_purpose"))?;
            let delivery_attempt = map_delivery_attempt_row(row)?;
            Ok(LatestChannelDeliveryRecord {
                delivery_attempt,
                delivery_purpose,
            })
        })
        .transpose()
    }

    async fn enqueue_control_delivery(
        &self,
        request: ChannelControlDeliveryEnqueueRequest,
    ) -> Result<ChannelControlDeliveryEnqueueOutcome> {
        let mut transaction = self.pool.begin().await?;
        let outcome: Result<ChannelControlDeliveryEnqueueOutcome> = async {
            let binding = sqlx::query(
                "SELECT channel_id, state FROM channel_thread_bindings WHERE thread_binding_id = ?1",
            )
            .bind(request.thread_binding_id.0.to_string())
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or_else(|| anyhow!("control delivery thread binding not found"))?;
            ensure!(
                binding.get::<&str, _>("channel_id") == request.channel_id.0.to_string(),
                "control delivery thread channel mismatch"
            );
            ensure!(
                binding.get::<&str, _>("state") == "ACTIVE",
                "control delivery requires active thread binding"
            );
            let trace_channel = sqlx::query_scalar::<_, String>(
                "SELECT channel_id FROM channel_traces WHERE channel_trace_id = ?1",
            )
            .bind(request.channel_trace_id.0.to_string())
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or_else(|| anyhow!("control delivery channel trace not found"))?;
            ensure!(
                trace_channel == request.channel_id.0.to_string(),
                "control delivery trace channel mismatch"
            );

            let replay = sqlx::query(
                r#"
                SELECT egress_event_id, channel_trace_id, channel_id, thread_binding_id, kind,
                       delivery_purpose, delivery_reference_id, source_workspace_id,
                       source_reference_id, scheduler_allowed, autonomy_allowed, delegation_allowed,
                       body_text, created_at
                FROM channel_egress_events
                WHERE delivery_purpose = 'control_result' AND delivery_reference_id = ?1
                LIMIT 1
                "#,
            )
            .bind(request.channel_trace_id.0.to_string())
            .fetch_optional(&mut *transaction)
            .await?;
            if let Some(row) = replay {
                let egress_event = map_egress_event_row(row)?;
                ensure!(
                    egress_event.channel_id == request.channel_id
                        && egress_event.thread_binding_id == request.thread_binding_id
                        && egress_event.channel_trace_id.as_ref()
                            == Some(&request.channel_trace_id),
                    "existing control delivery scope mismatch"
                );
                ensure!(
                    egress_event.body_text == request.body_text,
                    "existing control delivery body mismatch"
                );
                let attempt_row = sqlx::query(
                    r#"
                    SELECT delivery_attempt_id, channel_trace_id, egress_event_id, state, details,
                           retry_count, max_attempts, next_attempt_at, last_error, terminal_reason,
                           adapter_payload_hash, provider_message_id_summary, governance_decision,
                           governance_reason_code, next_eligible_at, created_at, updated_at
                    FROM channel_delivery_attempts
                    WHERE egress_event_id = ?1
                    ORDER BY created_at ASC, delivery_attempt_id ASC
                    LIMIT 1
                    "#,
                )
                .bind(egress_event.egress_event_id.0.to_string())
                .fetch_one(&mut *transaction)
                .await?;
                return Ok(ChannelControlDeliveryEnqueueOutcome {
                    egress_event,
                    delivery_attempt: map_delivery_attempt_row(attempt_row)?,
                });
            }

            let egress_event = EgressEvent::control_result(
                Uuid::new_v4(),
                request.channel_trace_id.clone(),
                request.channel_id.clone(),
                request.thread_binding_id.clone(),
                request.body_text.clone(),
                request.now,
            );
            egress_event.validate()?;
            sqlx::query(
                r#"
                INSERT INTO channel_egress_events (
                    egress_event_id, channel_trace_id, channel_id, thread_binding_id, kind,
                    delivery_purpose, delivery_reference_id, body_text, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                "#,
            )
            .bind(egress_event.egress_event_id.0.to_string())
            .bind(request.channel_trace_id.0.to_string())
            .bind(request.channel_id.0.to_string())
            .bind(request.thread_binding_id.0.to_string())
            .bind(egress_event.kind.as_str())
            .bind(egress_event.delivery_purpose.as_str())
            .bind(egress_event.delivery_reference_id.clone())
            .bind(egress_event.body_text.clone())
            .bind(format_timestamp(request.now)?)
            .execute(&mut *transaction)
            .await?;

            let delivery_attempt = DeliveryAttempt::queued(
                Uuid::new_v4(),
                egress_event.egress_event_id.clone(),
                request.now,
            )
            .with_channel_trace_id(request.channel_trace_id.clone());
            delivery_attempt.validate()?;
            sqlx::query(
                r#"
                INSERT INTO channel_delivery_attempts (
                    delivery_attempt_id, channel_trace_id, egress_event_id, state, details,
                    retry_count, max_attempts, next_attempt_at, last_error, terminal_reason,
                    adapter_payload_hash, provider_message_id_summary, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                "#,
            )
            .bind(delivery_attempt.delivery_attempt_id.0.to_string())
            .bind(request.channel_trace_id.0.to_string())
            .bind(egress_event.egress_event_id.0.to_string())
            .bind(delivery_attempt.state.as_str())
            .bind(delivery_attempt.details.clone())
            .bind(i64::from(delivery_attempt.retry_count))
            .bind(i64::from(delivery_attempt.max_attempts))
            .bind(Option::<String>::None)
            .bind(Option::<String>::None)
            .bind(Option::<String>::None)
            .bind(Option::<String>::None)
            .bind(Option::<String>::None)
            .bind(format_timestamp(request.now)?)
            .bind(format_timestamp(request.now)?)
            .execute(&mut *transaction)
            .await?;

            Ok(ChannelControlDeliveryEnqueueOutcome {
                egress_event,
                delivery_attempt,
            })
        }
        .await;

        match outcome {
            Ok(outcome) => {
                transaction.commit().await?;
                Ok(outcome)
            }
            Err(error) => {
                transaction.rollback().await?;
                Err(error)
            }
        }
    }

    async fn record_task_delivery_link(
        &self,
        link: ChannelTaskDeliveryLink,
    ) -> Result<ChannelTaskDeliveryLink> {
        link.validate()?;
        sqlx::query(
            r#"
            INSERT INTO channel_task_delivery_links (
                task_delivery_link_id, task_id, delivery_purpose,
                egress_event_id, delivery_attempt_id, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
        )
        .bind(link.task_delivery_link_id.0.to_string())
        .bind(link.task_id.0.to_string())
        .bind(link.delivery_purpose.clone())
        .bind(link.egress_event_id.0.to_string())
        .bind(link.delivery_attempt_id.0.to_string())
        .bind(format_timestamp(link.created_at)?)
        .execute(&self.pool)
        .await?;
        Ok(link)
    }

    async fn get_task_delivery_link(
        &self,
        task_id: &TaskId,
        delivery_purpose: &str,
    ) -> Result<Option<ChannelTaskDeliveryLink>> {
        let row = sqlx::query(
            r#"
            SELECT task_delivery_link_id, task_id, delivery_purpose,
                   egress_event_id, delivery_attempt_id, created_at
            FROM channel_task_delivery_links
            WHERE task_id = ?1 AND delivery_purpose = ?2
            "#,
        )
        .bind(task_id.0.to_string())
        .bind(delivery_purpose)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_task_delivery_link_row).transpose()
    }

    async fn update_delivery_attempt(&self, attempt: DeliveryAttempt) -> Result<DeliveryAttempt> {
        attempt.validate()?;
        sqlx::query(
            r#"
            UPDATE channel_delivery_attempts
            SET channel_trace_id = ?2,
                state = ?3,
                details = ?4,
                retry_count = ?5,
                max_attempts = ?6,
                next_attempt_at = ?7,
                last_error = ?8,
                terminal_reason = ?9,
                adapter_payload_hash = ?10,
                provider_message_id_summary = ?11,
                governance_decision = ?12,
                governance_reason_code = ?13,
                next_eligible_at = ?14,
                updated_at = ?15
            WHERE delivery_attempt_id = ?1
            "#,
        )
        .bind(attempt.delivery_attempt_id.0.to_string())
        .bind(
            attempt
                .channel_trace_id
                .as_ref()
                .map(|value| value.0.to_string()),
        )
        .bind(attempt.state.as_str())
        .bind(attempt.details.clone())
        .bind(i64::from(attempt.retry_count))
        .bind(i64::from(attempt.max_attempts))
        .bind(optional_timestamp(attempt.next_attempt_at)?)
        .bind(attempt.last_error.clone())
        .bind(attempt.terminal_reason.clone())
        .bind(attempt.adapter_payload_hash.clone())
        .bind(attempt.provider_message_id_summary.clone())
        .bind(attempt.governance_decision.clone())
        .bind(attempt.governance_reason_code.clone())
        .bind(optional_timestamp(attempt.next_eligible_at)?)
        .bind(format_timestamp(attempt.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(attempt)
    }

    async fn list_delivery_attempts(&self, limit: usize) -> Result<Vec<DeliveryAttempt>> {
        let rows = sqlx::query(
            r#"
            SELECT delivery_attempt_id, channel_trace_id, egress_event_id, state, details, retry_count,
                   max_attempts, next_attempt_at, last_error, terminal_reason, adapter_payload_hash,
                   provider_message_id_summary, governance_decision, governance_reason_code,
                   next_eligible_at, created_at, updated_at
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
            SELECT delivery_attempt_id, channel_trace_id, egress_event_id, state, details, retry_count,
                   max_attempts, next_attempt_at, last_error, terminal_reason, adapter_payload_hash,
                   provider_message_id_summary, governance_decision, governance_reason_code,
                   next_eligible_at, created_at, updated_at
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
                binding_decision_id, channel_trace_id, channel_id, external_user_id, external_thread_id,
                identity_binding_id, thread_binding_id, decision_kind, decision_kind_detail,
                reason, operator_id, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
        )
        .bind(decision.binding_decision_id.0.to_string())
        .bind(decision.channel_trace_id.as_ref().map(|value| value.0.to_string()))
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
        .bind(binding_decision_storage_values(&decision.decision_kind).0)
        .bind(binding_decision_storage_values(&decision.decision_kind).1)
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
            SELECT binding_decision_id, channel_trace_id, channel_id, external_user_id, external_thread_id,
                   identity_binding_id, thread_binding_id, decision_kind, decision_kind_detail, reason, operator_id, created_at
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
                SELECT binding_decision_id, channel_trace_id, channel_id, external_user_id, external_thread_id,
                       identity_binding_id, thread_binding_id, decision_kind, decision_kind_detail, reason, operator_id, created_at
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
                SELECT binding_decision_id, channel_trace_id, channel_id, external_user_id, external_thread_id,
                       identity_binding_id, thread_binding_id, decision_kind, decision_kind_detail, reason, operator_id, created_at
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

    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        config.validate()?;
        sqlx::query(
            r#"
            INSERT INTO feishu_channel_configs (
                config_id, adapter_id, tenant_key_summary, app_id_summary, app_secret_ref,
                verification_token_ref, encrypt_key_ref, encrypted_callback_enabled,
                bot_user_id_summary, base_url_host_summary, callback_public_url_summary,
                event_mode, enabled_event_types_json, allowed_chat_types_json,
                outbound_text_enabled, network_egress_policy_ref, trust_policy_ref,
                readiness_state, reason_code, created_at, updated_at, app_id, tenant_key
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)
            ON CONFLICT(adapter_id) DO UPDATE SET
                app_id = excluded.app_id,
                tenant_key = excluded.tenant_key,
                config_id = excluded.config_id,
                tenant_key_summary = excluded.tenant_key_summary,
                app_id_summary = excluded.app_id_summary,
                app_secret_ref = excluded.app_secret_ref,
                verification_token_ref = excluded.verification_token_ref,
                encrypt_key_ref = excluded.encrypt_key_ref,
                encrypted_callback_enabled = excluded.encrypted_callback_enabled,
                bot_user_id_summary = excluded.bot_user_id_summary,
                base_url_host_summary = excluded.base_url_host_summary,
                callback_public_url_summary = excluded.callback_public_url_summary,
                event_mode = excluded.event_mode,
                enabled_event_types_json = excluded.enabled_event_types_json,
                allowed_chat_types_json = excluded.allowed_chat_types_json,
                outbound_text_enabled = excluded.outbound_text_enabled,
                network_egress_policy_ref = excluded.network_egress_policy_ref,
                trust_policy_ref = excluded.trust_policy_ref,
                readiness_state = excluded.readiness_state,
                reason_code = excluded.reason_code,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(config.config_id.0.to_string())
        .bind(config.adapter_id.clone())
        .bind(config.tenant_key_summary.clone())
        .bind(config.app_id_summary.clone())
        .bind(config.app_secret_ref.clone())
        .bind(config.verification_token_ref.clone())
        .bind(config.encrypt_key_ref.clone())
        .bind(config.encrypted_callback_enabled)
        .bind(config.bot_user_id_summary.clone())
        .bind(config.base_url_host_summary.clone())
        .bind(config.callback_public_url_summary.clone())
        .bind(config.event_mode.as_str())
        .bind(serde_json::to_string(&config.enabled_event_types)?)
        .bind(serde_json::to_string(&config.allowed_chat_types)?)
        .bind(config.outbound_text_enabled)
        .bind(config.network_egress_policy_ref.clone())
        .bind(config.trust_policy_ref.clone())
        .bind(config.readiness_state.as_str())
        .bind(config.reason_code.as_str())
        .bind(format_timestamp(config.created_at)?)
        .bind(format_timestamp(config.updated_at)?)
        .bind(config.app_id.clone())
        .bind(config.tenant_key.clone())
        .execute(&self.pool)
        .await?;
        Ok(config)
    }

    async fn get_feishu_channel_config_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> Result<Option<FeishuChannelConfig>> {
        let row = sqlx::query(
            r#"
            SELECT config_id, adapter_id, tenant_key_summary, app_id_summary, app_secret_ref,
                   verification_token_ref, encrypt_key_ref, encrypted_callback_enabled,
                   bot_user_id_summary, base_url_host_summary, callback_public_url_summary,
                   event_mode, enabled_event_types_json, allowed_chat_types_json,
                   outbound_text_enabled, network_egress_policy_ref, trust_policy_ref,
                   readiness_state, reason_code, created_at, updated_at, app_id, tenant_key
            FROM feishu_channel_configs
            WHERE adapter_id = ?1
            "#,
        )
        .bind(adapter_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_feishu_channel_config_row).transpose()
    }

    async fn record_feishu_channel_check_evidence(
        &self,
        evidence: FeishuChannelCheckEvidence,
    ) -> Result<FeishuChannelCheckEvidence> {
        evidence.validate()?;
        sqlx::query(
            r#"
            INSERT INTO feishu_channel_check_evidence (
                evidence_id, adapter_id, state, reason_code, transport, endpoint_host_summary,
                credential_ref_summary_json, trust_posture, network_egress_posture,
                redaction_marker, message, checked_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            "#,
        )
        .bind(evidence.evidence_id.clone())
        .bind(evidence.adapter_id.clone())
        .bind(evidence.state.as_str())
        .bind(evidence.reason_code.as_str())
        .bind(evidence.transport.clone())
        .bind(evidence.endpoint_host_summary.clone())
        .bind(serde_json::to_string(&evidence.credential_ref_summary)?)
        .bind(evidence.trust_posture.clone())
        .bind(evidence.network_egress_posture.clone())
        .bind(evidence.redaction_marker.clone())
        .bind(evidence.message.clone())
        .bind(format_timestamp(evidence.checked_at)?)
        .execute(&self.pool)
        .await?;
        Ok(evidence)
    }

    async fn get_latest_feishu_channel_check_evidence(
        &self,
        adapter_id: &str,
    ) -> Result<Option<FeishuChannelCheckEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT evidence_id, adapter_id, state, reason_code, transport, endpoint_host_summary,
                   credential_ref_summary_json, trust_posture, network_egress_posture,
                   redaction_marker, message, checked_at
            FROM feishu_channel_check_evidence
            WHERE adapter_id = ?1
            ORDER BY checked_at DESC, evidence_id DESC
            LIMIT 1
            "#,
        )
        .bind(adapter_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_feishu_channel_check_evidence_row).transpose()
    }

    async fn record_feishu_callback_evidence(
        &self,
        evidence: FeishuCallbackEvidence,
    ) -> Result<FeishuCallbackEvidence> {
        evidence.validate()?;
        sqlx::query(
            r#"
            INSERT INTO feishu_callback_evidence (
                evidence_id, adapter_id, state, reason_code, event_id_summary,
                payload_hash_summary, redaction_marker, message, observed_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            "#,
        )
        .bind(evidence.evidence_id.clone())
        .bind(evidence.adapter_id.clone())
        .bind(evidence.state.as_str())
        .bind(evidence.reason_code.as_str())
        .bind(evidence.event_id_summary.clone())
        .bind(evidence.payload_hash_summary.clone())
        .bind(evidence.redaction_marker.clone())
        .bind(evidence.message.clone())
        .bind(format_timestamp(evidence.observed_at)?)
        .execute(&self.pool)
        .await?;
        Ok(evidence)
    }

    async fn get_latest_feishu_callback_evidence(
        &self,
        adapter_id: &str,
    ) -> Result<Option<FeishuCallbackEvidence>> {
        let row = sqlx::query(
            r#"
            SELECT evidence_id, adapter_id, state, reason_code, event_id_summary,
                   payload_hash_summary, redaction_marker, message, observed_at
            FROM feishu_callback_evidence
            WHERE adapter_id = ?1
            ORDER BY observed_at DESC, evidence_id DESC
            LIMIT 1
            "#,
        )
        .bind(adapter_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_feishu_callback_evidence_row).transpose()
    }

    async fn record_feishu_callback_receipt(
        &self,
        receipt: FeishuCallbackReceipt,
    ) -> Result<FeishuCallbackReceipt> {
        receipt.validate()?;
        sqlx::query(
            r#"
            INSERT INTO feishu_callback_receipts (
                receipt_id, adapter_id, event_id_dedupe_key, message_id_dedupe_key,
                event_id_summary, message_id_summary, payload_hash_summary, reason_code,
                redaction_marker, observed_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
        )
        .bind(receipt.receipt_id.0.to_string())
        .bind(receipt.adapter_id.clone())
        .bind(receipt.event_id_dedupe_key.clone())
        .bind(receipt.message_id_dedupe_key.clone())
        .bind(receipt.event_id_summary.clone())
        .bind(receipt.message_id_summary.clone())
        .bind(receipt.payload_hash_summary.clone())
        .bind(receipt.reason_code.as_str())
        .bind(receipt.redaction_marker.clone())
        .bind(format_timestamp(receipt.observed_at)?)
        .execute(&self.pool)
        .await?;
        Ok(receipt)
    }

    async fn get_feishu_callback_receipt_by_event_dedupe_key(
        &self,
        adapter_id: &str,
        event_id_dedupe_key: &str,
    ) -> Result<Option<FeishuCallbackReceipt>> {
        let row = sqlx::query(
            r#"
            SELECT receipt_id, adapter_id, event_id_dedupe_key, message_id_dedupe_key,
                   event_id_summary, message_id_summary, payload_hash_summary, reason_code,
                   redaction_marker, observed_at
            FROM feishu_callback_receipts
            WHERE adapter_id = ?1 AND event_id_dedupe_key = ?2
            LIMIT 1
            "#,
        )
        .bind(adapter_id)
        .bind(event_id_dedupe_key)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_feishu_callback_receipt_row).transpose()
    }

    async fn get_feishu_callback_receipt_by_message_dedupe_key(
        &self,
        adapter_id: &str,
        message_id_dedupe_key: &str,
    ) -> Result<Option<FeishuCallbackReceipt>> {
        let row = sqlx::query(
            r#"
            SELECT receipt_id, adapter_id, event_id_dedupe_key, message_id_dedupe_key,
                   event_id_summary, message_id_summary, payload_hash_summary, reason_code,
                   redaction_marker, observed_at
            FROM feishu_callback_receipts
            WHERE adapter_id = ?1 AND message_id_dedupe_key = ?2
            LIMIT 1
            "#,
        )
        .bind(adapter_id)
        .bind(message_id_dedupe_key)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_feishu_callback_receipt_row).transpose()
    }
}

#[async_trait]
impl ChannelWorkerLeasePort for SqliteRuntimeStateStore {
    async fn acquire_or_renew_channel_delivery_worker_lease(
        &self,
        request: ChannelWorkerLeaseAcquireRequest,
    ) -> Result<ChannelWorkerLeaseAcquireResult> {
        let expires_at = request.now + request.ttl;
        let now_s = format_timestamp(request.now)?;
        let expires_s = format_timestamp(expires_at)?;
        let mut tx = self.pool.begin().await?;
        let renewed = sqlx::query(
            r#"
            UPDATE channel_worker_leases
            SET heartbeat_at = ?3,
                expires_at = ?4
            WHERE lease_name = ?1 AND holder_id = ?2
            "#,
        )
        .bind(&request.lease_name)
        .bind(&request.holder_id)
        .bind(&now_s)
        .bind(&expires_s)
        .execute(&mut *tx)
        .await?;
        if renewed.rows_affected() == 1 {
            let record =
                load_worker_lease_for_holder(&mut tx, &request.lease_name, &request.holder_id)
                    .await?
                    .ok_or_else(|| anyhow!("renewed worker lease missing after update"))?;
            tx.commit().await?;
            return Ok(ChannelWorkerLeaseAcquireResult {
                acquired: true,
                record: Some(record),
                contention_state: "held_by_current_process".to_owned(),
                backoff_reason: None,
            });
        }

        let inserted = sqlx::query(
            r#"
            INSERT OR IGNORE INTO channel_worker_leases (
                lease_name, holder_id, acquired_at, heartbeat_at, expires_at,
                last_tick_started_at, last_tick_finished_at, last_tick_result_summary
            )
            VALUES (?1, ?2, ?3, ?3, ?4, NULL, NULL, NULL)
            "#,
        )
        .bind(&request.lease_name)
        .bind(&request.holder_id)
        .bind(&now_s)
        .bind(&expires_s)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 1 {
            let record =
                load_worker_lease_for_holder(&mut tx, &request.lease_name, &request.holder_id)
                    .await?
                    .ok_or_else(|| anyhow!("inserted worker lease missing after insert"))?;
            tx.commit().await?;
            return Ok(ChannelWorkerLeaseAcquireResult {
                acquired: true,
                record: Some(record),
                contention_state: "held_by_current_process".to_owned(),
                backoff_reason: None,
            });
        }

        let reacquired = sqlx::query(
            r#"
            UPDATE channel_worker_leases
            SET holder_id = ?2,
                acquired_at = ?3,
                heartbeat_at = ?3,
                expires_at = ?4
            WHERE lease_name = ?1 AND expires_at <= ?3
            "#,
        )
        .bind(&request.lease_name)
        .bind(&request.holder_id)
        .bind(&now_s)
        .bind(&expires_s)
        .execute(&mut *tx)
        .await?;
        if reacquired.rows_affected() == 1 {
            let record =
                load_worker_lease_for_holder(&mut tx, &request.lease_name, &request.holder_id)
                    .await?
                    .ok_or_else(|| anyhow!("reacquired worker lease missing after update"))?;
            tx.commit().await?;
            return Ok(ChannelWorkerLeaseAcquireResult {
                acquired: true,
                record: Some(record),
                contention_state: "stale_reacquired".to_owned(),
                backoff_reason: None,
            });
        }

        let existing = load_worker_lease(&mut tx, &request.lease_name).await?;
        tx.commit().await?;
        Ok(ChannelWorkerLeaseAcquireResult {
            acquired: false,
            record: existing,
            contention_state: "held_by_other_process".to_owned(),
            backoff_reason: Some("lease_held_by_other_process".to_owned()),
        })
    }

    async fn release_channel_delivery_worker_lease(
        &self,
        lease_name: &str,
        holder_id: &str,
        _now: OffsetDateTime,
    ) -> Result<()> {
        sqlx::query("DELETE FROM channel_worker_leases WHERE lease_name = ?1 AND holder_id = ?2")
            .bind(lease_name)
            .bind(holder_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn record_channel_delivery_worker_tick(
        &self,
        request: ChannelWorkerLeaseTickRecordRequest,
    ) -> Result<Option<ChannelDeliveryWorkerLeaseRecord>> {
        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            r#"
            UPDATE channel_worker_leases
            SET last_tick_started_at = ?3,
                last_tick_finished_at = ?4,
                last_tick_result_summary = ?5
            WHERE lease_name = ?1 AND holder_id = ?2
            "#,
        )
        .bind(&request.lease_name)
        .bind(&request.holder_id)
        .bind(format_timestamp(request.started_at)?)
        .bind(format_timestamp(request.finished_at)?)
        .bind(&request.result_summary)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 0 {
            tx.commit().await?;
            return Ok(None);
        }
        let record =
            load_worker_lease_for_holder(&mut tx, &request.lease_name, &request.holder_id).await?;
        tx.commit().await?;
        Ok(record)
    }

    async fn get_channel_delivery_worker_lease(
        &self,
        lease_name: &str,
    ) -> Result<Option<ChannelDeliveryWorkerLeaseRecord>> {
        let row = sqlx::query(
            r#"
            SELECT lease_name, holder_id, acquired_at, heartbeat_at, expires_at,
                   last_tick_started_at, last_tick_finished_at, last_tick_result_summary
            FROM channel_worker_leases
            WHERE lease_name = ?1
            "#,
        )
        .bind(lease_name)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_worker_lease_row).transpose()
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
        pairing_policy: ChannelPairingPolicy {
            enabled: row.get::<bool, _>("pairing_enabled"),
            ttl_seconds: row.get::<i64, _>("pairing_ttl_seconds") as u32,
            max_attempts: row.get::<i64, _>("pairing_max_attempts") as u32,
            code_derivation_key_ref: row.get("pairing_key_ref"),
        },
        im_controls_enabled: row.get("im_controls_enabled"),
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
        channel_trace_id: optional_channel_trace_id(&row)?,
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
        channel_trace_id: optional_channel_trace_id(&row)?,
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
        decision_kind: match row.get::<Option<&str>, _>("decision_kind_detail") {
            Some(value) => parse_binding_decision_kind(value)?,
            None => parse_binding_decision_kind(row.get::<&str, _>("decision_kind"))?,
        },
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
        channel_trace_id: optional_channel_trace_id(&row)?,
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
        command_kind: row.get("command_kind"),
        command_outcome: row.get("command_outcome"),
    })
}

fn map_delivery_attempt_row(row: sqlx::sqlite::SqliteRow) -> Result<DeliveryAttempt> {
    Ok(DeliveryAttempt {
        delivery_attempt_id: DeliveryAttemptId(Uuid::parse_str(
            row.get::<&str, _>("delivery_attempt_id"),
        )?),
        channel_trace_id: optional_channel_trace_id(&row)?,
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        state: parse_delivery_state(row.get::<&str, _>("state"))?,
        details: row.get("details"),
        retry_count: row.get::<i64, _>("retry_count") as u32,
        max_attempts: row.get::<i64, _>("max_attempts") as u32,
        next_attempt_at: parse_optional_timestamp(row.get::<Option<&str>, _>("next_attempt_at"))?,
        last_error: row.get("last_error"),
        terminal_reason: row.get("terminal_reason"),
        adapter_payload_hash: row.get("adapter_payload_hash"),
        provider_message_id_summary: row.get("provider_message_id_summary"),
        governance_decision: row.get("governance_decision"),
        governance_reason_code: row.get("governance_reason_code"),
        next_eligible_at: parse_optional_timestamp(row.get("next_eligible_at"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_task_delivery_link_row(row: sqlx::sqlite::SqliteRow) -> Result<ChannelTaskDeliveryLink> {
    Ok(ChannelTaskDeliveryLink {
        task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::parse_str(
            row.get::<&str, _>("task_delivery_link_id"),
        )?),
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        delivery_purpose: row.get("delivery_purpose"),
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        delivery_attempt_id: DeliveryAttemptId(Uuid::parse_str(
            row.get::<&str, _>("delivery_attempt_id"),
        )?),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

async fn load_worker_lease(
    executor: &mut sqlx::SqliteConnection,
    lease_name: &str,
) -> Result<Option<ChannelDeliveryWorkerLeaseRecord>> {
    let row = sqlx::query(
        r#"
        SELECT lease_name, holder_id, acquired_at, heartbeat_at, expires_at,
               last_tick_started_at, last_tick_finished_at, last_tick_result_summary
        FROM channel_worker_leases
        WHERE lease_name = ?1
        "#,
    )
    .bind(lease_name)
    .fetch_optional(&mut *executor)
    .await?;
    row.map(map_worker_lease_row).transpose()
}

async fn load_worker_lease_for_holder(
    executor: &mut sqlx::SqliteConnection,
    lease_name: &str,
    holder_id: &str,
) -> Result<Option<ChannelDeliveryWorkerLeaseRecord>> {
    let row = sqlx::query(
        r#"
        SELECT lease_name, holder_id, acquired_at, heartbeat_at, expires_at,
               last_tick_started_at, last_tick_finished_at, last_tick_result_summary
        FROM channel_worker_leases
        WHERE lease_name = ?1 AND holder_id = ?2
        "#,
    )
    .bind(lease_name)
    .bind(holder_id)
    .fetch_optional(&mut *executor)
    .await?;
    row.map(map_worker_lease_row).transpose()
}

fn map_worker_lease_row(row: sqlx::sqlite::SqliteRow) -> Result<ChannelDeliveryWorkerLeaseRecord> {
    let record = ChannelDeliveryWorkerLeaseRecord {
        lease_name: row.try_get("lease_name")?,
        holder_id: row.try_get("holder_id")?,
        acquired_at: parse_timestamp(row.try_get::<String, _>("acquired_at")?.as_str())?,
        heartbeat_at: parse_timestamp(row.try_get::<String, _>("heartbeat_at")?.as_str())?,
        expires_at: parse_timestamp(row.try_get::<String, _>("expires_at")?.as_str())?,
        last_tick_started_at: parse_optional_timestamp(
            row.try_get::<Option<String>, _>("last_tick_started_at")?
                .as_deref(),
        )?,
        last_tick_finished_at: parse_optional_timestamp(
            row.try_get::<Option<String>, _>("last_tick_finished_at")?
                .as_deref(),
        )?,
        last_tick_result_summary: row.try_get("last_tick_result_summary")?,
    };
    record.validate()?;
    Ok(record)
}

fn map_egress_event_row(row: sqlx::sqlite::SqliteRow) -> Result<EgressEvent> {
    Ok(EgressEvent {
        egress_event_id: EgressEventId(Uuid::parse_str(row.get::<&str, _>("egress_event_id"))?),
        channel_trace_id: optional_channel_trace_id(&row)?,
        channel_id: ChannelId(Uuid::parse_str(row.get::<&str, _>("channel_id"))?),
        thread_binding_id: ChannelThreadBindingId(Uuid::parse_str(
            row.get::<&str, _>("thread_binding_id"),
        )?),
        kind: parse_egress_kind(row.get::<&str, _>("kind"))?,
        delivery_purpose: parse_delivery_purpose(row.get::<&str, _>("delivery_purpose"))?,
        delivery_reference_id: row.get("delivery_reference_id"),
        source_evidence: row
            .get::<Option<String>, _>("source_workspace_id")
            .map(|workspace_id| ChannelDeliverySourceEvidence {
                workspace_id,
                source_reference_id: row.get("source_reference_id"),
                scheduler_allowed: row
                    .get::<Option<i64>, _>("scheduler_allowed")
                    .is_some_and(|value| value != 0),
                autonomy_allowed: row
                    .get::<Option<i64>, _>("autonomy_allowed")
                    .is_some_and(|value| value != 0),
                delegation_allowed: row
                    .get::<Option<i64>, _>("delegation_allowed")
                    .is_some_and(|value| value != 0),
            }),
        body_text: row.get("body_text"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

fn optional_channel_trace_id(row: &sqlx::sqlite::SqliteRow) -> Result<Option<ChannelTraceId>> {
    row.get::<Option<String>, _>("channel_trace_id")
        .map(|value| Uuid::parse_str(&value).map(ChannelTraceId))
        .transpose()
        .map_err(Into::into)
}

fn map_feishu_channel_config_row(row: sqlx::sqlite::SqliteRow) -> Result<FeishuChannelConfig> {
    Ok(FeishuChannelConfig {
        app_id: row.get("app_id"),
        tenant_key: row.get("tenant_key"),
        config_id: FeishuChannelConfigId(Uuid::parse_str(row.get::<&str, _>("config_id"))?),
        adapter_id: row.get("adapter_id"),
        tenant_key_summary: row.get("tenant_key_summary"),
        app_id_summary: row.get("app_id_summary"),
        app_secret_ref: row.get("app_secret_ref"),
        verification_token_ref: row.get("verification_token_ref"),
        encrypt_key_ref: row.get("encrypt_key_ref"),
        encrypted_callback_enabled: row.get("encrypted_callback_enabled"),
        bot_user_id_summary: row.get("bot_user_id_summary"),
        base_url_host_summary: row.get("base_url_host_summary"),
        callback_public_url_summary: row.get("callback_public_url_summary"),
        event_mode: parse_feishu_event_mode(row.get::<&str, _>("event_mode"))?,
        enabled_event_types: serde_json::from_str(row.get::<&str, _>("enabled_event_types_json"))?,
        allowed_chat_types: serde_json::from_str(row.get::<&str, _>("allowed_chat_types_json"))?,
        outbound_text_enabled: row.get("outbound_text_enabled"),
        network_egress_policy_ref: row.get("network_egress_policy_ref"),
        trust_policy_ref: row.get("trust_policy_ref"),
        readiness_state: parse_feishu_readiness_state(row.get::<&str, _>("readiness_state"))?,
        reason_code: parse_feishu_reason_code(row.get::<&str, _>("reason_code"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_feishu_channel_check_evidence_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<FeishuChannelCheckEvidence> {
    Ok(FeishuChannelCheckEvidence {
        evidence_id: row.get("evidence_id"),
        adapter_id: row.get("adapter_id"),
        state: parse_feishu_readiness_state(row.get::<&str, _>("state"))?,
        reason_code: parse_feishu_reason_code(row.get::<&str, _>("reason_code"))?,
        transport: row.get("transport"),
        endpoint_host_summary: row.get("endpoint_host_summary"),
        credential_ref_summary: serde_json::from_str(
            row.get::<&str, _>("credential_ref_summary_json"),
        )?,
        trust_posture: row.get("trust_posture"),
        network_egress_posture: row.get("network_egress_posture"),
        redaction_marker: row.get("redaction_marker"),
        message: row.get("message"),
        checked_at: parse_timestamp(row.get::<&str, _>("checked_at"))?,
    })
}

fn map_feishu_callback_evidence_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<FeishuCallbackEvidence> {
    Ok(FeishuCallbackEvidence {
        evidence_id: row.get("evidence_id"),
        adapter_id: row.get("adapter_id"),
        state: parse_feishu_readiness_state(row.get::<&str, _>("state"))?,
        reason_code: parse_feishu_reason_code(row.get::<&str, _>("reason_code"))?,
        event_id_summary: row.get("event_id_summary"),
        payload_hash_summary: row.get("payload_hash_summary"),
        redaction_marker: row.get("redaction_marker"),
        message: row.get("message"),
        observed_at: parse_timestamp(row.get::<&str, _>("observed_at"))?,
    })
}

fn map_feishu_callback_receipt_row(row: sqlx::sqlite::SqliteRow) -> Result<FeishuCallbackReceipt> {
    Ok(FeishuCallbackReceipt {
        receipt_id: FeishuCallbackReceiptId(Uuid::parse_str(row.get::<&str, _>("receipt_id"))?),
        adapter_id: row.get("adapter_id"),
        event_id_dedupe_key: row.get("event_id_dedupe_key"),
        message_id_dedupe_key: row.get("message_id_dedupe_key"),
        event_id_summary: row.get("event_id_summary"),
        message_id_summary: row.get("message_id_summary"),
        payload_hash_summary: row.get("payload_hash_summary"),
        reason_code: parse_feishu_reason_code(row.get::<&str, _>("reason_code"))?,
        redaction_marker: row.get("redaction_marker"),
        observed_at: parse_timestamp(row.get::<&str, _>("observed_at"))?,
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

fn binding_decision_storage_values(
    kind: &ChannelBindingDecisionKind,
) -> (&'static str, Option<&'static str>) {
    match kind {
        ChannelBindingDecisionKind::PairingApproved => ("APPROVED", Some("PAIRING_APPROVED")),
        ChannelBindingDecisionKind::PairingRejected => ("REJECTED", Some("PAIRING_REJECTED")),
        ChannelBindingDecisionKind::PairingExpired => ("OBSERVED", Some("PAIRING_EXPIRED")),
        ChannelBindingDecisionKind::PairingLocked => ("REJECTED", Some("PAIRING_LOCKED")),
        _ => (kind.as_str(), None),
    }
}

fn parse_binding_decision_kind(value: &str) -> Result<ChannelBindingDecisionKind> {
    match value {
        "OBSERVED" => Ok(ChannelBindingDecisionKind::Observed),
        "APPROVED" => Ok(ChannelBindingDecisionKind::Approved),
        "REJECTED" => Ok(ChannelBindingDecisionKind::Rejected),
        "RESET" => Ok(ChannelBindingDecisionKind::Reset),
        "REBOUND" => Ok(ChannelBindingDecisionKind::Rebound),
        "PAIRING_APPROVED" => Ok(ChannelBindingDecisionKind::PairingApproved),
        "PAIRING_REJECTED" => Ok(ChannelBindingDecisionKind::PairingRejected),
        "PAIRING_EXPIRED" => Ok(ChannelBindingDecisionKind::PairingExpired),
        "PAIRING_LOCKED" => Ok(ChannelBindingDecisionKind::PairingLocked),
        _ => Err(anyhow!("unknown channel binding decision kind: {value}")),
    }
}

fn parse_ingress_kind(value: &str) -> Result<IngressEventKind> {
    match value {
        "MESSAGE_RECEIVED" => Ok(IngressEventKind::MessageReceived),
        _ => Err(anyhow!("unknown channel ingress event kind: {value}")),
    }
}

fn parse_delivery_purpose(value: &str) -> Result<ChannelDeliveryPurpose> {
    match value {
        "task_completion_reply" => Ok(ChannelDeliveryPurpose::TaskCompletionReply),
        "pairing_challenge" => Ok(ChannelDeliveryPurpose::PairingChallenge),
        "pairing_result" => Ok(ChannelDeliveryPurpose::PairingResult),
        "control_result" => Ok(ChannelDeliveryPurpose::ControlResult),
        "scheduled" => Ok(ChannelDeliveryPurpose::Scheduled),
        "delegated" => Ok(ChannelDeliveryPurpose::Delegated),
        _ => Err(anyhow!("unknown channel delivery purpose: {value}")),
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

fn parse_feishu_event_mode(value: &str) -> Result<FeishuCallbackEventMode> {
    match value {
        "callback_http" => Ok(FeishuCallbackEventMode::CallbackHttp),
        _ => Err(anyhow!("unknown feishu event mode: {value}")),
    }
}

fn parse_feishu_readiness_state(value: &str) -> Result<FeishuChannelReadinessState> {
    match value {
        "ready" => Ok(FeishuChannelReadinessState::Ready),
        "warning" => Ok(FeishuChannelReadinessState::Warning),
        "blocked" => Ok(FeishuChannelReadinessState::Blocked),
        _ => Err(anyhow!("unknown feishu readiness state: {value}")),
    }
}

fn parse_feishu_reason_code(value: &str) -> Result<FeishuChannelReasonCode> {
    match value {
        "channel.feishu.config.ready" => Ok(FeishuChannelReasonCode::ConfigReady),
        "channel.feishu.config.missing" => Ok(FeishuChannelReasonCode::ConfigMissing),
        "channel.feishu.credential.missing" => Ok(FeishuChannelReasonCode::CredentialMissing),
        "channel.feishu.callback.invalid" => Ok(FeishuChannelReasonCode::CallbackInvalid),
        "channel.feishu.callback.signature_rejected" => {
            Ok(FeishuChannelReasonCode::CallbackSignatureRejected)
        }
        "channel.feishu.callback.decrypt_failed" => {
            Ok(FeishuChannelReasonCode::CallbackDecryptFailed)
        }
        "channel.feishu.event.duplicate" => Ok(FeishuChannelReasonCode::EventDuplicate),
        "channel.feishu.binding.review_needed" => Ok(FeishuChannelReasonCode::BindingReviewNeeded),
        "channel.feishu.delivery.ready" => Ok(FeishuChannelReasonCode::DeliveryReady),
        "channel.feishu.delivery.rate_limited" => Ok(FeishuChannelReasonCode::DeliveryRateLimited),
        "channel.feishu.delivery.auth_rejected" => {
            Ok(FeishuChannelReasonCode::DeliveryAuthRejected)
        }
        "channel.feishu.delivery.permission_missing" => {
            Ok(FeishuChannelReasonCode::DeliveryPermissionMissing)
        }
        "channel.feishu.delivery.timeout" => Ok(FeishuChannelReasonCode::DeliveryTimeout),
        "channel.feishu.delivery.schema_mismatch" => {
            Ok(FeishuChannelReasonCode::DeliverySchemaMismatch)
        }
        "channel.feishu.delivery.http_failed" => Ok(FeishuChannelReasonCode::DeliveryHttpFailed),
        "channel.feishu.delivery.network_egress_denied" => {
            Ok(FeishuChannelReasonCode::DeliveryNetworkEgressDenied)
        }
        "channel.feishu.delivery.binding_unapproved" => {
            Ok(FeishuChannelReasonCode::DeliveryBindingUnapproved)
        }
        "channel.feishu.delivery.config_missing" => {
            Ok(FeishuChannelReasonCode::DeliveryConfigMissing)
        }
        _ => Err(anyhow!("unknown feishu reason code: {value}")),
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
