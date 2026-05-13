use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelId, ChannelKind, ChannelRiskClass, DeliveryAttempt,
    EgressEvent, IngressEvent,
};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelStorePort, NormalizedChannelInbound,
    OutboundChannelMessage,
};

#[tokio::test]
async fn channel_ports_define_store_and_adapter_contracts() -> anyhow::Result<()> {
    #[derive(Clone, Default)]
    struct NoopAdapter;

    #[async_trait]
    impl ChannelAdapterPort for NoopAdapter {
        async fn normalize_inbound(
            &self,
            raw_payload_json: String,
        ) -> anyhow::Result<NormalizedChannelInbound> {
            Ok(NormalizedChannelInbound {
                external_message_id: "msg-1".to_owned(),
                external_thread_id: "thread-1".to_owned(),
                external_user_id: "user-1".to_owned(),
                text: raw_payload_json,
                attachments_json: "[]".to_owned(),
            })
        }

        async fn render_outbound(
            &self,
            event: &EgressEvent,
        ) -> anyhow::Result<OutboundChannelMessage> {
            Ok(OutboundChannelMessage {
                external_thread_id: "thread-1".to_owned(),
                body_text: event.body_text.clone(),
                payload_json: "{}".to_owned(),
            })
        }

        async fn test_channel(&self) -> anyhow::Result<ChannelAdapterTestResult> {
            Ok(ChannelAdapterTestResult {
                adapter_id: "noop".to_owned(),
                status: "READY".to_owned(),
                details: "ok".to_owned(),
            })
        }
    }

    let adapter = NoopAdapter;
    let inbound = adapter.normalize_inbound("hello".to_owned()).await?;
    assert_eq!(inbound.external_thread_id, "thread-1");
    assert_eq!(adapter.test_channel().await?.status, "READY");

    fn assert_store_port<T: ChannelStorePort>() {}
    struct PlaceholderStore;
    #[async_trait]
    impl ChannelStorePort for PlaceholderStore {
        async fn upsert_channel(&self, channel: Channel) -> anyhow::Result<Channel> {
            Ok(channel)
        }
        async fn get_channel(&self, _channel_id: &ChannelId) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn get_channel_by_adapter_id(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn list_channels(&self) -> anyhow::Result<Vec<Channel>> {
            Ok(vec![])
        }
        async fn set_channel_enabled(
            &self,
            _channel_id: &ChannelId,
            _enabled: bool,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn upsert_identity_binding(
            &self,
            binding: zen_agent_domain::ChannelIdentityBinding,
        ) -> anyhow::Result<zen_agent_domain::ChannelIdentityBinding> {
            Ok(binding)
        }
        async fn reset_identity_binding(
            &self,
            _binding_id: &zen_agent_domain::ChannelIdentityBindingId,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn get_identity_binding(
            &self,
            _channel_id: &ChannelId,
            _external_user_id: &str,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn upsert_thread_binding(
            &self,
            binding: zen_agent_domain::ChannelThreadBinding,
        ) -> anyhow::Result<zen_agent_domain::ChannelThreadBinding> {
            Ok(binding)
        }
        async fn get_thread_binding(
            &self,
            _channel_id: &ChannelId,
            _external_thread_id: &str,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelThreadBinding>> {
            Ok(None)
        }
        async fn list_thread_bindings(
            &self,
            _channel_id: Option<&ChannelId>,
        ) -> anyhow::Result<Vec<zen_agent_domain::ChannelThreadBinding>> {
            Ok(vec![])
        }
        async fn record_ingress_event(&self, event: IngressEvent) -> anyhow::Result<IngressEvent> {
            Ok(event)
        }
        async fn get_ingress_event_by_external_message_id(
            &self,
            _channel_id: &ChannelId,
            _external_message_id: &str,
        ) -> anyhow::Result<Option<IngressEvent>> {
            Ok(None)
        }
        async fn record_egress_event(&self, event: EgressEvent) -> anyhow::Result<EgressEvent> {
            Ok(event)
        }
        async fn enqueue_delivery_attempt(
            &self,
            attempt: DeliveryAttempt,
        ) -> anyhow::Result<DeliveryAttempt> {
            Ok(attempt)
        }
        async fn list_delivery_attempts(
            &self,
            _limit: usize,
        ) -> anyhow::Result<Vec<DeliveryAttempt>> {
            Ok(vec![])
        }
    }
    assert_store_port::<PlaceholderStore>();

    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Email,
        "email.default",
        ChannelRiskClass::AsyncPersonal,
        vec![ChannelCapability::InboundText],
        OffsetDateTime::now_utc(),
    );
    assert_eq!(channel.kind.as_str(), "EMAIL");
    Ok(())
}
