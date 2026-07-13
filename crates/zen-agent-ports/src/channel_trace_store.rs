use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChannelId, ChannelTraceId, ChannelTraceRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceQuery {
    pub channel_id: Option<ChannelId>,
    pub limit: usize,
}

impl ChannelTraceQuery {
    pub fn bounded_limit(&self) -> usize {
        self.limit.clamp(1, 100)
    }
}

#[async_trait]
pub trait ChannelTraceStorePort: Send + Sync {
    async fn record_channel_trace(&self, trace: ChannelTraceRecord) -> Result<ChannelTraceRecord>;

    async fn get_channel_trace(
        &self,
        trace_id: &ChannelTraceId,
    ) -> Result<Option<ChannelTraceRecord>>;

    async fn get_channel_trace_by_ingress_identity(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<ChannelTraceRecord>>;

    async fn list_channel_traces(
        &self,
        query: ChannelTraceQuery,
    ) -> Result<Vec<ChannelTraceRecord>>;
}
