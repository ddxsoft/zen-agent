use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecisionId, ChannelCapability, ChannelDeliveryGovernanceDisposition,
    ChannelDeliveryGovernancePolicy, ChannelDeliveryGovernanceReason, ChannelId,
    ChannelIdentityBinding, ChannelIdentityBindingState, ChannelIngressDiagnostic,
    ChannelIngressDiagnosticId, ChannelKind, ChannelRiskClass, ChannelState, ChannelThreadBinding,
    ChannelThreadBindingId, ChannelThreadBindingState, ChannelTraceId, DeliveryAttempt,
    DeliveryAttemptState, EgressEvent, EgressEventId, EgressEventKind, FeishuCallbackEventMode,
    FeishuCallbackHandlerDisposition, FeishuCallbackNormalizedTextEvent, FeishuCallbackReceipt,
    FeishuCallbackReceiptId, FeishuChannelCheckEvidence, FeishuChannelConfig,
    FeishuChannelConfigId, FeishuChannelReadinessState, FeishuChannelReasonCode, IngressEvent,
    IngressEventKind, SessionId,
};

#[test]
fn governance_policy_is_default_off_and_validates_enabled_limits() {
    let disabled = ChannelDeliveryGovernancePolicy::default();
    assert!(!disabled.enforcement_enabled);
    assert!(disabled.validate().is_ok());

    let enabled = ChannelDeliveryGovernancePolicy {
        enforcement_enabled: true,
        rate_window_seconds: 60,
        rate_max_messages: 10,
        rate_max_body_bytes: 64 * 1024,
        quota_window_seconds: 86_400,
        quota_max_messages: 1_000,
        quota_max_body_bytes: 10 * 1024 * 1024,
    };
    assert!(enabled.validate().is_ok());
    assert!(ChannelDeliveryGovernancePolicy {
        rate_max_messages: 0,
        ..enabled
    }
    .validate()
    .is_err());
}

#[test]
fn governance_attempt_dispositions_preserve_existing_storage_states() {
    let now = OffsetDateTime::now_utc();
    let egress_id = EgressEventId(Uuid::new_v4());
    let deferred = DeliveryAttempt::queued(Uuid::new_v4(), egress_id.clone(), now)
        .governance_deferred(
            ChannelDeliveryGovernanceDisposition::Retry,
            ChannelDeliveryGovernanceReason::RateLimited,
            now + Duration::minutes(1),
            now,
        );
    assert_eq!(deferred.state, DeliveryAttemptState::RetryScheduled);
    assert_eq!(deferred.governance_decision.as_deref(), Some("RETRY"));
    assert_eq!(
        deferred.governance_reason_code.as_deref(),
        Some("channel.delivery.rate_limited")
    );

    let rejected = DeliveryAttempt::queued(Uuid::new_v4(), egress_id, now)
        .governance_rejected(ChannelDeliveryGovernanceReason::BindingNotActive, now);
    assert_eq!(rejected.state, DeliveryAttemptState::Failed);
    assert_eq!(rejected.governance_decision.as_deref(), Some("DEAD_LETTER"));
}

#[test]
fn channel_domain_validates_ingress_identity_thread_and_delivery_contract() {
    let now = OffsetDateTime::now_utc();
    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Feishu,
        "feishu.default",
        ChannelRiskClass::TeamCollaboration,
        vec![
            ChannelCapability::InboundText,
            ChannelCapability::OutboundText,
        ],
        now,
    );

    assert_eq!(channel.state, ChannelState::Disabled);
    assert_eq!(channel.kind.as_str(), "FEISHU");
    assert!(channel.validate().is_ok());

    let identity = ChannelIdentityBinding::new(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        "feishu-user-1",
        "default",
        now,
    );
    assert_eq!(identity.state, ChannelIdentityBindingState::Active);
    assert!(identity.validate().is_ok());

    let thread = ChannelThreadBinding::new(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        "thread-1",
        SessionId(Uuid::new_v4()),
        "default",
        now,
    );
    assert_eq!(thread.state, ChannelThreadBindingState::Active);
    assert!(thread.validate().is_ok());

    let ingress = IngressEvent::received_text(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        "msg-1",
        "thread-1",
        "feishu-user-1",
        "hello from feishu",
        now,
    );
    assert_eq!(ingress.kind, IngressEventKind::MessageReceived);
    assert!(ingress.validate().is_ok());

    let egress = EgressEvent::assistant_response(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        thread.thread_binding_id.clone(),
        "reply body",
        now,
    );
    assert_eq!(egress.kind, EgressEventKind::AssistantResponse);
    assert!(egress.validate().is_ok());

    let attempt = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now);
    assert_eq!(attempt.state, DeliveryAttemptState::Queued);
    assert!(attempt.validate().is_ok());
}

