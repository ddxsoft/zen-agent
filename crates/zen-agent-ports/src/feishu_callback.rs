use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    FeishuCallbackEvidence, FeishuCallbackHandlerDisposition, FeishuCallbackReceipt,
    FeishuChannelConfig,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FeishuCallbackHeaders {
    pub timestamp: Option<String>,
    pub nonce: Option<String>,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuCallbackVerificationRequest {
    pub adapter_id: String,
    pub config: FeishuChannelConfig,
    pub raw_body: Vec<u8>,
    pub headers: FeishuCallbackHeaders,
    pub received_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FeishuCallbackVerificationResult {
    pub disposition: FeishuCallbackHandlerDisposition,
    pub evidence: FeishuCallbackEvidence,
    pub receipt: Option<FeishuCallbackReceipt>,
}

#[async_trait]
pub trait FeishuCallbackVerifierPort: Send + Sync {
    async fn verify_and_normalize(
        &self,
        request: FeishuCallbackVerificationRequest,
    ) -> anyhow::Result<FeishuCallbackVerificationResult>;
}
