use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::EgressEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedChannelInbound {
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub text: String,
    pub attachments_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundChannelMessage {
    pub external_thread_id: String,
    pub body_text: String,
    pub payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelAdapterTestResult {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
}

#[async_trait]
pub trait ChannelAdapterPort: Send + Sync {
    async fn normalize_inbound(&self, raw_payload_json: String)
        -> Result<NormalizedChannelInbound>;
    async fn render_outbound(&self, event: &EgressEvent) -> Result<OutboundChannelMessage>;
    async fn test_channel(&self) -> Result<ChannelAdapterTestResult>;
}
