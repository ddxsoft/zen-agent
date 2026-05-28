use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use zen_agent_domain::{FeishuChannelConfig, FeishuChannelReadinessState, FeishuChannelReasonCode};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuTransportCheckRequest {
    pub adapter_id: String,
    pub config: FeishuChannelConfig,
    pub checked_at: OffsetDateTime,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuTransportCheckResult {
    pub adapter_id: String,
    pub state: FeishuChannelReadinessState,
    pub reason_code: FeishuChannelReasonCode,
    pub endpoint_host_summary: String,
    pub credential_ref_summary: Vec<String>,
    pub trust_posture: String,
    pub network_egress_posture: String,
    pub redaction_marker: String,
    pub message: Option<String>,
    pub checked_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuSendTextRequest {
    pub adapter_id: String,
    pub config: FeishuChannelConfig,
    pub receive_id_type: String,
    pub receive_id: String,
    pub text: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeishuSendTextResult {
    pub adapter_id: String,
    pub state: FeishuChannelReadinessState,
    pub reason_code: FeishuChannelReasonCode,
    pub retryable: bool,
    pub provider_message_id_summary: Option<String>,
    pub adapter_payload_hash: String,
    pub redaction_marker: String,
    pub message: Option<String>,
}

#[async_trait]
pub trait FeishuOutboundTransportPort: Send + Sync {
    async fn check_transport(
        &self,
        request: FeishuTransportCheckRequest,
    ) -> Result<FeishuTransportCheckResult>;

    async fn send_text(&self, request: FeishuSendTextRequest) -> Result<FeishuSendTextResult>;
}
