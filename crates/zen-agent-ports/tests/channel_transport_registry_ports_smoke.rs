use async_trait::async_trait;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{EgressEvent, FeishuChannelReadinessState, FeishuChannelReasonCode};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelCheckHandle, ChannelInboundHandle,
    ChannelOutboundHandle, ChannelStreamAbandonRequest, ChannelStreamCapability,
    ChannelStreamDeliveryPort, ChannelStreamDraftRequest, ChannelStreamDraftResult,
    ChannelStreamFinalizeRequest, ChannelStreamHandle, ChannelStreamUpdateRequest,
    ChannelTransportPort, ChannelTransportRegistryDiagnostic, ChannelTransportRegistryPort,
    DraftHandle, FeishuOutboundTransportPort, FeishuSendTextRequest, FeishuSendTextResult,
    FeishuTransportCheckRequest, FeishuTransportCheckResult, NormalizedChannelInbound,
    OutboundChannelMessage, TransportPollBatch, TransportSendOutcome, TransportTestResult,
    CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
};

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

    async fn render_outbound(&self, event: &EgressEvent) -> anyhow::Result<OutboundChannelMessage> {
        Ok(OutboundChannelMessage {
            external_thread_id: event.thread_binding_id.0.to_string(),
            body_text: event.body_text.clone(),
            payload_json: "{}".to_owned(),
        })
    }

    async fn test_channel(&self) -> anyhow::Result<ChannelAdapterTestResult> {
        Ok(ChannelAdapterTestResult {
            adapter_id: "email.default".to_owned(),
            status: "READY".to_owned(),
            details: "adapter ready".to_owned(),
        })
    }
}

#[derive(Clone, Default)]
struct NoopChannelTransport;

#[async_trait]
impl ChannelTransportPort for NoopChannelTransport {
    async fn test_transport(&self) -> anyhow::Result<TransportTestResult> {
        Ok(TransportTestResult {
            adapter_id: "email.default".to_owned(),
            status: "READY".to_owned(),
            details: "transport ready".to_owned(),
            checked_at: "2026-07-07T00:00:00Z".to_owned(),
        })
    }