#[test]
fn channel_binding_states_support_operator_review_and_rejection() {
    assert_eq!(ChannelIdentityBindingState::Unbound.as_str(), "UNBOUND");
    assert_eq!(
        ChannelIdentityBindingState::ReviewNeeded.as_str(),
        "REVIEW_NEEDED"
    );
    assert_eq!(ChannelIdentityBindingState::Active.as_str(), "ACTIVE");
    assert_eq!(ChannelIdentityBindingState::Rejected.as_str(), "REJECTED");
    assert_eq!(ChannelIdentityBindingState::Reset.as_str(), "RESET");

    assert_eq!(ChannelThreadBindingState::Unbound.as_str(), "UNBOUND");
    assert_eq!(
        ChannelThreadBindingState::ReviewNeeded.as_str(),
        "REVIEW_NEEDED"
    );
    assert_eq!(ChannelThreadBindingState::Active.as_str(), "ACTIVE");
    assert_eq!(ChannelThreadBindingState::Rejected.as_str(), "REJECTED");
    assert_eq!(ChannelThreadBindingState::Reset.as_str(), "RESET");
    assert_eq!(ChannelThreadBindingState::Closed.as_str(), "CLOSED");
}

#[test]
fn channel_ingress_diagnostics_validate_payload_and_binding_evidence() {
    let now = OffsetDateTime::now_utc();
    let channel_id = ChannelId(Uuid::new_v4());
    let decision_id = ChannelBindingDecisionId(Uuid::new_v4());
    let diagnostic = ChannelIngressDiagnostic::new(
        ChannelIngressDiagnosticId(Uuid::new_v4()),
        channel_id,
        "msg-1",
        "thread-1",
        "user-1",
        "cursor-42",
        "payload-hash-1",
        now,
        now,
    )
    .with_attachment_skipped_reason("unsupported attachment: image/png")
    .with_binding_decision_id(decision_id)
    .with_duplicate_reason("external_message_id already recorded");

    assert_eq!(
        diagnostic.duplicate_reason.as_deref(),
        Some("external_message_id already recorded")
    );
    assert_eq!(
        diagnostic.attachment_skipped_reason.as_deref(),
        Some("unsupported attachment: image/png")
    );
    assert!(diagnostic.validate().is_ok());
}

#[test]
fn delivery_attempt_states_cover_retry_and_degraded_lifecycle() {
    assert_eq!(DeliveryAttemptState::Queued.as_str(), "QUEUED");
    assert_eq!(DeliveryAttemptState::InProgress.as_str(), "IN_PROGRESS");
    assert_eq!(DeliveryAttemptState::Sent.as_str(), "SENT");
    assert_eq!(
        DeliveryAttemptState::RetryScheduled.as_str(),
        "RETRY_SCHEDULED"
    );
    assert_eq!(DeliveryAttemptState::Degraded.as_str(), "DEGRADED");
    assert_eq!(DeliveryAttemptState::Failed.as_str(), "FAILED");
    assert_eq!(DeliveryAttemptState::Canceled.as_str(), "CANCELED");
}

#[test]
fn delivery_attempt_records_retry_schedule_and_terminal_reason() {
    let now = OffsetDateTime::now_utc();
    let mut attempt = DeliveryAttempt::queued(Uuid::new_v4(), EgressEventId(Uuid::new_v4()), now);

    assert_eq!(attempt.retry_count, 0);
    assert_eq!(attempt.max_attempts, 3);
    assert!(attempt.next_attempt_at.is_none());

    attempt = attempt.retry_scheduled(
        "render failed: simulated adapter failure",
        now + time::Duration::minutes(1),
        now,
    );
    assert_eq!(attempt.state, DeliveryAttemptState::RetryScheduled);
    assert_eq!(attempt.retry_count, 1);
    assert!(attempt
        .last_error
        .as_deref()
        .unwrap()
        .contains("render failed"));
    assert!(attempt.validate().is_ok());

    attempt = attempt.degraded("retry exhausted after 3 attempts", now);
    assert_eq!(attempt.state, DeliveryAttemptState::Degraded);
    assert_eq!(
        attempt.terminal_reason.as_deref(),
        Some("retry exhausted after 3 attempts")
    );
    assert!(attempt.validate().is_ok());
}

#[test]
fn channel_prompt_evidence_payload_round_trips_source_metadata() {
    use zen_agent_domain::{ChannelPromptEvidenceRecordedPayload, RuntimeEventKind};

    assert_eq!(
        RuntimeEventKind::ChannelPromptEvidenceRecorded.as_str(),
        "ChannelPromptEvidenceRecorded"
    );

    let payload = ChannelPromptEvidenceRecordedPayload {
        task_id: "task-1".to_owned(),
        channel_trace_id: None,
        adapter_id: "email.default".to_owned(),
        channel_kind: "EMAIL".to_owned(),
        risk_class: "USER_EXTERNAL".to_owned(),
        external_message_id: "fixture-mail-1".to_owned(),
        external_thread_id: "subject:v0.5.2-pilot".to_owned(),
        external_user_id: "pilot@example.com".to_owned(),
        identity_binding_id: Some("identity-1".to_owned()),
        thread_binding_id: Some("thread-1".to_owned()),
        binding_state: "ACTIVE".to_owned(),
        attachment_skipped_reason: Some("unsupported attachment content_type".to_owned()),
        ingress_diagnostic_id: Some("diag-1".to_owned()),
        source_ingress_event_id: Some("ingress-1".to_owned()),
        delivery_target: Some("email.default:email:subject:v0.5.2-pilot".to_owned()),
    };

    let json = serde_json::to_string(&payload).unwrap();
    let decoded: ChannelPromptEvidenceRecordedPayload = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.adapter_id, "email.default");
    assert_eq!(decoded.external_thread_id, "subject:v0.5.2-pilot");
    assert_eq!(
        decoded.attachment_skipped_reason.as_deref(),
        Some("unsupported attachment content_type")
    );
    assert_eq!(
        decoded.delivery_target.as_deref(),
        Some("email.default:email:subject:v0.5.2-pilot")
    );
}

