use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt;
use zen_agent_domain::FeishuChannelConfig;

pub const CHANNEL_STREAM_DELIVERY_REDACTION_MARKER: &str =
    "redacted:channel-stream-delivery:v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelStreamCapability {
    pub adapter_id: String,
    pub supported: bool,
    pub supports_abandon_draft: bool,
    pub stream_update_interval_ms: u64,
    pub stream_min_chars_delta: usize,
    pub reason_code: String,
    pub redaction_marker: String,
}

impl ChannelStreamCapability {
    pub fn supported(
        adapter_id: impl Into<String>,
        stream_update_interval_ms: u64,
        stream_min_chars_delta: usize,
    ) -> Self {
        Self {
            adapter_id: adapter_id.into(),
            supported: true,
            supports_abandon_draft: true,
            stream_update_interval_ms,
            stream_min_chars_delta,
            reason_code: "channel.stream.supported".to_owned(),
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
        }
    }

    pub fn unsupported(adapter_id: impl Into<String>, reason_code: impl Into<String>) -> Self {
        Self {
            adapter_id: adapter_id.into(),
            supported: false,
            supports_abandon_draft: false,
            stream_update_interval_ms: 1_500,
            stream_min_chars_delta: 48,
            reason_code: reason_code.into(),
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct DraftHandle {
    adapter_id: String,
    thread_binding_id: String,
    external_thread_id: String,
    #[serde(skip)]
    provider_draft_id: String,
    provider_draft_id_summary: String,
    redaction_marker: String,
}

impl DraftHandle {
    pub fn new(
        adapter_id: String,
        thread_binding_id: String,
        external_thread_id: String,
        provider_draft_id: String,
    ) -> Self {
        Self {
            adapter_id,
            thread_binding_id,
            external_thread_id,
            provider_draft_id_summary: summarize_provider_id(&provider_draft_id),
            provider_draft_id,
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
        }
    }

    pub fn adapter_id(&self) -> &str {
        &self.adapter_id
    }

    pub fn thread_binding_id(&self) -> &str {
        &self.thread_binding_id
    }

    pub fn external_thread_id(&self) -> &str {
        &self.external_thread_id
    }

    pub fn provider_draft_id(&self) -> &str {
        &self.provider_draft_id
    }
}

impl fmt::Debug for DraftHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DraftHandle")
            .field("adapter_id", &self.adapter_id)
            .field("thread_binding_id", &self.thread_binding_id)
            .field("external_thread_id", &self.external_thread_id)
            .field("provider_draft_id_summary", &self.provider_draft_id_summary)
            .field("redaction_marker", &self.redaction_marker)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelStreamDraftRequest {
    pub adapter_id: String,
    pub config: FeishuChannelConfig,
    pub thread_binding_id: String,
    pub external_thread_id: String,
    pub receive_id_type: String,
    pub text: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelStreamDraftResult {
    pub adapter_id: String,
    pub handle: DraftHandle,
    pub provider_message_id_summary: Option<String>,
    pub adapter_payload_hash: String,
    pub redaction_marker: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelStreamUpdateRequest {
    pub config: FeishuChannelConfig,
    pub handle: DraftHandle,
    pub text: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelStreamFinalizeRequest {
    pub config: FeishuChannelConfig,
    pub handle: DraftHandle,
    pub text: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChannelStreamAbandonRequest {
    pub config: FeishuChannelConfig,
    pub handle: DraftHandle,
    pub timeout_ms: u64,
}

#[async_trait]
pub trait ChannelStreamDeliveryPort: Send + Sync {
    async fn send_draft(
        &self,
        request: ChannelStreamDraftRequest,
    ) -> Result<ChannelStreamDraftResult>;

    async fn update_draft(&self, request: ChannelStreamUpdateRequest) -> Result<()>;

    async fn finalize_draft(&self, request: ChannelStreamFinalizeRequest) -> Result<()>;

    async fn abandon_draft(&self, request: ChannelStreamAbandonRequest) -> Result<()>;
}

fn summarize_provider_id(provider_id: &str) -> String {
    let suffix = provider_id
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    format!("om:***{suffix}")
}