    async fn poll_inbound(&self, cursor: Option<String>) -> anyhow::Result<TransportPollBatch> {
        Ok(TransportPollBatch {
            adapter_id: "email.default".to_owned(),
            cursor,
            next_cursor: Some("cursor-1".to_owned()),
            messages: vec![NormalizedChannelInbound {
                external_message_id: "mail-1".to_owned(),
                external_thread_id: "subject:m3".to_owned(),
                external_user_id: "sender@example.test".to_owned(),
                text: "hello".to_owned(),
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
            provider_message_id: Some("fixture-send-1".to_owned()),
            details: "sent".to_owned(),
        })
    }
}

#[derive(Clone, Default)]
struct NoopFeishuTransport;

#[async_trait]
impl FeishuOutboundTransportPort for NoopFeishuTransport {
    async fn check_transport(
        &self,
        request: FeishuTransportCheckRequest,
    ) -> anyhow::Result<FeishuTransportCheckResult> {
        Ok(FeishuTransportCheckResult {
            adapter_id: request.adapter_id,
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::DeliveryReady,
            endpoint_host_summary: "open.feishu.cn".to_owned(),
            credential_ref_summary: vec!["app secret ref:present".to_owned()],
            trust_posture: "allowed".to_owned(),
            network_egress_posture: "allowed".to_owned(),
            redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
            message: Some("ready".to_owned()),
            checked_at: request.checked_at,
        })
    }

    async fn send_text(
        &self,
        request: FeishuSendTextRequest,
    ) -> anyhow::Result<FeishuSendTextResult> {
        Ok(FeishuSendTextResult {
            adapter_id: request.adapter_id,
            state: FeishuChannelReadinessState::Ready,
            reason_code: FeishuChannelReasonCode::DeliveryReady,
            retryable: false,
            provider_message_id_summary: Some("om:***sent".to_owned()),
            adapter_payload_hash:
                "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            redaction_marker: "redacted:feishu-send-text:v1".to_owned(),
            message: Some("sent".to_owned()),
        })
    }
}

#[derive(Clone, Default)]
struct NoopStreamTransport;

#[async_trait]
impl ChannelStreamDeliveryPort for NoopStreamTransport {
    async fn send_draft(
        &self,
        request: ChannelStreamDraftRequest,
    ) -> anyhow::Result<ChannelStreamDraftResult> {
        Ok(ChannelStreamDraftResult {
            adapter_id: request.adapter_id.clone(),
            handle: DraftHandle::new(
                request.adapter_id,
                request.thread_binding_id,
                request.external_thread_id,
                "om_registry_stream_fixture".to_owned(),
            ),
            provider_message_id_summary: Some("om:***ture".to_owned()),
            adapter_payload_hash:
                "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_owned(),
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
            message: Some("stream ready".to_owned()),
        })
    }

    async fn update_draft(&self, _request: ChannelStreamUpdateRequest) -> anyhow::Result<()> {
        Ok(())
    }

    async fn finalize_draft(&self, _request: ChannelStreamFinalizeRequest) -> anyhow::Result<()> {
        Ok(())
    }

    async fn abandon_draft(&self, _request: ChannelStreamAbandonRequest) -> anyhow::Result<()> {
        Ok(())
    }
}

#[derive(Clone)]
struct NoopRegistry {
    adapter: Arc<dyn ChannelAdapterPort>,
    channel_transport: Arc<dyn ChannelTransportPort>,
    feishu_transport: Arc<dyn FeishuOutboundTransportPort>,
    stream_transport: Arc<dyn ChannelStreamDeliveryPort>,
}

#[async_trait]
impl ChannelTransportRegistryPort for NoopRegistry {
    async fn resolve_adapter(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Arc<dyn ChannelAdapterPort>> {
        Ok(self.adapter.clone())
    }

    async fn resolve_inbound_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelInboundHandle>> {
        if adapter_id.starts_with("email.") {
            Ok(Some(ChannelInboundHandle::ChannelTransport(
                self.channel_transport.clone(),
            )))
        } else {
            Ok(None)
        }
    }

    async fn resolve_outbound_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelOutboundHandle>> {
        if adapter_id.starts_with("feishu.") {
            Ok(Some(ChannelOutboundHandle::Feishu(
                self.feishu_transport.clone(),
            )))
        } else {
            Ok(Some(ChannelOutboundHandle::ChannelTransport(
                self.channel_transport.clone(),
            )))
        }
    }

    async fn resolve_check_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelCheckHandle>> {
        if adapter_id.starts_with("feishu.") {
            Ok(Some(ChannelCheckHandle::Feishu(
                self.feishu_transport.clone(),
            )))
        } else {
            Ok(Some(ChannelCheckHandle::ChannelTransport(
                self.channel_transport.clone(),
            )))
        }
    }

    async fn resolve_stream_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelStreamHandle>> {
        if adapter_id.starts_with("feishu.") {
            Ok(Some(ChannelStreamHandle::StreamDelivery(
                self.stream_transport.clone(),
            )))
        } else {
            Ok(None)
        }
    }

    async fn stream_capability(&self, adapter_id: &str) -> anyhow::Result<ChannelStreamCapability> {
        if adapter_id.starts_with("feishu.") {
            Ok(ChannelStreamCapability::supported(adapter_id, 1_500, 48))
        } else {
            Ok(ChannelStreamCapability::unsupported(
                adapter_id,
                "channel.stream.unsupported_adapter",
            ))
        }
    }

    async fn diagnose_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelTransportRegistryDiagnostic> {
        Ok(ChannelTransportRegistryDiagnostic {
            adapter_id: adapter_id.to_owned(),
            adapter_kind: "EMAIL".to_owned(),
            adapter_resolved: true,
            inbound_supported: true,
            outbound_supported: true,
            check_supported: true,
            stream_supported: false,
            stream_reason_code: "channel.stream.unsupported_adapter".to_owned(),
            reason_code: "channel.registry.ready".to_owned(),
            redaction_marker: "redacted:channel-transport-registry:v1".to_owned(),
        })
    }
}

#[tokio::test]
async fn registry_contract_exposes_adapter_transport_and_check_slots() -> anyhow::Result<()> {
    let registry = NoopRegistry {
        adapter: Arc::new(NoopAdapter),
        channel_transport: Arc::new(NoopChannelTransport),
        feishu_transport: Arc::new(NoopFeishuTransport),
        stream_transport: Arc::new(NoopStreamTransport),
    };

    let adapter = registry.resolve_adapter("email.default").await?;
    assert_eq!(adapter.test_channel().await?.status, "READY");

    let inbound = registry
        .resolve_inbound_transport("email.default")
        .await?
        .expect("email inbound slot");
    let ChannelInboundHandle::ChannelTransport(transport) = inbound;
    assert_eq!(transport.poll_inbound(None).await?.messages.len(), 1);

    let check = registry
        .resolve_check_transport("feishu.default")
        .await?
        .expect("feishu check slot");
    match check {
        ChannelCheckHandle::Feishu(transport) => {
            let result = transport
                .check_transport(FeishuTransportCheckRequest {
                    adapter_id: "feishu.default".to_owned(),
                    config: feishu_config("feishu.default"),
                    checked_at: OffsetDateTime::now_utc(),
                    timeout_ms: 1_000,
                })
                .await?;
            assert_eq!(result.reason_code.as_str(), "channel.feishu.delivery.ready");
        }
        ChannelCheckHandle::ChannelTransport(_) => panic!("feishu must resolve Feishu check slot"),
    }

    let stream = registry
        .resolve_stream_transport("feishu.default")
        .await?
        .expect("feishu stream");
    match stream {
        ChannelStreamHandle::StreamDelivery(transport) => {
            let draft = transport
                .send_draft(ChannelStreamDraftRequest {
                    adapter_id: "feishu.default".to_owned(),
                    config: feishu_config("feishu.default"),
                    thread_binding_id: "thread-binding-1".to_owned(),
                    external_thread_id: "oc_fixture_chat".to_owned(),
                    receive_id_type: "chat_id".to_owned(),
                    text: "draft".to_owned(),
                    timeout_ms: 1_000,
                })
                .await?;
            assert_eq!(draft.adapter_id, "feishu.default");
        }
    }
    assert!(
        registry
            .stream_capability("feishu.default")
            .await?
            .supported
    );
    assert!(!registry.stream_capability("email.default").await?.supported);

    let diagnostic = registry.diagnose_adapter("email.default").await?;
    assert_eq!(
        diagnostic.redaction_marker,
        "redacted:channel-transport-registry:v1"
    );
    let rendered = serde_json::to_string(&diagnostic)?;
    for forbidden in [
        "app_secret",
        "verification_token",
        "encrypt_key",
        "tenant_access_token",
        "Bearer ",
        "raw_payload",
        "raw_response",
    ] {
        assert!(
            !rendered.contains(forbidden),
            "diagnostic leaked {forbidden}"
        );
    }
    Ok(())
}

fn feishu_config(adapter_id: &str) -> zen_agent_domain::FeishuChannelConfig {
    use uuid::Uuid;
    use zen_agent_domain::{
        FeishuCallbackEventMode, FeishuChannelConfigId, FeishuChannelReadinessState,
        FeishuChannelReasonCode,
    };
    let now = OffsetDateTime::now_utc();
    zen_agent_domain::FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:default".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential.channel.feishu.app_secret".to_owned(),
        verification_token_ref: "credential.channel.feishu.verification_token".to_owned(),
        encrypt_key_ref: Some("credential.channel.feishu.encrypt_key".to_owned()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust.channel.feishu.egress".to_owned()),
        trust_policy_ref: Some("trust.channel.feishu.source".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}
