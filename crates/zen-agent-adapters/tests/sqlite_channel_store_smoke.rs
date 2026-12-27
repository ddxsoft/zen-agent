use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelCapability,
    ChannelDeliveryGovernanceDisposition, ChannelDeliveryGovernanceReason, ChannelDeliveryPurpose,
    ChannelDeliverySourceEvidence, ChannelId, ChannelIdentityBinding, ChannelIdentityBindingState,
    ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind, ChannelRiskClass,
    ChannelState, ChannelTaskDeliveryLink, ChannelTaskDeliveryLinkId, ChannelThreadBinding,
    ChannelThreadBindingId, ChannelThreadBindingState, ChannelTraceId, ChannelTraceRecord,
    DeliveryAttempt, DeliveryAttemptId, DeliveryAttemptState, EgressEvent, EgressEventId,
    FeishuCallbackEventMode, FeishuCallbackEvidence, FeishuCallbackReceipt,
    FeishuCallbackReceiptId, FeishuChannelCheckEvidence, FeishuChannelConfig,
    FeishuChannelConfigId, FeishuChannelReadinessState, FeishuChannelReasonCode, IngressEvent,
    SessionId, SessionLifecycleState, SessionRecord, TaskId,
    CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY, CHANNEL_DELIVERY_WORKER_LEASE_NAME,
};
use zen_agent_ports::{
    ChannelControlDeliveryEnqueueRequest, ChannelStorePort, ChannelTraceStorePort,
    ChannelWorkerLeaseAcquireRequest, ChannelWorkerLeasePort, ChannelWorkerLeaseTickRecordRequest,
    SessionStorePort,
};

