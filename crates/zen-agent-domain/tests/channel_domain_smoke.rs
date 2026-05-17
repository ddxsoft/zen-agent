use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecisionId, ChannelCapability, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingState, ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind,
    ChannelRiskClass, ChannelState, ChannelThreadBinding, ChannelThreadBindingState,
    DeliveryAttempt, DeliveryAttemptState, EgressEvent, EgressEventId, EgressEventKind,
    IngressEvent, IngressEventKind, SessionId,
};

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
    };

    let json = serde_json::to_string(&payload).unwrap();
    let decoded: ChannelPromptEvidenceRecordedPayload = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.adapter_id, "email.default");
    assert_eq!(decoded.external_thread_id, "subject:v0.5.2-pilot");
    assert_eq!(
        decoded.attachment_skipped_reason.as_deref(),
        Some("unsupported attachment content_type")
    );
}