#[test]
fn channel_prompt_evidence_payload_decodes_without_delivery_target() {
    use zen_agent_domain::ChannelPromptEvidenceRecordedPayload;

    let json = serde_json::json!({
        "task_id": "task-1",
        "adapter_id": "email.default",
        "channel_kind": "EMAIL",
        "risk_class": "USER_EXTERNAL",
        "external_message_id": "fixture-mail-1",
        "external_thread_id": "subject:v0.5.2-pilot",
        "external_user_id": "pilot@example.com",
        "identity_binding_id": "identity-1",
        "thread_binding_id": "thread-1",
        "binding_state": "ACTIVE",
        "attachment_skipped_reason": "unsupported attachment content_type",
        "ingress_diagnostic_id": "diag-1",
        "source_ingress_event_id": "ingress-1"
    });

    let decoded: ChannelPromptEvidenceRecordedPayload =
        serde_json::from_value(json).expect("old channel evidence payload");
    assert!(decoded.delivery_target.is_none());
}

fn production_safe_feishu_config(now: OffsetDateTime) -> FeishuChannelConfig {
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: "feishu.production".to_owned(),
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
        allowed_chat_types: vec!["group".to_owned(), "p2p".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust://egress/feishu".to_owned()),
        trust_policy_ref: Some("trust://source/feishu".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

#[test]
fn feishu_channel_config_accepts_production_safe_refs_and_summaries() {
    let config = production_safe_feishu_config(OffsetDateTime::now_utc());

    assert!(config.validate().is_ok());
    assert_eq!(config.event_mode.as_str(), "callback_http");
    assert_eq!(config.readiness_state.as_str(), "ready");
    assert_eq!(config.reason_code.as_str(), "channel.feishu.config.ready");
}

#[test]
fn feishu_channel_config_rejects_missing_credential_refs() {
    let now = OffsetDateTime::now_utc();
    let mut missing_secret = production_safe_feishu_config(now);
    missing_secret.app_secret_ref = " ".to_owned();
    assert!(missing_secret.validate().is_err());

    let mut missing_token = production_safe_feishu_config(now);
    missing_token.verification_token_ref = String::new();
    assert!(missing_token.validate().is_err());
}

#[test]
fn feishu_channel_config_requires_encrypt_key_when_encrypted_callback_enabled() {
    let mut config = production_safe_feishu_config(OffsetDateTime::now_utc());
    config.encrypt_key_ref = None;

    assert!(config.validate().is_err());
}

#[test]
fn feishu_channel_reason_codes_are_stable() {
    let pairs = [
        (
            FeishuChannelReasonCode::ConfigReady,
            "channel.feishu.config.ready",
        ),
        (
            FeishuChannelReasonCode::ConfigMissing,
            "channel.feishu.config.missing",
        ),
        (
            FeishuChannelReasonCode::CredentialMissing,
            "channel.feishu.credential.missing",
        ),
        (
            FeishuChannelReasonCode::CallbackInvalid,
            "channel.feishu.callback.invalid",
        ),
        (
            FeishuChannelReasonCode::CallbackSignatureRejected,
            "channel.feishu.callback.signature_rejected",
        ),
        (
            FeishuChannelReasonCode::CallbackDecryptFailed,
            "channel.feishu.callback.decrypt_failed",
        ),
        (
            FeishuChannelReasonCode::EventDuplicate,
            "channel.feishu.event.duplicate",
        ),
        (
            FeishuChannelReasonCode::BindingReviewNeeded,
            "channel.feishu.binding.review_needed",
        ),
        (
            FeishuChannelReasonCode::DeliveryReady,
            "channel.feishu.delivery.ready",
        ),
        (
            FeishuChannelReasonCode::DeliveryRateLimited,
            "channel.feishu.delivery.rate_limited",
        ),
        (
            FeishuChannelReasonCode::DeliveryAuthRejected,
            "channel.feishu.delivery.auth_rejected",
        ),
        (
            FeishuChannelReasonCode::DeliveryTimeout,
            "channel.feishu.delivery.timeout",
        ),
        (
            FeishuChannelReasonCode::DeliverySchemaMismatch,
            "channel.feishu.delivery.schema_mismatch",
        ),
    ];

    for (code, expected) in pairs {
        assert_eq!(code.as_str(), expected);
    }
}

#[test]
fn feishu_m3_reason_codes_are_stable() {
    let pairs = [
        (
            FeishuChannelReasonCode::DeliveryReady,
            "channel.feishu.delivery.ready",
        ),
        (
            FeishuChannelReasonCode::DeliveryAuthRejected,
            "channel.feishu.delivery.auth_rejected",
        ),
        (
            FeishuChannelReasonCode::DeliveryPermissionMissing,
            "channel.feishu.delivery.permission_missing",
        ),
        (
            FeishuChannelReasonCode::DeliveryRateLimited,
            "channel.feishu.delivery.rate_limited",
        ),
        (
            FeishuChannelReasonCode::DeliveryTimeout,
            "channel.feishu.delivery.timeout",
        ),
        (
            FeishuChannelReasonCode::DeliverySchemaMismatch,
            "channel.feishu.delivery.schema_mismatch",
        ),
        (
            FeishuChannelReasonCode::DeliveryHttpFailed,
            "channel.feishu.delivery.http_failed",
        ),
        (
            FeishuChannelReasonCode::DeliveryNetworkEgressDenied,
            "channel.feishu.delivery.network_egress_denied",
        ),
        (
            FeishuChannelReasonCode::DeliveryBindingUnapproved,
            "channel.feishu.delivery.binding_unapproved",
        ),
        (
            FeishuChannelReasonCode::DeliveryConfigMissing,
            "channel.feishu.delivery.config_missing",
        ),
    ];

    for (code, expected) in pairs {
        assert_eq!(code.as_str(), expected);
    }
}

#[test]
fn feishu_transport_check_evidence_is_redaction_safe() {
    let now = OffsetDateTime::now_utc();
    let evidence = FeishuChannelCheckEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        adapter_id: "feishu.production".to_owned(),
        state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::DeliveryReady,
        transport: "http".to_owned(),
        endpoint_host_summary: "open.feishu.cn".to_owned(),
        credential_ref_summary: vec![
            "app secret ref:present".to_owned(),
            "tenant token ref:***".to_owned(),
        ],
        trust_posture: "allowed".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
        message: Some("transport check succeeded".to_owned()),
        checked_at: now,
    };

    assert!(evidence.validate().is_ok());

    let mut unsafe_message = evidence.clone();
    unsafe_message.message = Some("tenant_access_token=plain-secret".to_owned());
    assert!(unsafe_message.validate().is_err());

    let mut unsafe_ref = evidence;
    unsafe_ref.credential_ref_summary = vec!["app_secret=plain-secret".to_owned()];
    assert!(unsafe_ref.validate().is_err());
}

#[test]
fn feishu_delivery_terminal_reasons_use_stable_codes() {
    let now = OffsetDateTime::now_utc();
    for code in [
        FeishuChannelReasonCode::DeliveryAuthRejected,
        FeishuChannelReasonCode::DeliveryPermissionMissing,
        FeishuChannelReasonCode::DeliverySchemaMismatch,
        FeishuChannelReasonCode::DeliveryBindingUnapproved,
        FeishuChannelReasonCode::DeliveryConfigMissing,
    ] {
        let attempt = DeliveryAttempt::queued(Uuid::new_v4(), EgressEventId(Uuid::new_v4()), now)
            .degraded(code.as_str(), now);
        assert!(attempt.validate().is_ok());
        assert_eq!(attempt.terminal_reason.as_deref(), Some(code.as_str()));
    }
}

#[test]
fn feishu_delivery_sent_attempt_requires_payload_hash() {
    let now = OffsetDateTime::now_utc();
    let mut attempt = DeliveryAttempt::queued(Uuid::new_v4(), EgressEventId(Uuid::new_v4()), now);
    attempt.state = DeliveryAttemptState::Sent;

    assert!(attempt.validate().is_err());
    assert!(attempt.sent("sha256:abc", now).validate().is_ok());
}

#[test]
fn existing_feishu_channel_kind_rows_remain_valid() {
    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Feishu,
        "feishu.legacy",
        ChannelRiskClass::TeamCollaboration,
        vec![ChannelCapability::InboundText],
        OffsetDateTime::now_utc(),
    );

    assert!(channel.validate().is_ok());
    assert_eq!(channel.kind.as_str(), "FEISHU");
}

#[test]
fn external_thread_keys_are_canonical_and_redaction_safe() {
    use zen_agent_domain::{build_delivery_target, build_external_thread_key};

    let feishu = build_external_thread_key("feishu", " oc_fixture_chat ").unwrap();
    let email = build_external_thread_key("email", " subject:v0.11 ").unwrap();
    let gateway = build_external_thread_key("gateway.loopback", " thread-123 ").unwrap();

    assert_eq!(feishu, "feishu:oc_fixture_chat");
    assert_eq!(email, "email:subject:v0.11");
    assert_eq!(gateway, "gateway.loopback:thread-123");
    assert_eq!(
        build_delivery_target("feishu.default", &feishu).unwrap(),
        "feishu.default:feishu:oc_fixture_chat"
    );
    assert!(build_external_thread_key("feishu", "tenant_access_token=plain").is_err());
    assert!(build_delivery_target("app_secret=plain", &feishu).is_err());
}

#[test]
fn channel_delivery_source_and_purpose_strings_are_stable() {
    use zen_agent_domain::{
        ChannelDeliveryPurpose, ChannelDeliverySource,
        CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
    };

    assert_eq!(
        ChannelDeliveryPurpose::TaskCompletionReply.as_str(),
        "task_completion_reply"
    );
    assert_eq!(
        CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
        "task_completion_reply"
    );

    let source = ChannelDeliverySource::task_completion_reply("task-123");
    assert_eq!(source.delivery_purpose(), "task_completion_reply");
    assert_eq!(source.task_id.as_deref(), Some("task-123"));
    assert!(source.validate().is_ok());

    let unsafe_source = ChannelDeliverySource::task_completion_reply("app_secret=plain");
    assert!(unsafe_source.validate().is_err());
}

#[test]
fn channel_delivery_source_supports_stream_terminal_reasons() {
    use zen_agent_domain::{ChannelDeliveryPurpose, ChannelDeliverySource};

    let finalized = ChannelDeliverySource::stream_finalized_reply("task:***1234");
    assert_eq!(
        finalized.delivery_purpose(),
        ChannelDeliveryPurpose::TaskCompletionReply.as_str()
    );
    assert_eq!(finalized.reason_code.as_deref(), Some("stream_finalized"));
    finalized
        .validate()
        .expect("finalized source is redaction safe");

    let fallback =
        ChannelDeliverySource::stream_fallback_reply("task:***5678", "stream_finalize_failed");
    assert_eq!(
        fallback.reason_code.as_deref(),
        Some("stream_finalize_failed")
    );
    fallback
        .validate()
        .expect("fallback source is redaction safe");
}

#[test]
fn channel_task_delivery_link_validates_task_delivery_idempotency_contract() {
    use zen_agent_domain::{
        ChannelTaskDeliveryLink, ChannelTaskDeliveryLinkId, DeliveryAttemptId, EgressEventId,
        TaskId, CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
    };

    let now = OffsetDateTime::now_utc();
    let link = ChannelTaskDeliveryLink {
        task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
        task_id: TaskId(Uuid::new_v4()),
        delivery_purpose: CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY.to_owned(),
        egress_event_id: EgressEventId(Uuid::new_v4()),
        delivery_attempt_id: DeliveryAttemptId(Uuid::new_v4()),
        created_at: now,
    };

    assert!(link.validate().is_ok());

    let mut invalid = link;
    invalid.delivery_purpose = " ".to_owned();
    assert!(invalid.validate().is_err());
}

#[test]
fn channel_delivery_worker_lease_record_validates_redaction_safe_state() -> anyhow::Result<()> {
    use zen_agent_domain::{
        summarize_channel_delivery_tick_result, summarize_channel_delivery_worker_holder,
        ChannelDeliveryWorkerLeaseRecord, CHANNEL_DELIVERY_WORKER_LEASE_NAME,
    };

    let now = OffsetDateTime::now_utc();
    let holder_summary =
        summarize_channel_delivery_worker_holder("service-instance-aaaaaaaaaaaaaaaa")?;
    assert_eq!(holder_summary, "holder:***aaaa");

    let last_tick_result_summary = summarize_channel_delivery_tick_result(3, 1, 1, 1, 0)?;
    assert_eq!(
        last_tick_result_summary,
        "processed=3 sent=1 retry_scheduled=1 degraded=1 failed=0"
    );

    let record = ChannelDeliveryWorkerLeaseRecord {
        lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
        holder_id: "service-instance-aaaaaaaaaaaaaaaa".to_owned(),
        acquired_at: now,
        heartbeat_at: now,
        expires_at: now + time::Duration::seconds(30),
        last_tick_started_at: Some(now),
        last_tick_finished_at: Some(now + time::Duration::seconds(1)),
        last_tick_result_summary: Some(last_tick_result_summary),
    };

    record.validate()?;
    assert_eq!(record.holder_summary()?, "holder:***aaaa");
    Ok(())
}

#[test]
fn channel_delivery_worker_lease_rejects_secret_like_holder_and_result() {
    use zen_agent_domain::{ChannelDeliveryWorkerLeaseRecord, CHANNEL_DELIVERY_WORKER_LEASE_NAME};

    let now = OffsetDateTime::now_utc();
    let secret_holder = ChannelDeliveryWorkerLeaseRecord {
        lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
        holder_id: "tenant_access_token=secret".to_owned(),
        acquired_at: now,
        heartbeat_at: now,
        expires_at: now + time::Duration::seconds(30),
        last_tick_started_at: None,
        last_tick_finished_at: None,
        last_tick_result_summary: None,
    };
    assert!(secret_holder.validate().is_err());

    let secret_result = ChannelDeliveryWorkerLeaseRecord {
        holder_id: "service-instance-safe".to_owned(),
        last_tick_result_summary: Some("raw_response={}".to_owned()),
        ..secret_holder
    };
    assert!(secret_result.validate().is_err());

    let bearer_holder = ChannelDeliveryWorkerLeaseRecord {
        holder_id: "authorization: Bearer abc123".to_owned(),
        last_tick_result_summary: None,
        ..secret_result
    };
    assert!(bearer_holder.validate().is_err());

    let bearer_result = ChannelDeliveryWorkerLeaseRecord {
        holder_id: "service-instance-safe".to_owned(),
        last_tick_result_summary: Some("authorization: Bearer abc123".to_owned()),
        ..bearer_holder
    };
    assert!(bearer_result.validate().is_err());

    let api_key_holder = ChannelDeliveryWorkerLeaseRecord {
        holder_id: "sk-live-abcdefghijklmnopqrstuvwxyz123456".to_owned(),
        last_tick_result_summary: None,
        ..bearer_result
    };
    assert!(api_key_holder.validate().is_err());

    let token_like_holder = ChannelDeliveryWorkerLeaseRecord {
        holder_id: "abcdefghijklmnopqrstuvwxyz1234567890".to_owned(),
        ..api_key_holder
    };
    assert!(token_like_holder.validate().is_err());
}

#[test]
fn feishu_callback_receipt_rejects_raw_payload_and_secret_like_summaries() {
    let now = OffsetDateTime::now_utc();
    let receipt = FeishuCallbackReceipt {
        receipt_id: FeishuCallbackReceiptId(Uuid::new_v4()),
        adapter_id: "feishu.production".to_owned(),
        event_id_dedupe_key: "evt_raw_12345678901234567890123456789012".to_owned(),
        message_id_dedupe_key:
            "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
        event_id_summary: "{\"schema\":\"2.0\",\"header\":{\"token\":\"secret\"}}".to_owned(),
        message_id_summary: "verification_token=plain-secret".to_owned(),
        payload_hash_summary:
            "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_owned(),
        reason_code: FeishuChannelReasonCode::CallbackInvalid,
        redaction_marker: "redacted:feishu-callback:v1".to_owned(),
        observed_at: now,
    };

    assert!(receipt.validate().is_err());
}

#[test]
fn feishu_callback_outcome_reason_codes_are_stable() {
    assert_eq!(
        FeishuCallbackHandlerDisposition::Skipped {
            reason_code: FeishuChannelReasonCode::CallbackInvalid,
            message: "unsupported callback event".to_owned(),
        }
        .reason_code()
        .as_str(),
        "channel.feishu.callback.invalid"
    );
    assert_eq!(
        FeishuCallbackHandlerDisposition::Duplicate {
            event_id_summary: "evt:***a1b2".to_owned(),
            message_id_summary: "om:***c3d4".to_owned(),
        }
        .reason_code()
        .as_str(),
        "channel.feishu.event.duplicate"
    );
    assert_eq!(
        FeishuCallbackHandlerDisposition::Rejected {
            reason_code: FeishuChannelReasonCode::CallbackSignatureRejected,
            message: "signature rejected".to_owned(),
        }
        .reason_code()
        .as_str(),
        "channel.feishu.callback.signature_rejected"
    );
}

#[test]
fn feishu_callback_text_event_summary_is_redaction_safe() {
    let now = OffsetDateTime::now_utc();
    let event = FeishuCallbackNormalizedTextEvent {
        app_id: String::new(),
        tenant_key: String::new(),
        event_id_summary: "evt:***a1b2".to_owned(),
        message_id: "om_fixture_message".to_owned(),
        chat_id: "oc_fixture_chat".to_owned(),
        sender_id: "ou_fixture_sender".to_owned(),
        tenant_key_summary: "tenant:***prod".to_owned(),
        text: "please summarize the deployment notes".to_owned(),
        event_timestamp: now,
        payload_hash_summary:
            "sha256:dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd".to_owned(),
    };

    assert!(event.validate().is_ok());

    let mut unsafe_event = event;
    unsafe_event.tenant_key_summary = "tenant_access_token=secret".to_owned();
    assert!(unsafe_event.validate().is_err());
}

#[test]
fn channel_pairing_contract_validates_ttl_attempts_and_redacts_debug() {
    use zen_agent_domain::{
        ChannelId, ChannelPairingChallenge, ChannelPairingChallengeId, ChannelPairingState,
        ChannelTraceId,
    };
    let now = OffsetDateTime::now_utc();
    let challenge = ChannelPairingChallenge {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: ChannelId(Uuid::new_v4()),
        external_user_id: "user-1".to_owned(),
        external_thread_id: "thread-1".to_owned(),
        identity_binding_id: None,
        thread_binding_id: None,
        code_digest: "hmac-sha256:fixture-digest".to_owned(),
        code_derivation_key_ref: "credential.channel.pairing".to_owned(),
        state: ChannelPairingState::Pending,
        attempt_count: 0,
        max_attempts: 5,
        expires_at: now + time::Duration::minutes(10),
        created_at: now,
        consumed_at: None,
    };
    challenge.validate().unwrap();
    let debug = format!("{challenge:?}");
    assert!(!debug.contains("fixture-digest"));
    assert!(!debug.contains("credential.channel.pairing"));

    let mut invalid = challenge;
    invalid.max_attempts = 0;
    assert!(invalid.validate().is_err());
}

#[test]
fn channel_control_parser_is_trimmed_exact_and_pairing_code_is_redacted() {
    use zen_agent_domain::{parse_channel_control_intent, ChannelControlIntent};

    assert_eq!(
        parse_channel_control_intent("  #zen stop  "),
        Some(ChannelControlIntent::Stop)
    );
    assert_eq!(
        parse_channel_control_intent("#zen status"),
        Some(ChannelControlIntent::Status)
    );
    assert_eq!(
        parse_channel_control_intent("#zen delivery"),
        Some(ChannelControlIntent::Delivery)
    );

    let approve = parse_channel_control_intent("#zen pairing approve ABCD2345")
        .expect("valid pairing approve command");
    assert!(matches!(
        approve,
        ChannelControlIntent::PairingApprove { .. }
    ));
    assert!(!format!("{approve:?}").contains("ABCD2345"));

    assert_eq!(parse_channel_control_intent("#ZEN stop"), None);
    assert_eq!(parse_channel_control_intent("#zen stop now"), None);
    assert_eq!(
        parse_channel_control_intent("#zen pairing approve ABCD01IO"),
        None
    );
    assert_eq!(parse_channel_control_intent("hello #zen stop"), None);
}

#[test]
fn channel_im_controls_are_default_off_and_parser_remains_exact() {
    use zen_agent_domain::{parse_channel_control_intent, ChannelControlKind};

    let now = OffsetDateTime::now_utc();
    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Feishu,
        "feishu-primary",
        ChannelRiskClass::TeamCollaboration,
        vec![ChannelCapability::InboundText],
        now,
    );

    assert!(!channel.im_controls_enabled);
    assert_eq!(
        parse_channel_control_intent("  #zen status  ")
            .expect("status command")
            .kind(),
        ChannelControlKind::Status
    );
    for text in [
        "#ZEN status",
        "#zen status now",
        "hello #zen stop",
        "#zen pairing approve ABCD01IO",
    ] {
        assert!(parse_channel_control_intent(text).is_none(), "{text}");
    }
}

