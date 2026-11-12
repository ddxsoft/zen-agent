use crate::config::ServiceBridgeConfig;
use anyhow::{Context, Result};
use serde::Serialize;
use std::time::Duration;
use tonic::transport::{Channel, Endpoint};
use zen_agent_client::{UnifiedIngressRequest, UnifiedIngressSnapshot};
use zen_agent_proto::control::{
    channel_control_client::ChannelControlClient, ForwardFeishuCallbackReply,
    ForwardFeishuCallbackRequest, SubmitChannelIngressReply, SubmitChannelIngressRequest,
};

pub const CHANNELD_SERVICE_BRIDGE_REDACTION_MARKER: &str = "redacted:channeld-service-bridge:v1";

#[derive(Debug, Clone)]
pub struct ChanneldServiceClient {
    inner: ChannelControlClient<Channel>,
    request_timeout: Duration,
    channel_bridge_secret_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChanneldBridgeErrorSummary {
    pub retryable: bool,
    pub reason_code: String,
    pub grpc_code: String,
    pub message: String,
    pub redaction_marker: String,
}

impl ChanneldServiceClient {
    pub async fn connect(config: &ServiceBridgeConfig) -> Result<Self> {
        if let Some(reference) = &config.channel_bridge_secret_ref {
            bridge_credential(reference)?;
        }
        let endpoint = Endpoint::from_shared(config.grpc_endpoint.clone())
            .context("invalid channeld service grpc endpoint")?
            .connect_timeout(Duration::from_millis(config.connect_timeout_ms))
            .timeout(Duration::from_millis(config.request_timeout_ms));
        let channel = endpoint
            .connect()
            .await
            .context("channeld service bridge unavailable")?;
        Ok(Self {
            inner: ChannelControlClient::new(channel),
            request_timeout: Duration::from_millis(config.request_timeout_ms),
            channel_bridge_secret_ref: config.channel_bridge_secret_ref.clone(),
        })
    }

    pub async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> Result<ForwardFeishuCallbackReply> {
        let mut request = tonic::Request::new(request);
        if let Some(reference) = &self.channel_bridge_secret_ref {
            let secret = bridge_credential(reference)?;
            request.metadata_mut().insert(
                "x-zen-channel-bridge",
                secret
                    .parse()
                    .map_err(|_| anyhow::anyhow!("channel bridge credential invalid"))?,
            );
        }
        let response = tokio::time::timeout(
            self.request_timeout,
            self.inner.forward_feishu_callback(request),
        )
        .await
        .context("channeld service bridge request timed out")?
        .context("channeld service bridge forward_feishu_callback failed")?;
        Ok(response.into_inner())
    }

    pub async fn submit_ingress(
        &mut self,
        request: UnifiedIngressRequest,
    ) -> Result<UnifiedIngressSnapshot> {
        tokio::time::timeout(
            self.request_timeout,
            zen_agent_client::submit_ingress_with_service_client(&mut self.inner, request),
        )
        .await
        .context("channeld service bridge request timed out")?
        .context("channeld service bridge submit_ingress failed")
    }

    pub async fn submit_channel_ingress(
        &mut self,
        request: SubmitChannelIngressRequest,
    ) -> Result<SubmitChannelIngressReply> {
        let response = tokio::time::timeout(
            self.request_timeout,
            self.inner.submit_channel_ingress(request),
        )
        .await
        .context("channeld service bridge request timed out")?
        .context("channeld service bridge submit_channel_ingress failed")?;
        Ok(response.into_inner())
    }
}

pub fn classify_bridge_error(error: &anyhow::Error) -> ChanneldBridgeErrorSummary {
    let text = error.to_string().to_ascii_lowercase();
    let unavailable = text.contains("unavailable")
        || text.contains("connection refused")
        || text.contains("transport error")
        || text.contains("timed out")
        || text.contains("timeout");
    ChanneldBridgeErrorSummary {
        retryable: unavailable,
        reason_code: if unavailable {
            "channeld.service.unavailable"
        } else {
            "channeld.service.failed"
        }
        .to_owned(),
        grpc_code: if unavailable {
            "unavailable"
        } else {
            "unknown"
        }
        .to_owned(),
        message: if unavailable {
            "service unavailable".to_owned()
        } else {
            "service bridge failed".to_owned()
        },
        redaction_marker: CHANNELD_SERVICE_BRIDGE_REDACTION_MARKER.to_owned(),
    }
}

fn bridge_credential(reference: &str) -> Result<String> {
    let key = reference
        .strip_prefix("env:")
        .ok_or_else(|| anyhow::anyhow!("channel bridge credential unavailable"))?;
    std::env::var(key)
        .ok()
        .filter(|secret| secret.len() >= 32 && secret.bytes().all(|byte| byte.is_ascii_graphic()))
        .ok_or_else(|| anyhow::anyhow!("channel bridge credential unavailable: {reference}"))
}
