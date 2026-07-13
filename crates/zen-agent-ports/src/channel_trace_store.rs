use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChannelId, ChannelTraceId, ChannelTraceRecord};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceProjectionRecord {
    pub trace: ChannelTraceRecord,
    pub adapter_id: String,
    pub channel_kind: String,
    pub ingress_disposition: Option<String>,
    pub binding_decision_kind: Option<String>,
    pub binding_reason_summary: Option<String>,
    pub session_id_summary: Option<String>,
    pub task_id_summary: Option<String>,
    pub command_outcome: Option<String>,
    pub pairing_outcome: Option<String>,
    pub egress_event_id: Option<String>,
    pub delivery_attempt_id: Option<String>,
    pub delivery_state: Option<String>,
    pub governance_reason_code: Option<String>,
    pub provider_message_id_summary: Option<String>,
    pub adapter_payload_hash: Option<String>,
    pub ingress_recorded_at: Option<time::OffsetDateTime>,
    pub binding_decided_at: Option<time::OffsetDateTime>,
    pub egress_created_at: Option<time::OffsetDateTime>,
    pub delivery_updated_at: Option<time::OffsetDateTime>,
}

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

    async fn inspect_channel_trace(
        &self,
        trace_id: &ChannelTraceId,
    ) -> Result<Option<ChannelTraceProjectionRecord>>;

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
