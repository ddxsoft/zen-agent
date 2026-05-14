use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecisionId, ChannelCapability, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingState, ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind,
    ChannelRiskClass, ChannelState, ChannelThreadBinding, ChannelThreadBindingState,
    DeliveryAttempt, DeliveryAttemptState, EgressEvent, EgressEventKind, IngressEvent,
    IngressEventKind, SessionId,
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