#[tokio::test]
async fn sqlite_channel_store_persists_channel_bindings_events_and_delivery_across_reopen(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-store");
    let now = OffsetDateTime::now_utc();

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = first
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let channel = first
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.default",
            ChannelRiskClass::TeamCollaboration,
            vec![
                ChannelCapability::InboundText,
                ChannelCapability::OutboundText,
            ],
            now,
        ))
        .await?;
    let enabled = first
        .set_channel_enabled(&channel.channel_id, true)
        .await?
        .expect("channel should exist");
    assert_eq!(enabled.state, ChannelState::Enabled);

    let trace = first
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "msg-1".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;

    let identity = first
        .upsert_identity_binding(ChannelIdentityBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "feishu-user-1",
            "default",
            now,
        ))
        .await?;
    assert_eq!(identity.external_user_id, "feishu-user-1");

    let thread = first
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "thread-1",
            session.session_id.clone(),
            "default",
            now,
        ))
        .await?;

    let ingress = first
        .record_ingress_event(
            IngressEvent::received_text(
                Uuid::new_v4(),
                channel.channel_id.clone(),
                "msg-1",
                "thread-1",
                "feishu-user-1",
                "hello",
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone()),
        )
        .await?;
    assert_eq!(ingress.external_message_id, "msg-1");

    let egress = first
        .record_egress_event(
            EgressEvent::assistant_response(
                Uuid::new_v4(),
                channel.channel_id.clone(),
                thread.thread_binding_id.clone(),
                "reply",
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone()),
        )
        .await?;
    let attempt = first
        .enqueue_delivery_attempt(
            DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now)
                .with_channel_trace_id(trace.channel_trace_id.clone())
                .sent_with_provider_summary(
                    "sha256:payload",
                    Some("provider:***1234".to_owned()),
                    now,
                ),
        )
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .is_some());
    assert!(reopened
        .get_identity_binding(&channel.channel_id, "feishu-user-1")
        .await?
        .is_some());
    assert_eq!(
        reopened
            .get_thread_binding(&channel.channel_id, "thread-1")
            .await?
            .expect("thread binding")
            .session_id,
        session.session_id
    );
    let loaded_ingress = reopened
        .get_ingress_event_by_external_message_id(&channel.channel_id, "msg-1")
        .await?
        .expect("ingress event");
    assert_eq!(
        loaded_ingress.channel_trace_id,
        Some(trace.channel_trace_id.clone())
    );
    let loaded_egress = reopened
        .get_egress_event(&egress.egress_event_id)
        .await?
        .expect("egress event");
    assert_eq!(
        loaded_egress.channel_trace_id,
        Some(trace.channel_trace_id.clone())
    );
    let loaded_attempt = reopened
        .get_delivery_attempt(&attempt.delivery_attempt_id)
        .await?
        .expect("delivery attempt");
    assert_eq!(loaded_attempt.state, DeliveryAttemptState::Sent);
    assert_eq!(
        loaded_attempt.channel_trace_id,
        Some(trace.channel_trace_id)
    );
    assert_eq!(
        loaded_attempt.provider_message_id_summary.as_deref(),
        Some("provider:***1234")
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn feishu_config(adapter_id: &str, now: OffsetDateTime) -> FeishuChannelConfig {
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:default".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: Some("credential://channel/feishu/encrypt-key".to_owned()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust://egress/feishu".to_owned()),
        trust_policy_ref: Some("trust://source/feishu".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

fn feishu_callback_receipt(adapter_id: &str, now: OffsetDateTime) -> FeishuCallbackReceipt {
    FeishuCallbackReceipt {
        receipt_id: FeishuCallbackReceiptId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        event_id_dedupe_key:
            "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        message_id_dedupe_key:
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
        event_id_summary: "evt:***11111111".to_owned(),
        message_id_summary: "msg:***22222222".to_owned(),
        payload_hash_summary:
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_owned(),
        reason_code: FeishuChannelReasonCode::ConfigReady,
        redaction_marker: "redacted:feishu-callback:v1".to_owned(),
        observed_at: now,
    }
}

#[tokio::test]
async fn sqlite_channel_store_persists_feishu_channel_config() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-config");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let saved = store
        .upsert_feishu_channel_config(feishu_config("feishu.production", now))
        .await?;
    let loaded = store
        .get_feishu_channel_config_by_adapter_id("feishu.production")
        .await?
        .expect("feishu config should be persisted");

    assert_eq!(saved.config_id, loaded.config_id);
    assert_eq!(loaded.adapter_id, "feishu.production");
    assert_eq!(loaded.enabled_event_types, vec!["im.message.receive_v1"]);
    assert_eq!(loaded.allowed_chat_types, vec!["group"]);
    assert_eq!(loaded.reason_code.as_str(), "channel.feishu.config.ready");
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_updates_feishu_channel_config_by_adapter_id() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-config-update");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    store
        .upsert_feishu_channel_config(feishu_config("feishu.production", now))
        .await?;
    let mut updated = feishu_config("feishu.production", now + time::Duration::seconds(1));
    updated.config_id = FeishuChannelConfigId(Uuid::new_v4());
    updated.outbound_text_enabled = false;
    updated.allowed_chat_types = vec!["p2p".to_owned()];
    store.upsert_feishu_channel_config(updated.clone()).await?;

    let loaded = store
        .get_feishu_channel_config_by_adapter_id("feishu.production")
        .await?
        .expect("updated feishu config");
    assert_eq!(loaded.config_id, updated.config_id);
    assert!(!loaded.outbound_text_enabled);
    assert_eq!(loaded.allowed_chat_types, vec!["p2p"]);
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_preserves_existing_feishu_channels_without_config() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-channel-without-config");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.legacy",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::InboundText],
            now,
        ))
        .await?;

    assert!(store
        .get_channel_by_adapter_id("feishu.legacy")
        .await?
        .is_some());
    assert!(store
        .get_feishu_channel_config_by_adapter_id(&channel.adapter_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_returns_latest_feishu_check_evidence() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-check-evidence");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let old = FeishuChannelCheckEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        adapter_id: "feishu.production".to_owned(),
        transport: "http".to_owned(),
        state: FeishuChannelReadinessState::Blocked,
        reason_code: FeishuChannelReasonCode::CredentialMissing,
        endpoint_host_summary: "open.feishu.cn".to_owned(),
        credential_ref_summary: vec!["app secret ref:missing".to_owned()],
        trust_posture: "allowed".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        redaction_marker: "secret_redacted".to_owned(),
        message: Some("missing credential ref".to_owned()),
        checked_at: now,
    };
    let latest = FeishuChannelCheckEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        checked_at: now + time::Duration::seconds(1),
        state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        message: Some("ready".to_owned()),
        ..old.clone()
    };
    store.record_feishu_channel_check_evidence(old).await?;
    store
        .record_feishu_channel_check_evidence(latest.clone())
        .await?;

    let loaded = store
        .get_latest_feishu_channel_check_evidence("feishu.production")
        .await?
        .expect("latest feishu check evidence");
    assert_eq!(loaded.evidence_id, latest.evidence_id);
    assert_eq!(loaded.reason_code, FeishuChannelReasonCode::ConfigReady);
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_returns_latest_feishu_callback_evidence() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-callback-evidence");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let old = FeishuCallbackEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        adapter_id: "feishu.production".to_owned(),
        state: FeishuChannelReadinessState::Blocked,
        reason_code: FeishuChannelReasonCode::CallbackInvalid,
        event_id_summary: "evt_***old".to_owned(),
        payload_hash_summary: "sha256:old".to_owned(),
        redaction_marker: "secret_redacted".to_owned(),
        message: Some("invalid callback".to_owned()),
        observed_at: now,
    };
    let latest = FeishuCallbackEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        observed_at: now + time::Duration::seconds(1),
        reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
        payload_hash_summary: "sha256:new".to_owned(),
        ..old.clone()
    };
    store.record_feishu_callback_evidence(old).await?;
    store
        .record_feishu_callback_evidence(latest.clone())
        .await?;

    let loaded = store
        .get_latest_feishu_callback_evidence("feishu.production")
        .await?
        .expect("latest feishu callback evidence");
    assert_eq!(loaded.evidence_id, latest.evidence_id);
    assert_eq!(loaded.payload_hash_summary, "sha256:new");
    Ok(())
}