#[test]
fn channel_control_outcome_is_bounded_and_code_free() {
    use zen_agent_domain::{ChannelControlDisposition, ChannelControlKind, ChannelControlOutcome};

    let outcome = ChannelControlOutcome::new(
        ChannelControlKind::Status,
        ChannelControlDisposition::Succeeded,
        "control.status.ready",
        "#zen status: binding=ACTIVE session=IDLE task=COMPLETED",
    )
    .expect("redacted status outcome");
    assert_eq!(outcome.reason_code, "control.status.ready");
    assert!(ChannelControlOutcome::new(
        ChannelControlKind::PairingApprove,
        ChannelControlDisposition::Denied,
        "pairing.invalid",
        "ABCD2345",
    )
    .is_err());
    assert!(ChannelControlOutcome::new(
        ChannelControlKind::Status,
        ChannelControlDisposition::Succeeded,
        "control.status.ready",
        "x".repeat(513),
    )
    .is_err());
}

#[test]
fn control_egress_requires_trace_reference_and_control_purpose() {
    use zen_agent_domain::ChannelDeliveryPurpose;

    let trace_id = ChannelTraceId(Uuid::new_v4());
    let trace_reference = trace_id.0.to_string();
    let event = EgressEvent::control_result(
        Uuid::new_v4(),
        trace_id,
        ChannelId(Uuid::new_v4()),
        ChannelThreadBindingId(Uuid::new_v4()),
        "#zen stop: session=INTERRUPTED",
        OffsetDateTime::now_utc(),
    );
    assert_eq!(
        event.delivery_purpose,
        ChannelDeliveryPurpose::ControlResult
    );
    assert_eq!(
        event.delivery_reference_id.as_deref(),
        Some(trace_reference.as_str())
    );
    event.validate().expect("valid control result egress");
}

