use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_ports::*;
#[derive(Default)]
pub struct TwoMessageTransport;

#[async_trait]
impl ChannelTransportPort for TwoMessageTransport {
    async fn test_transport(&self) -> anyhow::Result<TransportTestResult> {
        unreachable!("poll test does not check transport readiness")
    }

    async fn poll_inbound(&self, cursor: Option<String>) -> anyhow::Result<TransportPollBatch> {
        Ok(TransportPollBatch {
            adapter_id: "email.default".to_owned(),
            cursor,
            next_cursor: Some("mail-3".to_owned()),
            messages: ["mail-1", "mail-2"]
                .into_iter()
                .map(|id| NormalizedChannelInbound {
                    external_message_id: id.to_owned(),
                    external_thread_id: "thread-partial-batch".to_owned(),
                    external_user_id: "sender@example.test".to_owned(),
                    text: format!("body for {id}"),
                    attachments_json: "[]".to_owned(),
                })
                .collect(),
            degraded_reason: None,
        })
    }

    async fn send_outbound(
        &self,
        _message: OutboundChannelMessage,
    ) -> anyhow::Result<TransportSendOutcome> {
        unreachable!("poll test does not send outbound messages")
    }
}

pub struct TwoMessageRegistry {
    pub delegate: zen_agent_channel_composition::ChannelTransportRegistry,
    pub transport: Arc<dyn ChannelTransportPort>,
}

#[async_trait]
impl ChannelTransportRegistryPort for TwoMessageRegistry {
    async fn resolve_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Arc<dyn zen_agent_ports::ChannelAdapterPort>> {
        self.delegate.resolve_adapter(adapter_id).await
    }

    async fn resolve_inbound_transport(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelInboundHandle>> {
        Ok(Some(ChannelInboundHandle::ChannelTransport(
            self.transport.clone(),
        )))
    }

    async fn resolve_outbound_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelOutboundHandle>> {
        self.delegate.resolve_outbound_transport(adapter_id).await
    }

    async fn resolve_check_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelCheckHandle>> {
        self.delegate.resolve_check_transport(adapter_id).await
    }

    async fn resolve_stream_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelStreamHandle>> {
        self.delegate.resolve_stream_transport(adapter_id).await
    }

    async fn stream_capability(&self, adapter_id: &str) -> anyhow::Result<ChannelStreamCapability> {
        self.delegate.stream_capability(adapter_id).await
    }

    async fn diagnose_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelTransportRegistryDiagnostic> {
        self.delegate.diagnose_adapter(adapter_id).await
    }
}