#[tokio::test]
async fn feishu_callback_receipt_persists_and_loads_by_event_dedupe_key() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-callback-receipt-event");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let receipt = store
        .record_feishu_callback_receipt(feishu_callback_receipt("feishu.production", now))
        .await?;

    let loaded = store
        .get_feishu_callback_receipt_by_event_dedupe_key(
            "feishu.production",
            &receipt.event_id_dedupe_key,
        )
        .await?
        .expect("receipt by event dedupe key");

    assert_eq!(loaded.receipt_id, receipt.receipt_id);
    assert_eq!(loaded.event_id_summary, "evt:***11111111");
    Ok(())
}

#[tokio::test]
async fn feishu_callback_receipt_persists_and_loads_by_message_dedupe_key() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-callback-receipt-message");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let receipt = store
        .record_feishu_callback_receipt(feishu_callback_receipt("feishu.production", now))
        .await?;

    let loaded = store
        .get_feishu_callback_receipt_by_message_dedupe_key(
            "feishu.production",
            &receipt.message_id_dedupe_key,
        )
        .await?
        .expect("receipt by message dedupe key");

    assert_eq!(loaded.receipt_id, receipt.receipt_id);
    assert_eq!(loaded.message_id_summary, "msg:***22222222");
    Ok(())
}