#[test]
fn channel_delivery_purpose_codes_include_control_pairing_and_automation() {
    use zen_agent_domain::ChannelDeliveryPurpose;
    assert_eq!(
        ChannelDeliveryPurpose::TaskCompletionReply.as_str(),
        "task_completion_reply"
    );
    assert_eq!(
        ChannelDeliveryPurpose::PairingChallenge.as_str(),
        "pairing_challenge"
    );
    assert_eq!(
        ChannelDeliveryPurpose::PairingResult.as_str(),
        "pairing_result"
    );
    assert_eq!(
        ChannelDeliveryPurpose::ControlResult.as_str(),
        "control_result"
    );
    assert_eq!(ChannelDeliveryPurpose::Scheduled.as_str(), "scheduled");
    assert_eq!(ChannelDeliveryPurpose::Delegated.as_str(), "delegated");
}

#[test]
fn channel_governance_is_pure_ordered_and_purpose_aware() {
    use zen_agent_domain::{
        evaluate_channel_delivery_governance, ChannelDeliveryGovernanceDecision,
        ChannelDeliveryGovernanceInput, ChannelDeliveryGovernanceReason,
        ChannelDeliveryLimitEvidence, ChannelDeliveryPurpose, ChannelThreadBindingState,
    };
    let now = OffsetDateTime::now_utc();
    let allowed_input = || ChannelDeliveryGovernanceInput {
        channel_exists: true,
        channel_enabled: true,
        outbound_capability: true,
        binding_state: ChannelThreadBindingState::Active,
        delivery_purpose: ChannelDeliveryPurpose::TaskCompletionReply,
        pairing_context_valid: false,
        outbound_enabled: true,
        credential_ready: true,
        network_egress_allowed: true,
        rate: ChannelDeliveryLimitEvidence::allowed(),
        quota: ChannelDeliveryLimitEvidence::allowed(),
        scheduler_allowed: true,
        autonomy_allowed: true,
        delegation_allowed: true,
    };
    let mut input = allowed_input();
    assert_eq!(
        evaluate_channel_delivery_governance(&input),
        ChannelDeliveryGovernanceDecision::Allow
    );

    input.channel_enabled = false;
    input.rate = ChannelDeliveryLimitEvidence::blocked(now + time::Duration::minutes(1));
    assert_eq!(
        evaluate_channel_delivery_governance(&input),
        ChannelDeliveryGovernanceDecision::Defer {
            reason: ChannelDeliveryGovernanceReason::ChannelDisabled,
            next_eligible_at: None,
        }
    );

    input = allowed_input();
    input.binding_state = ChannelThreadBindingState::ReviewNeeded;
    input.delivery_purpose = ChannelDeliveryPurpose::PairingChallenge;
    input.pairing_context_valid = true;
    assert_eq!(
        evaluate_channel_delivery_governance(&input),
        ChannelDeliveryGovernanceDecision::Allow
    );

    input.delivery_purpose = ChannelDeliveryPurpose::TaskCompletionReply;
    assert!(matches!(
        evaluate_channel_delivery_governance(&input),
        ChannelDeliveryGovernanceDecision::Reject {
            reason: ChannelDeliveryGovernanceReason::BindingNotActive
        }
    ));
}

