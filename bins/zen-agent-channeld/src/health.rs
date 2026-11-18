use crate::config::ChanneldConfig;
use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChanneldHealthSnapshot {
    pub process: String,
    pub health_endpoint_kind: String,
    pub service_grpc_endpoint: String,
    pub service_connection_state: String,
    pub feishu_webhook_enabled: bool,
    pub feishu_webhook_adapter_id: String,
    pub feishu_webhook_listen_addr: String,
    pub feishu_webhook_path: String,
    pub email_poll_enabled: bool,
    pub email_poll_adapter_id: String,
    pub email_poll_interval_ms: u64,
    pub email_poll_batch_limit: usize,
    pub email_poll_checkpoint_path_configured: bool,
    pub health_enabled: bool,
    pub health_listen_addr: String,
    pub listener_state: String,
    pub poll_state: String,
    pub last_error_reason_code: Option<String>,
    pub email_checkpoint_cursor_summary: Option<String>,
    pub shutdown_requested: bool,
}

impl ChanneldHealthSnapshot {
    pub fn from_config(config: &ChanneldConfig) -> Self {
        Self {
            process: "zen-agent-channeld".to_owned(),
            health_endpoint_kind: "loopback_http".to_owned(),
            service_grpc_endpoint: config.service.grpc_endpoint.clone(),
            service_connection_state: "not_started".to_owned(),
            feishu_webhook_enabled: config.feishu_webhook.enabled,
            feishu_webhook_adapter_id: config.feishu_webhook.adapter_id.clone(),
            feishu_webhook_listen_addr: config.feishu_webhook.listen_addr.clone(),
            feishu_webhook_path: config.feishu_webhook.path.clone(),
            email_poll_enabled: config.email_poll.enabled,
            email_poll_adapter_id: config.email_poll.adapter_id.clone(),
            email_poll_interval_ms: config.email_poll.interval_ms,
            email_poll_batch_limit: config.email_poll.batch_limit,
            email_poll_checkpoint_path_configured: config.email_poll.checkpoint_path.is_some(),
            health_enabled: config.health.enabled,
            health_listen_addr: config.health.listen_addr.clone(),
            listener_state: "not_started".to_owned(),
            poll_state: "not_started".to_owned(),
            last_error_reason_code: None,
            email_checkpoint_cursor_summary: None,
            shutdown_requested: false,
        }
    }

    pub fn redacted_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }
}

pub(crate) type SharedRuntimeState =
    std::sync::Arc<tokio::sync::RwLock<crate::supervision::ChanneldRuntimeState>>;

pub(crate) fn live_health_router(
    config: std::sync::Arc<ChanneldConfig>,
    state: SharedRuntimeState,
) -> axum::Router {
    use axum::{extract::State, http::StatusCode, routing::get, Json};
    async fn handler(
        State((config, state)): State<(std::sync::Arc<ChanneldConfig>, SharedRuntimeState)>,
    ) -> (StatusCode, Json<ChanneldHealthSnapshot>) {
        let snapshot = crate::supervision::snapshot_from_runtime(&config, &*state.read().await);
        let ready = !snapshot.shutdown_requested
            && (!snapshot.feishu_webhook_enabled
                || (snapshot.listener_state == "running"
                    && snapshot.service_connection_state == "connected"))
            && (!snapshot.email_poll_enabled || snapshot.poll_state == "running");
        (
            if ready {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            Json(snapshot),
        )
    }
    axum::Router::new()
        .route("/health", get(handler))
        .route("/healthz", get(handler))
        .with_state((config, state))
}
