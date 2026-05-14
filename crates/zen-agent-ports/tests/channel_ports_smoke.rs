use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelCapability, ChannelId,
    ChannelIdentityBinding, ChannelIdentityBindingId, ChannelIdentityBindingState,
    ChannelIngressDiagnostic, ChannelKind, ChannelRiskClass, ChannelThreadBinding,
    ChannelThreadBindingId, ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptId,
    EgressEvent, EgressEventId, IngressEvent, SessionId,
};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelStorePort, ChannelTransportPort,
    NormalizedChannelInbound, OutboundChannelMessage, TransportPollBatch,
    TransportSendOutcome, TransportTestResult,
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

    #[derive(Clone, Default)]
    struct NoopTransport;

    #[async_trait]
    impl ChannelTransportPort for NoopTransport {
        async fn test_transport(&self) -> anyhow::Result<TransportTestResult> {
            Ok(TransportTestResult {
                adapter_id: "email.default".to_owned(),
                status: "READY".to_owned(),
                details: "fixture transport ready".to_owned(),
                checked_at: "2026-05-15T00:00:00Z".to_owned(),
            })
        }

        async fn poll_inbound(
            &self,
            cursor: Option<String>,
        ) -> anyhow::Result<TransportPollBatch> {
            Ok(TransportPollBatch {
                adapter_id: "email.default".to_owned(),
                cursor,
                next_cursor: Some("cursor-1".to_owned()),
                messages: vec![NormalizedChannelInbound {
                    external_message_id: "mail-1".to_owned(),
                    external_thread_id: "subject:pilot".to_owned(),
                    external_user_id: "sender@example.com".to_owned(),
                    text: "hello from fixture".to_owned(),
                    attachments_json: "[]".to_owned(),
                }],
                degraded_reason: None,
            })
        }

        async fn send_outbound(
            &self,
            message: OutboundChannelMessage,
        ) -> anyhow::Result<TransportSendOutcome> {
            Ok(TransportSendOutcome {
                adapter_id: "email.default".to_owned(),
                external_thread_id: message.external_thread_id,
                status: "SENT".to_owned(),
                provider_message_id: Some("fixture-sent-1".to_owned()),
                details: message.body_text,
            })
        }
    }

    let adapter = NoopAdapter;
    let inbound = adapter.normalize_inbound("hello".to_owned()).await?;
    assert_eq!(inbound.external_thread_id, "thread-1");
    assert_eq!(adapter.test_channel().await?.status, "READY");

    let transport = NoopTransport;
    let poll = transport.poll_inbound(None).await?;
    assert_eq!(poll.messages[0].external_message_id, "mail-1");
    assert_eq!(poll.next_cursor.as_deref(), Some("cursor-1"));

    let sent = transport
        .send_outbound(OutboundChannelMessage {
            external_thread_id: "subject:pilot".to_owned(),
            body_text: "reply".to_owned(),
            payload_json: "{}".to_owned(),
        })
        .await?;
    assert_eq!(sent.status, "SENT");
    assert_eq!(transport.test_transport().await?.status, "READY");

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
            binding: ChannelIdentityBinding,
        ) -> anyhow::Result<ChannelIdentityBinding> {
            Ok(binding)
        }
        async fn reset_identity_binding(
            &self,
            _binding_id: &ChannelIdentityBindingId,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn get_identity_binding(
            &self,
            _channel_id: &ChannelId,
            _external_user_id: &str,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn upsert_thread_binding(
            &self,
            binding: ChannelThreadBinding,
        ) -> anyhow::Result<ChannelThreadBinding> {
            Ok(binding)
        }
        async fn get_thread_binding(
            &self,
            _channel_id: &ChannelId,
            _external_thread_id: &str,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn list_thread_bindings(
            &self,
            _channel_id: Option<&ChannelId>,
        ) -> anyhow::Result<Vec<ChannelThreadBinding>> {
            Ok(vec![])
        }
        async fn update_identity_binding_state(
            &self,
            _binding_id: &ChannelIdentityBindingId,
            _state: ChannelIdentityBindingState,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn update_thread_binding_state(
            &self,
            _binding_id: &ChannelThreadBindingId,
            _state: ChannelThreadBindingState,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn rebind_thread(
            &self,
            _binding_id: &ChannelThreadBindingId,
            _session_id: SessionId,
            _workspace_id: String,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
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
        async fn get_egress_event(
            &self,
            _egress_event_id: &EgressEventId,
        ) -> anyhow::Result<Option<EgressEvent>> {
            Ok(None)
        }
        async fn enqueue_delivery_attempt(
            &self,
            attempt: DeliveryAttempt,
        ) -> anyhow::Result<DeliveryAttempt> {
            Ok(attempt)
        }
        async fn get_delivery_attempt(
            &self,
            _attempt_id: &DeliveryAttemptId,
        ) -> anyhow::Result<Option<DeliveryAttempt>> {
            Ok(None)
        }
        async fn update_delivery_attempt(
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
        async fn list_due_delivery_attempts(
            &self,
            _now: OffsetDateTime,
            _limit: usize,
        ) -> anyhow::Result<Vec<DeliveryAttempt>> {
            Ok(vec![])
        }
        async fn record_binding_decision(
            &self,
            decision: ChannelBindingDecision,
        ) -> anyhow::Result<ChannelBindingDecision> {
            Ok(decision)
        }
        async fn get_binding_decision(
            &self,
            _decision_id: &ChannelBindingDecisionId,
        ) -> anyhow::Result<Option<ChannelBindingDecision>> {
            Ok(None)
        }
        async fn list_binding_decisions(
            &self,
            _channel_id: Option<&ChannelId>,
            _limit: usize,
        ) -> anyhow::Result<Vec<ChannelBindingDecision>> {
            Ok(vec![])
        }
        async fn record_ingress_diagnostic(
            &self,
            diagnostic: ChannelIngressDiagnostic,
        ) -> anyhow::Result<ChannelIngressDiagnostic> {
            Ok(diagnostic)
        }
        async fn get_latest_ingress_diagnostic(
            &self,
            _channel_id: &ChannelId,
            _external_message_id: &str,
        ) -> anyhow::Result<Option<ChannelIngressDiagnostic>> {
            Ok(None)
        }
        async fn list_ingress_diagnostics(
            &self,
            _channel_id: Option<&ChannelId>,
            _limit: usize,
        ) -> anyhow::Result<Vec<ChannelIngressDiagnostic>> {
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
