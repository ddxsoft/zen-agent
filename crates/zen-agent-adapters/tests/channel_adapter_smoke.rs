use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{EmailChannelAdapter, FeishuChannelAdapter};
use zen_agent_domain::{ChannelId, ChannelThreadBinding, EgressEvent, SessionId};
use zen_agent_ports::{ChannelAdapterPort, ChannelTransportPort, OutboundChannelMessage};

#[tokio::test]
async fn feishu_adapter_normalizes_inbound_and_renders_outbound_without_network(
) -> anyhow::Result<()> {
    let adapter = FeishuChannelAdapter::new("feishu.default");
    let inbound = adapter
        .normalize_inbound(
            r#"{"message_id":"m1","chat_id":"c1","sender_id":"u1","text":"hello"}"#.to_owned(),
        )
        .await?;
    assert_eq!(inbound.external_message_id, "m1");
    assert_eq!(inbound.external_thread_id, "c1");
    assert_eq!(inbound.external_user_id, "u1");
    assert_eq!(inbound.text, "hello");

    let now = OffsetDateTime::now_utc();
    let thread = ChannelThreadBinding::new(
        Uuid::new_v4(),
        ChannelId(Uuid::new_v4()),
        "c1",
        SessionId(Uuid::new_v4()),
        "default",
        now,
    );
    let egress = EgressEvent::assistant_response(
        Uuid::new_v4(),
        thread.channel_id.clone(),
        thread.thread_binding_id.clone(),
        "reply",
        now,
    );
    let outbound = adapter.render_outbound(&egress).await?;
    assert_eq!(outbound.body_text, "reply");
    assert_eq!(adapter.test_channel().await?.status, "CONTRACT_READY");
    Ok(())
}

#[tokio::test]
async fn email_adapter_normalizes_inbound_and_renders_outbound_without_network(
) -> anyhow::Result<()> {
    let adapter = EmailChannelAdapter::new("email.default");
    let inbound = adapter
        .normalize_inbound(
            r#"{"message_id":"mail-1","thread_id":"subject:demo","from":"user@example.com","text":"hello email"}"#.to_owned(),
        )
        .await?;
    assert_eq!(inbound.external_message_id, "mail-1");
    assert_eq!(inbound.external_thread_id, "subject:demo");
    assert_eq!(inbound.external_user_id, "user@example.com");
    assert_eq!(inbound.text, "hello email");
    assert_eq!(adapter.test_channel().await?.status, "CONTRACT_READY");
    Ok(())
}

#[tokio::test]
async fn email_transport_fixture_polls_inbound_messages() -> anyhow::Result<()> {
    let adapter = EmailChannelAdapter::new("email.default");
    let result = adapter.test_transport().await?;
    assert_eq!(result.status, "PILOT_READY");

    let batch = adapter.poll_inbound(None).await?;
    assert_eq!(batch.adapter_id, "email.default");
    assert_eq!(batch.next_cursor.as_deref(), Some("fixture-mail-2"));
    assert_eq!(batch.messages.len(), 1);
    assert_eq!(batch.messages[0].external_message_id, "fixture-mail-1");
    assert_eq!(
        batch.messages[0].external_thread_id,
        "subject:v0.5.2-pilot"
    );
    assert_eq!(batch.messages[0].external_user_id, "pilot@example.com");
    assert_eq!(batch.messages[0].attachments_json, "[]");
    Ok(())
}

#[tokio::test]
async fn email_transport_fixture_sends_rendered_outbound_without_network() -> anyhow::Result<()> {
    let adapter = EmailChannelAdapter::new("email.default");
    let outcome = adapter
        .send_outbound(OutboundChannelMessage {
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            body_text: "pilot reply".to_owned(),
            payload_json: r#"{"text":"pilot reply"}"#.to_owned(),
        })
        .await?;
    assert_eq!(outcome.status, "SENT");
    assert_eq!(
        outcome.provider_message_id.as_deref(),
        Some("fixture-send-email.default")
    );
    assert!(outcome.details.contains("fixture-backed"));
    Ok(())
}

#[tokio::test]
async fn adapters_can_simulate_render_failure_without_network_send() -> anyhow::Result<()> {
    let now = OffsetDateTime::now_utc();
    let thread = ChannelThreadBinding::new(
        Uuid::new_v4(),
        ChannelId(Uuid::new_v4()),
        "thread-failure",
        SessionId(Uuid::new_v4()),
        "default",
        now,
    );
    let egress = EgressEvent::assistant_response(
        Uuid::new_v4(),
        thread.channel_id,
        thread.thread_binding_id,
        "simulate:render-failure",
        now,
    );

    let feishu = FeishuChannelAdapter::new("feishu.default");
    let email = EmailChannelAdapter::new("email.default");
    assert!(feishu.render_outbound(&egress).await.is_err());
    assert!(email.render_outbound(&egress).await.is_err());
    Ok(())
}