#[tokio::test]
async fn feishu_callback_receipt_unique_index_suppresses_duplicate_event() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-callback-receipt-duplicate");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first = feishu_callback_receipt("feishu.production", now);
    let mut duplicate = first.clone();
    duplicate.receipt_id = FeishuCallbackReceiptId(Uuid::new_v4());
    duplicate.message_id_dedupe_key =
        "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd".to_owned();

    store.record_feishu_callback_receipt(first).await?;
    assert!(store
        .record_feishu_callback_receipt(duplicate)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn feishu_callback_receipt_stores_hashes_and_summaries_only() -> Result<()> {
    let db_url = temp_sqlite_database_url("feishu-callback-receipt-redacted");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let receipt = store
        .record_feishu_callback_receipt(feishu_callback_receipt("feishu.production", now))
        .await?;

    let serialized = serde_json::to_string(&receipt)?;
    assert!(!serialized.contains("evt_fixture"));
    assert!(!serialized.contains("om_fixture"));
    assert!(!serialized.contains("verification_token"));
    assert!(serialized.contains("sha256:"));
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_persists_binding_decisions_and_ingress_diagnostics() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-review-store");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.review",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::InboundText],
            now,
        ))
        .await?;

    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "msg-review".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;

    let identity = store
        .upsert_identity_binding(ChannelIdentityBinding::unbound(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "user-review",
            "default",
            now,
        ))
        .await?;
    assert_eq!(identity.state, ChannelIdentityBindingState::Unbound);

    let decision = store
        .record_binding_decision(
            ChannelBindingDecision::approved(
                ChannelBindingDecisionId(Uuid::new_v4()),
                channel.channel_id.clone(),
                "user-review",
                "thread-review",
                Some(identity.identity_binding_id.clone()),
                None,
                "operator approved known teammate",
                "operator:test",
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone()),
        )
        .await?;

    let diagnostic = store
        .record_ingress_diagnostic(
            ChannelIngressDiagnostic::new(
                ChannelIngressDiagnosticId(Uuid::new_v4()),
                channel.channel_id.clone(),
                "msg-review",
                "thread-review",
                "user-review",
                "cursor-review",
                "hash-review",
                now,
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone())
            .with_binding_decision_id(decision.binding_decision_id.clone())
            .with_attachment_skipped_reason("unsupported attachment: application/octet-stream"),
        )
        .await?;

    assert_eq!(diagnostic.payload_hash, "hash-review");
    assert!(store
        .get_latest_ingress_diagnostic(&channel.channel_id, "msg-review")
        .await?
        .is_some());
    let decisions = store
        .list_binding_decisions(Some(&channel.channel_id), 10)
        .await?;
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].channel_trace_id,
        Some(trace.channel_trace_id.clone())
    );
    let diagnostics = store
        .list_ingress_diagnostics(Some(&channel.channel_id), 10)
        .await?;
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].channel_trace_id,
        Some(trace.channel_trace_id)
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_persists_im_controls_and_command_outcome() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-controls-audit");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.controls-audit",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::InboundText],
            now,
        ))
        .await?;
    assert!(!channel.im_controls_enabled);
    let enabled = store
        .update_channel_im_controls_enabled(&channel.channel_id, true)
        .await?
        .expect("updated channel");
    assert!(enabled.im_controls_enabled);

    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "controls-audit-message".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    let diagnostic = ChannelIngressDiagnostic::new(
        ChannelIngressDiagnosticId(Uuid::new_v4()),
        channel.channel_id.clone(),
        "controls-audit-message",
        "controls-audit-thread",
        "controls-audit-user",
        "controls-audit-cursor",
        "sha256:controls-audit",
        now,
        now,
    )
    .with_channel_trace_id(trace.channel_trace_id.clone())
    .with_command_outcome("status", "control.status.ready");
    store.record_ingress_diagnostic(diagnostic).await?;

    let round_trip = store
        .get_latest_ingress_diagnostic(&channel.channel_id, "controls-audit-message")
        .await?
        .expect("diagnostic");
    assert_eq!(round_trip.command_kind.as_deref(), Some("status"));
    assert_eq!(
        round_trip.command_outcome.as_deref(),
        Some("control.status.ready")
    );
    let projection = store
        .inspect_channel_trace(&trace.channel_trace_id)
        .await?
        .expect("trace projection");
    assert_eq!(
        projection.command_outcome.as_deref(),
        Some("control.status.ready")
    );
    assert_eq!(projection.pairing_outcome, None);

    let pairing_trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "controls-audit-pairing-message".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    store
        .record_ingress_diagnostic(
            ChannelIngressDiagnostic::new(
                ChannelIngressDiagnosticId(Uuid::new_v4()),
                channel.channel_id.clone(),
                "controls-audit-pairing-message",
                "controls-audit-thread",
                "controls-audit-user",
                "controls-audit-pairing-cursor",
                "sha256:controls-audit-pairing",
                now,
                now,
            )
            .with_channel_trace_id(pairing_trace.channel_trace_id.clone())
            .with_command_outcome("pairing_approve", "pairing.approved"),
        )
        .await?;
    let pairing_projection = store
        .inspect_channel_trace(&pairing_trace.channel_trace_id)
        .await?
        .expect("pairing trace projection");
    assert_eq!(
        pairing_projection.pairing_outcome.as_deref(),
        Some("pairing.approved")
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_returns_latest_delivery_for_thread() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-latest-thread-delivery");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.latest-thread-delivery",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;

    let first_session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let second_session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let first_thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "thread-latest-target",
            first_session.session_id,
            "default",
            now,
        ))
        .await?;
    let second_thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "thread-latest-other",
            second_session.session_id,
            "default",
            now,
        ))
        .await?;

    let target_egress = store
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            first_thread.thread_binding_id.clone(),
            "target reply",
            now,
        ))
        .await?;
    let target_attempt = store
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            target_egress.egress_event_id,
            now,
        ))
        .await?;
    let other_egress = store
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            channel.channel_id,
            second_thread.thread_binding_id,
            "newer other reply",
            now + time::Duration::seconds(1),
        ))
        .await?;
    store
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            other_egress.egress_event_id,
            now + time::Duration::seconds(1),
        ))
        .await?;

    let latest = store
        .get_latest_delivery_for_thread(&first_thread.thread_binding_id)
        .await?
        .expect("latest target-thread delivery");
    assert_eq!(
        latest.delivery_attempt.delivery_attempt_id,
        target_attempt.delivery_attempt_id
    );
    assert_eq!(
        latest.delivery_purpose,
        ChannelDeliveryPurpose::TaskCompletionReply
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_atomic_control_delivery_is_idempotent_and_rolls_back() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-atomic-control-delivery");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.atomic-control-delivery",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "thread-atomic-control",
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "atomic-control-message".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;

    let request = ChannelControlDeliveryEnqueueRequest {
        channel_trace_id: trace.channel_trace_id.clone(),
        channel_id: channel.channel_id.clone(),
        thread_binding_id: thread.thread_binding_id.clone(),
        body_text: "#zen status: binding=ACTIVE session=IDLE task=NONE".to_owned(),
        now,
    };
    let first = store.enqueue_control_delivery(request.clone()).await?;
    let replay = store.enqueue_control_delivery(request).await?;
    assert_eq!(
        first.egress_event.egress_event_id,
        replay.egress_event.egress_event_id
    );
    assert_eq!(
        first.delivery_attempt.delivery_attempt_id,
        replay.delivery_attempt.delivery_attempt_id
    );

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let egress_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM channel_egress_events WHERE delivery_purpose = 'control_result' AND delivery_reference_id = ?1",
    )
    .bind(trace.channel_trace_id.0.to_string())
    .fetch_one(&pool)
    .await?;
    let attempt_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM channel_delivery_attempts WHERE egress_event_id = ?1",
    )
    .bind(first.egress_event.egress_event_id.0.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(egress_count, 1);
    assert_eq!(attempt_count, 1);

    let failed_trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "atomic-control-failure".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;
    let trigger_sql = format!(
        "CREATE TRIGGER reject_control_attempt BEFORE INSERT ON channel_delivery_attempts WHEN NEW.channel_trace_id = '{}' BEGIN SELECT RAISE(ABORT, 'simulated control attempt failure'); END",
        failed_trace.channel_trace_id.0
    );
    sqlx::query(&trigger_sql).execute(&pool).await?;

    let failed = store
        .enqueue_control_delivery(ChannelControlDeliveryEnqueueRequest {
            channel_trace_id: failed_trace.channel_trace_id.clone(),
            channel_id: channel.channel_id,
            thread_binding_id: thread.thread_binding_id,
            body_text: "#zen delivery: purpose=NONE state=NONE retry=0 reason=none updated_at=none"
                .to_owned(),
            now,
        })
        .await;
    assert!(failed.is_err());
    let rolled_back_egress: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM channel_egress_events WHERE delivery_purpose = 'control_result' AND delivery_reference_id = ?1",
    )
    .bind(failed_trace.channel_trace_id.0.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(rolled_back_egress, 0);
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_atomic_control_delivery_rejects_invalid_thread_scope() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-control-delivery-scope");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let first_channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.control-scope-first",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let second_channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.control-scope-second",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            first_channel.channel_id.clone(),
            "thread-control-scope",
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let request = |channel_id: ChannelId, thread_binding_id: ChannelThreadBindingId| {
        ChannelControlDeliveryEnqueueRequest {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id,
            thread_binding_id,
            body_text: "#zen stop: session=INTERRUPTED".to_owned(),
            now,
        }
    };
    assert!(store
        .enqueue_control_delivery(request(
            first_channel.channel_id.clone(),
            ChannelThreadBindingId(Uuid::new_v4()),
        ))
        .await
        .is_err());
    assert!(store
        .enqueue_control_delivery(request(
            second_channel.channel_id,
            thread.thread_binding_id.clone(),
        ))
        .await
        .is_err());
    store
        .update_thread_binding_state(&thread.thread_binding_id, ChannelThreadBindingState::Closed)
        .await?;
    assert!(store
        .enqueue_control_delivery(request(first_channel.channel_id, thread.thread_binding_id,))
        .await
        .is_err());

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let egress_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM channel_egress_events WHERE delivery_purpose = 'control_result'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(egress_count, 0);
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_persists_delivery_retry_diagnostics() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-delivery-retry-store");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Email,
            "email.retry",
            ChannelRiskClass::AsyncPersonal,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "subject:retry",
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let egress = store
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            thread.thread_binding_id,
            "simulate:render-failure",
            now,
        ))
        .await?;
    let attempt = store
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id.clone(),
            now,
        ))
        .await?;

    let retry = attempt.retry_scheduled(
        "render failed: simulated adapter failure",
        now - time::Duration::seconds(1),
        now,
    );
    store.update_delivery_attempt(retry).await?;

    let due = store
        .list_due_delivery_attempts(now + time::Duration::seconds(1), 10)
        .await?;
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].state, DeliveryAttemptState::RetryScheduled);
    assert_eq!(due[0].retry_count, 1);
    assert!(due[0]
        .last_error
        .as_deref()
        .unwrap()
        .contains("render failed"));
    assert!(store
        .get_egress_event(&egress.egress_event_id)
        .await?
        .is_some());
    Ok(())
}