#[test]
fn channel_audit_records_attach_one_nullable_trace_id() {
    let now = OffsetDateTime::now_utc();
    let trace_id = ChannelTraceId(Uuid::new_v4());
    let channel_id = ChannelId(Uuid::new_v4());
    let thread_id = ChannelThreadBindingId(Uuid::new_v4());

    let ingress = IngressEvent::received_text(
        Uuid::new_v4(),
        channel_id.clone(),
        "message-1",
        "thread-1",
        "user-1",
        "hello",
        now,
    )
    .with_channel_trace_id(trace_id.clone());
    assert_eq!(ingress.channel_trace_id, Some(trace_id.clone()));

    let diagnostic = ChannelIngressDiagnostic::new(
        ChannelIngressDiagnosticId(Uuid::new_v4()),
        channel_id.clone(),
        "message-1",
        "thread-1",
        "user-1",
        "cursor-1",
        "sha256:payload",
        now,
        now,
    )
    .with_channel_trace_id(trace_id.clone());
    assert_eq!(diagnostic.channel_trace_id, Some(trace_id.clone()));

    let egress =
        EgressEvent::assistant_response(Uuid::new_v4(), channel_id, thread_id, "reply", now)
            .with_channel_trace_id(trace_id.clone());
    let attempt = DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id.clone(), now)
        .with_channel_trace_id(trace_id.clone());
    assert_eq!(egress.channel_trace_id, Some(trace_id.clone()));
    assert_eq!(attempt.channel_trace_id, Some(trace_id));
}

