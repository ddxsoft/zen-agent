use crate::client::{classify_bridge_error, ChanneldServiceClient};
use crate::config::FeishuWebhookConfig;
use async_trait::async_trait;
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::Mutex;
use zen_agent_proto::control::{ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest};

pub const CHANNELD_FEISHU_WEBHOOK_REDACTION_MARKER: &str = "redacted:channeld-feishu-webhook:v1";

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
        x_lark_request_timestamp: headers.x_lark_request_timestamp.clone().unwrap_or_default(),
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

pub fn feishu_webhook_router<C>(config: FeishuWebhookConfig, client: C) -> axum::Router
where
    C: FeishuCallbackForwarder + Send + 'static,
{
    use axum::{body::Bytes, extract::State, http::HeaderMap, response::Response, routing::post};

    struct WebhookState<C> {
        config: FeishuWebhookConfig,
        client: Arc<Mutex<C>>,
    }

    impl<C> Clone for WebhookState<C> {
        fn clone(&self) -> Self {
            Self {
                config: self.config.clone(),
                client: self.client.clone(),
            }
        }
    }

    async fn handler<C>(
        State(state): State<WebhookState<C>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response
    where
        C: FeishuCallbackForwarder + Send + 'static,
    {
        // Capture before waiting for another callback's forwarder lock.
        let received_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .expect("UTC arrival time is RFC3339 representable");
        let mapped = FeishuWebhookHeaders {
            x_lark_request_timestamp: headers
                .get("x-lark-request-timestamp")
                .and_then(|value| value.to_str().ok())
                .map(ToOwned::to_owned),
            x_lark_request_nonce: headers
                .get("x-lark-request-nonce")
                .and_then(|value| value.to_str().ok())
                .map(ToOwned::to_owned),
            x_lark_signature: headers
                .get("x-lark-signature")
                .and_then(|value| value.to_str().ok())
                .map(ToOwned::to_owned),
        };
        let mut client = state.client.lock().await;
        let outcome = forward_feishu_webhook_once(
            &state.config,
            mapped,
            body.to_vec(),
            received_at,
            "remote:***redacted".to_owned(),
            &mut *client,
        )
        .await;
        Response::builder()
            .status(outcome.http_status)
            .body(axum::body::Body::from(outcome.response_body))
            .expect("valid channeld feishu response")
    }

    let path = config.path.clone();
    axum::Router::new()
        .route(&path, post(handler::<C>))
        .with_state(WebhookState {
            config,
            client: Arc::new(Mutex::new(client)),
        })
}

pub async fn serve_feishu_webhook_until_shutdown<C, Shutdown>(
    config: FeishuWebhookConfig,
    client: C,
    shutdown: Shutdown,
) -> anyhow::Result<()>
where
    C: FeishuCallbackForwarder + Send + 'static,
    Shutdown: std::future::Future<Output = ()> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind(&config.listen_addr).await?;
    let app = feishu_webhook_router(config, client);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}