#[tokio::test]
async fn governance_audit_and_source_evidence_round_trip_without_sensitive_payloads() -> Result<()>
{
    let db_url = temp_sqlite_database_url("channel-governance-audit");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Email,
            "email.governance-audit",
            ChannelRiskClass::AsyncPersonal,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "subject:governance-audit",
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let mut proposed = EgressEvent::assistant_response(
        Uuid::new_v4(),
        channel.channel_id,
        thread.thread_binding_id,
        "scheduled output remains in the established body column",
        now,
    );
    proposed.delivery_purpose = ChannelDeliveryPurpose::Scheduled;
    proposed.delivery_reference_id = Some("schedule:nightly-summary".to_owned());
    proposed.source_evidence = Some(ChannelDeliverySourceEvidence {
        workspace_id: "default".to_owned(),
        source_reference_id: Some("schedule:nightly-summary".to_owned()),
        scheduler_allowed: true,
        autonomy_allowed: true,
        delegation_allowed: false,
    });
    let egress = store.record_egress_event(proposed.clone()).await?;
    assert_eq!(
        store.get_egress_event(&egress.egress_event_id).await?,
        Some(proposed)
    );

    let next = now + time::Duration::minutes(1);
    let mut allow = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now);
    allow.governance_decision = Some("ALLOW".to_owned());
    let retry = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now)
        .governance_deferred(
            ChannelDeliveryGovernanceDisposition::Retry,
            ChannelDeliveryGovernanceReason::RateLimited,
            next,
            now,
        );
    let paused = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now)
        .governance_deferred(
            ChannelDeliveryGovernanceDisposition::Paused,
            ChannelDeliveryGovernanceReason::OutboundDisabled,
            next,
            now,
        );
    let dead_letter = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id, now)
        .governance_rejected(ChannelDeliveryGovernanceReason::BindingNotActive, now);
    for expected in [allow, retry, paused, dead_letter] {
        let stored = store.enqueue_delivery_attempt(expected.clone()).await?;
        let loaded = store
            .get_delivery_attempt(&stored.delivery_attempt_id)
            .await?
            .expect("governance attempt");
        assert_eq!(loaded.governance_decision, expected.governance_decision);
        assert_eq!(
            loaded.governance_reason_code,
            expected.governance_reason_code
        );
        assert_eq!(loaded.next_eligible_at, expected.next_eligible_at);
    }

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let audit: String = sqlx::query_scalar(
        "SELECT COALESCE(group_concat(COALESCE(source_workspace_id, '') || COALESCE(source_reference_id, '') || COALESCE(scheduler_allowed, '') || COALESCE(autonomy_allowed, '') || COALESCE(delegation_allowed, '')), '') FROM channel_egress_events",
    )
    .fetch_one(&pool)
    .await?;
    for forbidden in [
        "prompt",
        "response",
        "provider-payload",
        "secret",
        "pairing-code",
        "effectiveness",
    ] {
        assert!(
            !audit.contains(forbidden),
            "source audit leaked {forbidden}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_persists_task_delivery_link() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-task-delivery-link");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let task_id = TaskId(Uuid::new_v4());
    let link = ChannelTaskDeliveryLink {
        task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
        task_id: task_id.clone(),
        delivery_purpose: CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY.to_owned(),
        egress_event_id: EgressEventId(Uuid::new_v4()),
        delivery_attempt_id: DeliveryAttemptId(Uuid::new_v4()),
        created_at: now,
    };

    let saved = store.record_task_delivery_link(link.clone()).await?;
    let loaded = store
        .get_task_delivery_link(&task_id, CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY)
        .await?
        .expect("task delivery link");

    assert_eq!(saved.task_delivery_link_id, loaded.task_delivery_link_id);
    assert_eq!(loaded.egress_event_id, link.egress_event_id);
    assert_eq!(loaded.delivery_attempt_id, link.delivery_attempt_id);
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_rejects_duplicate_task_delivery_purpose() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-task-delivery-link-duplicate");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let task_id = TaskId(Uuid::new_v4());

    let first = ChannelTaskDeliveryLink {
        task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
        task_id: task_id.clone(),
        delivery_purpose: CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY.to_owned(),
        egress_event_id: EgressEventId(Uuid::new_v4()),
        delivery_attempt_id: DeliveryAttemptId(Uuid::new_v4()),
        created_at: now,
    };
    let duplicate = ChannelTaskDeliveryLink {
        task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
        egress_event_id: EgressEventId(Uuid::new_v4()),
        delivery_attempt_id: DeliveryAttemptId(Uuid::new_v4()),
        ..first.clone()
    };

    store.record_task_delivery_link(first.clone()).await?;
    assert!(store.record_task_delivery_link(duplicate).await.is_err());

    let loaded = store
        .get_task_delivery_link(&task_id, CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY)
        .await?
        .expect("original link remains");
    assert_eq!(loaded.task_delivery_link_id, first.task_delivery_link_id);
    Ok(())
}

