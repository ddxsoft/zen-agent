use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingState, ChannelKind, ChannelRiskClass, ChannelState,
    ChannelThreadBinding, ChannelThreadBindingState, DeliveryAttempt,
    DeliveryAttemptState, EgressEvent, EgressEventKind, IngressEvent, IngressEventKind,
    SessionId,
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