#[test]
fn delivery_attempt_accepts_only_redacted_provider_summary() {
    let now = OffsetDateTime::now_utc();
    let attempt = DeliveryAttempt::queued(Uuid::new_v4(), EgressEventId(Uuid::new_v4()), now)
        .sent_with_provider_summary("sha256:payload", Some("provider:***1234".to_owned()), now);
    attempt.validate().unwrap();
    assert_eq!(
        attempt.provider_message_id_summary.as_deref(),
        Some("provider:***1234")
    );
    assert_eq!(
        attempt.adapter_payload_hash.as_deref(),
        Some("sha256:payload")
    );

    let mut invalid = attempt;
    invalid.provider_message_id_summary = Some("raw-provider-message-id".to_owned());
    assert!(invalid.validate().is_err());
}

#[test]
fn channel_pairing_policy_is_default_off_and_bounded() {
    use zen_agent_domain::ChannelPairingPolicy;
    let disabled = ChannelPairingPolicy::default();
    assert!(!disabled.enabled);
    assert_eq!(disabled.ttl_seconds, 600);
    assert_eq!(disabled.max_attempts, 5);
    assert!(disabled.code_derivation_key_ref.is_none());
    disabled.validate().unwrap();

    let enabled = ChannelPairingPolicy {
        enabled: true,
        ttl_seconds: 600,
        max_attempts: 5,
        code_derivation_key_ref: Some("credential.channel.pairing".to_owned()),
    };
    enabled.validate().unwrap();
    for invalid in [
        ChannelPairingPolicy {
            ttl_seconds: 59,
            ..enabled.clone()
        },
        ChannelPairingPolicy {
            ttl_seconds: 3601,
            ..enabled.clone()
        },
        ChannelPairingPolicy {
            max_attempts: 0,
            ..enabled.clone()
        },
        ChannelPairingPolicy {
            max_attempts: 11,
            ..enabled.clone()
        },
        ChannelPairingPolicy {
            code_derivation_key_ref: None,
            ..enabled
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

#[test]
fn pairing_decisions_and_egress_references_are_explicit() {
    use zen_agent_domain::{ChannelBindingDecisionKind, ChannelDeliveryPurpose};
    assert_eq!(
        ChannelBindingDecisionKind::PairingApproved.as_str(),
        "PAIRING_APPROVED"
    );
    assert_eq!(
        ChannelBindingDecisionKind::PairingRejected.as_str(),
        "PAIRING_REJECTED"
    );
    assert_eq!(
        ChannelBindingDecisionKind::PairingExpired.as_str(),
        "PAIRING_EXPIRED"
    );
    assert_eq!(
        ChannelBindingDecisionKind::PairingLocked.as_str(),
        "PAIRING_LOCKED"
    );

    let now = OffsetDateTime::now_utc();
    let challenge_id = Uuid::new_v4().to_string();
    let egress = EgressEvent::pairing_template(
        Uuid::new_v4(),
        ChannelTraceId(Uuid::new_v4()),
        ChannelId(Uuid::new_v4()),
        ChannelThreadBindingId(Uuid::new_v4()),
        ChannelDeliveryPurpose::PairingChallenge,
        challenge_id.clone(),
        "channel_pairing_challenge_v1",
        now,
    );
    egress.validate().unwrap();
    assert_eq!(
        egress.delivery_reference_id.as_deref(),
        Some(challenge_id.as_str())
    );
    assert_eq!(egress.body_text, "template:channel_pairing_challenge_v1");
}