#[tokio::test]
async fn channel_worker_lease_acquire_renew_release() -> Result<()> {
    use time::Duration;

    let db_url = temp_sqlite_database_url("channel-worker-lease-acquire");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();

    let first = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-a".to_owned(),
            now,
            ttl: Duration::seconds(30),
        })
        .await?;
    assert!(first.acquired);
    assert_eq!(first.contention_state, "held_by_current_process");

    let blocked = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-b".to_owned(),
            now: now + Duration::seconds(5),
            ttl: Duration::seconds(30),
        })
        .await?;
    assert!(!blocked.acquired);
    assert_eq!(blocked.contention_state, "held_by_other_process");
    assert!(blocked
        .backoff_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("lease_held")));

    let renewed = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-a".to_owned(),
            now: now + Duration::seconds(10),
            ttl: Duration::seconds(30),
        })
        .await?;
    assert!(renewed.acquired);
    assert_eq!(
        renewed
            .record
            .as_ref()
            .map(|record| record.holder_id.as_str()),
        Some("worker-a")
    );
    assert_eq!(
        renewed.record.as_ref().map(|record| record.acquired_at),
        first.record.as_ref().map(|record| record.acquired_at)
    );

    let recorded = store
        .record_channel_delivery_worker_tick(ChannelWorkerLeaseTickRecordRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-a".to_owned(),
            started_at: now + Duration::seconds(11),
            finished_at: now + Duration::seconds(12),
            result_summary: "processed=2 sent=1 retry_scheduled=1 degraded=0 failed=0".to_owned(),
        })
        .await?
        .expect("tick record");
    assert_eq!(
        recorded.last_tick_result_summary.as_deref(),
        Some("processed=2 sent=1 retry_scheduled=1 degraded=0 failed=0")
    );

    let rejected_tick = store
        .record_channel_delivery_worker_tick(ChannelWorkerLeaseTickRecordRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-b".to_owned(),
            started_at: now + Duration::seconds(14),
            finished_at: now + Duration::seconds(15),
            result_summary: "processed=99 sent=99 retry_scheduled=0 degraded=0 failed=0".to_owned(),
        })
        .await?;
    assert!(rejected_tick.is_none());
    let after_rejected_tick = store
        .get_channel_delivery_worker_lease(CHANNEL_DELIVERY_WORKER_LEASE_NAME)
        .await?
        .expect("lease remains held by original worker");
    assert_eq!(after_rejected_tick.holder_id, "worker-a");
    assert_eq!(
        after_rejected_tick.last_tick_result_summary.as_deref(),
        Some("processed=2 sent=1 retry_scheduled=1 degraded=0 failed=0")
    );

    store
        .release_channel_delivery_worker_lease(
            CHANNEL_DELIVERY_WORKER_LEASE_NAME,
            "worker-a",
            now + Duration::seconds(16),
        )
        .await?;
    assert!(store
        .get_channel_delivery_worker_lease(CHANNEL_DELIVERY_WORKER_LEASE_NAME)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn stale_channel_worker_lease_can_be_reacquired() -> Result<()> {
    use time::Duration;

    let db_url = temp_sqlite_database_url("channel-worker-lease-stale");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();

    let first = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-a".to_owned(),
            now,
            ttl: Duration::seconds(5),
        })
        .await?;
    assert!(first.acquired);

    let reacquired = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-b".to_owned(),
            now: now + Duration::seconds(6),
            ttl: Duration::seconds(30),
        })
        .await?;
    assert!(reacquired.acquired);
    assert_eq!(reacquired.contention_state, "stale_reacquired");
    assert_eq!(
        reacquired
            .record
            .as_ref()
            .map(|record| record.holder_id.as_str()),
        Some("worker-b")
    );
    assert_eq!(
        reacquired.record.as_ref().map(|record| record.acquired_at),
        Some(now + Duration::seconds(6))
    );
    assert_ne!(
        reacquired.record.as_ref().map(|record| record.acquired_at),
        first.record.as_ref().map(|record| record.acquired_at)
    );
    Ok(())
}

