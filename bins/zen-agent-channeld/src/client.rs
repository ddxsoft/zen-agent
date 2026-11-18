use crate::config::ServiceBridgeConfig;
use anyhow::{Context, Result};
use serde::Serialize;
use std::time::Duration;
use tonic::transport::{Channel, Endpoint};
use zen_agent_client::{UnifiedIngressRequest, UnifiedIngressSnapshot};
use zen_agent_proto::control::{
    channel_control_client::ChannelControlClient, health_control_client::HealthControlClient,
    ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest, HealthCheckRequest,
    SubmitChannelIngressReply, SubmitChannelIngressRequest,
};

pub const CHANNELD_SERVICE_BRIDGE_REDACTION_MARKER: &str = "redacted:channeld-service-bridge:v1";

#[derive(Debug, Clone)]
pub struct ChanneldServiceClient {
    inner: ChannelControlClient<Channel>,
    health: HealthControlClient<Channel>,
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
            inner: ChannelControlClient::new(channel.clone()),
            health: HealthControlClient::new(channel),
            request_timeout: Duration::from_millis(config.request_timeout_ms),
            channel_bridge_secret_ref: config.channel_bridge_secret_ref.clone(),
        })
    }

    pub(crate) fn validate_bridge_credential(config: &ServiceBridgeConfig) -> Result<()> {
        let reference = config
            .channel_bridge_secret_ref
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("channel bridge credential required"))?;
        bridge_credential(reference).map(|_| ())
    }

    pub(crate) async fn check_health(&mut self) -> Result<()> {
        let reply = tokio::time::timeout(
            self.request_timeout,
            self.health.check(HealthCheckRequest {}),
        )
        .await
        .context("channeld service health timed out")?
        .context("channeld service health unavailable")?
        .into_inner();
        anyhow::ensure!(
            reply.service_name == "zen-agent-service"
                && matches!(
                    reply.status.to_ascii_uppercase().as_str(),
                    "SERVING" | "OK" | "READY"
                ),
            "channeld service health unavailable"
        );
        Ok(())
    }

    pub async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> Result<ForwardFeishuCallbackReply> {
        let mut request = tonic::Request::new(request);
        *request.metadata_mut() = self.bridge_metadata()?;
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
        let metadata = self.bridge_metadata()?;
        tokio::time::timeout(
            self.request_timeout,
            zen_agent_client::submit_ingress_with_service_client(
                &mut self.inner,
                request,
                metadata,
            ),
        )
        .await
        .context("channeld service bridge request timed out")?
        .context("channeld service bridge submit_ingress failed")
    }

    pub async fn submit_channel_ingress(
        &mut self,
        request: SubmitChannelIngressRequest,
    ) -> Result<SubmitChannelIngressReply> {
        let mut request = tonic::Request::new(request);
        *request.metadata_mut() = self.bridge_metadata()?;
        let response = tokio::time::timeout(
            self.request_timeout,
            self.inner.submit_channel_ingress(request),
        )
        .await
        .context("channeld service bridge request timed out")?
        .context("channeld service bridge submit_channel_ingress failed")?;
        Ok(response.into_inner())
    }

    fn bridge_metadata(&self) -> Result<tonic::metadata::MetadataMap> {
        let reference = self
            .channel_bridge_secret_ref
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("channel bridge credential required"))?;
        // Resolve for every RPC so a live client observes credential rotation.
        let mut credential: tonic::metadata::MetadataValue<_> = bridge_credential(reference)?
            .parse()
            .map_err(|_| anyhow::anyhow!("channel bridge credential invalid"))?;
        credential.set_sensitive(true);
        let mut metadata = tonic::metadata::MetadataMap::new();
        metadata.insert("x-zen-channel-bridge", credential);
        Ok(metadata)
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
        .ok_or_else(|| anyhow::anyhow!("channel bridge credential unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn v024_t41_bridge_metadata_is_required_and_redacted() -> Result<()> {
        let key = format!("T41_CLIENT_{}", std::process::id());
        let first = "t41-client-credential-with-at-least-32-bytes";
        let second = "t41-client-rotated-credential-at-least-32-bytes";
        let mut client = ChanneldServiceClient {
            inner: ChannelControlClient::new(
                Endpoint::from_static("http://127.0.0.1:9").connect_lazy(),
            ),
            health: HealthControlClient::new(
                Endpoint::from_static("http://127.0.0.1:9").connect_lazy(),
            ),
            request_timeout: Duration::from_millis(50),
            channel_bridge_secret_ref: None,
        };
        assert!(client.bridge_metadata().is_err());
        client.channel_bridge_secret_ref = Some(format!("env:{key}"));
        for secret in [first, second] {
            std::env::set_var(&key, secret);
            let metadata = client.bridge_metadata()?;
            assert_eq!(metadata.get_all("x-zen-channel-bridge").iter().count(), 1);
            assert!(metadata.get("authorization").is_none());
            let value = metadata.get("x-zen-channel-bridge").unwrap();
            assert!(value.is_sensitive());
            assert!(value.to_str()? == secret);
            assert!(!format!("{metadata:?}").contains(secret));
            assert!(!format!("{client:?}").contains(secret));
        }
        std::env::remove_var(&key);
        let summary = classify_bridge_error(&client.bridge_metadata().unwrap_err());
        assert!(!serde_json::to_string(&summary)?.contains(first));
        Ok(())
    }
}
