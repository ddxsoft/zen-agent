use crate::client::{classify_bridge_error, ChanneldServiceClient};
use crate::config::FeishuWebhookConfig;
use async_trait::async_trait;
use serde::Serialize;
use zen_agent_proto::control::{ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest};

pub const CHANNELD_FEISHU_WEBHOOK_REDACTION_MARKER: &str =
    "redacted:channeld-feishu-webhook:v1";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeishuWebhookHeaders {
    pub x_lark_request_timestamp: Option<String>,
    pub x_lark_request_nonce: Option<String>,
    pub x_lark_signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FeishuWebhookForwardOutcome {
    pub http_status: u16,
    pub response_body: Vec<u8>,
    pub reason_code: String,
    pub retryable: bool,
    pub redaction_marker: String,
}

#[async_trait]
pub trait FeishuCallbackForwarder {
    async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> anyhow::Result<ForwardFeishuCallbackReply>;
}

#[async_trait]
impl FeishuCallbackForwarder for ChanneldServiceClient {
    async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> anyhow::Result<ForwardFeishuCallbackReply> {
        ChanneldServiceClient::forward_feishu_callback(self, request).await
    }
}

pub fn build_forward_feishu_callback_request(
    config: &FeishuWebhookConfig,
    headers: &FeishuWebhookHeaders,
    body: Vec<u8>,
    received_at_rfc3339: String,
    remote_addr_summary: String,
) -> ForwardFeishuCallbackRequest {
    ForwardFeishuCallbackRequest {
        adapter_id: config.adapter_id.clone(),
        x_lark_request_timestamp: headers
            .x_lark_request_timestamp
            .clone()
            .unwrap_or_default(),
        x_lark_request_nonce: headers.x_lark_request_nonce.clone().unwrap_or_default(),
        x_lark_signature: headers.x_lark_signature.clone().unwrap_or_default(),
        query_summary: Default::default(),
        body,
        received_at_rfc3339,
        remote_addr_summary,
    }
}

pub async fn forward_feishu_webhook_once<C>(
    config: &FeishuWebhookConfig,
    headers: FeishuWebhookHeaders,
    body: Vec<u8>,
    received_at_rfc3339: String,
    remote_addr_summary: String,
    client: &mut C,
) -> FeishuWebhookForwardOutcome
where
    C: FeishuCallbackForwarder + Send,
{
    let request = build_forward_feishu_callback_request(
        config,
        &headers,
        body,
        received_at_rfc3339,
        remote_addr_summary,
    );
    match client.forward_feishu_callback(request).await {
        Ok(reply) => FeishuWebhookForwardOutcome {
            http_status: reply.http_status.clamp(100, 599) as u16,
            response_body: reply.response_body,
            reason_code: reply.reason_code,
            retryable: false,
            redaction_marker: CHANNELD_FEISHU_WEBHOOK_REDACTION_MARKER.to_owned(),
        },
        Err(error) => {
            let summary = classify_bridge_error(&error);
            FeishuWebhookForwardOutcome {
                http_status: 503,
                response_body: br#"{"error":"service unavailable"}"#.to_vec(),
                reason_code: summary.reason_code,
                retryable: summary.retryable,
                redaction_marker: CHANNELD_FEISHU_WEBHOOK_REDACTION_MARKER.to_owned(),
            }
        }
    }
}