#[tokio::test]
async fn channel_worker_lease_blocked_acquire_does_not_mutate_row() -> Result<()> {
    use time::Duration;

    let db_url = temp_sqlite_database_url("channel-worker-lease-blocked");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();

    let first = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-a".to_owned(),
            now,
            ttl: Duration::seconds(30),
        })
        .await?
        .record
        .expect("initial lease record");

    let blocked = store
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-b".to_owned(),
            now: now + Duration::seconds(5),
            ttl: Duration::seconds(30),
        })
        .await?;
    assert!(!blocked.acquired);

    let after_blocked = store
        .get_channel_delivery_worker_lease(CHANNEL_DELIVERY_WORKER_LEASE_NAME)
        .await?
        .expect("original lease record");
    assert_eq!(after_blocked.holder_id, "worker-a");
    assert_eq!(after_blocked.acquired_at, first.acquired_at);
    assert_eq!(after_blocked.heartbeat_at, first.heartbeat_at);
    assert_eq!(after_blocked.expires_at, first.expires_at);
    Ok(())
}

#[tokio::test]
async fn channel_worker_lease_concurrent_acquire_has_single_winner() -> Result<()> {
    use std::sync::Arc;
    use time::Duration;
    use tokio::sync::Barrier;

    let db_url = temp_sqlite_database_url("channel-worker-lease-concurrent");
    let setup = SqliteRuntimeStateStore::connect(&db_url).await?;
    let now = OffsetDateTime::now_utc();
    let race_now = now + Duration::seconds(2);

    for attempt in 0..20 {
        setup
            .release_channel_delivery_worker_lease(
                CHANNEL_DELIVERY_WORKER_LEASE_NAME,
                "worker-a",
                race_now,
            )
            .await?;
        setup
            .release_channel_delivery_worker_lease(
                CHANNEL_DELIVERY_WORKER_LEASE_NAME,
                "worker-b",
                race_now,
            )
            .await?;

        // Finish schema setup before racing lease acquisition. A connection
        // failure must not strand the other participants at the barrier.
        let first = SqliteRuntimeStateStore::connect(&db_url).await?;
        let second = SqliteRuntimeStateStore::connect(&db_url).await?;
        let barrier = Arc::new(Barrier::new(3));
        let mut tasks = Vec::new();
        for (holder, store) in [("worker-a", first), ("worker-b", second)] {
            let holder_id = holder.to_owned();
            let barrier = Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                store
                    .acquire_or_renew_channel_delivery_worker_lease(
                        ChannelWorkerLeaseAcquireRequest {
                            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
                            holder_id,
                            now: race_now,
                            ttl: Duration::seconds(30),
                        },
                    )
                    .await
            }));
        }

        barrier.wait().await;
        let mut results = Vec::new();
        for task in tasks {
            results.push(task.await??);
        }

        let winners = results.iter().filter(|result| result.acquired).count();
        assert_eq!(
            winners, 1,
            "attempt {attempt} should have exactly one winner"
        );
        assert!(results.iter().all(|result| {
            result.acquired || result.contention_state == "held_by_other_process"
        }));

        let stored = setup
            .get_channel_delivery_worker_lease(CHANNEL_DELIVERY_WORKER_LEASE_NAME)
            .await?
            .expect("winning lease stored");
        assert!(matches!(stored.holder_id.as_str(), "worker-a" | "worker-b"));
    }
    Ok(())
}
