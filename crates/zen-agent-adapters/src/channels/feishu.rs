use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use serde_json::json;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use zen_agent_domain::EgressEvent;
use zen_agent_domain::{FeishuChannelReadinessState, FeishuChannelReasonCode};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelStreamAbandonRequest,
    ChannelStreamDeliveryPort, ChannelStreamDraftRequest, ChannelStreamDraftResult,
    ChannelStreamFinalizeRequest, ChannelStreamUpdateRequest, DraftHandle,
    FeishuOutboundTransportPort, FeishuSendTextRequest, FeishuSendTextResult,
    FeishuTransportCheckRequest, FeishuTransportCheckResult, NormalizedChannelInbound,
    OutboundChannelMessage, CHANNEL_STREAM_DELIVERY_REDACTION_MARKER,
};

#[derive(Debug, Clone)]
pub struct FeishuChannelAdapter {
    adapter_id: String,
}

impl FeishuChannelAdapter {
    pub fn new(adapter_id: impl Into<String>) -> Self {
        Self {
            adapter_id: adapter_id.into(),
        }
    }
}

#[async_trait]
impl ChannelAdapterPort for FeishuChannelAdapter {
    async fn normalize_inbound(&self, payload_json: String) -> Result<NormalizedChannelInbound> {
        let payload: serde_json::Value = serde_json::from_str(&payload_json)?;
        Ok(NormalizedChannelInbound {
            external_message_id: required_string(&payload, "message_id")?,
            external_thread_id: required_string(&payload, "chat_id")?,
            external_user_id: required_string(&payload, "sender_id")?,
            text: required_string(&payload, "text")?,
            attachments_json: "[]".to_owned(),
        })
    }

    async fn render_outbound(&self, event: &EgressEvent) -> Result<OutboundChannelMessage> {
        if event.body_text.contains("simulate:render-failure") {
            return Err(anyhow!("render failed: simulated adapter failure"));
        }
        Ok(OutboundChannelMessage {
            external_thread_id: event.thread_binding_id.0.to_string(),
            body_text: event.body_text.clone(),
            payload_json: json!({
                "adapter_id": self.adapter_id,
                "message_type": "text",
                "text": event.body_text,
            })
            .to_string(),
        })
    }

    async fn test_channel(&self) -> Result<ChannelAdapterTestResult> {
        Ok(ChannelAdapterTestResult {
            adapter_id: self.adapter_id.clone(),
            status: "CONTRACT_READY".to_owned(),
            details: "no-network Feishu adapter contract ready".to_owned(),
        })
    }
}

fn required_string(payload: &serde_json::Value, key: &str) -> Result<String> {
    payload
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!("Feishu payload missing {key}"))
}

#[async_trait]
pub trait FeishuOutboundSecretResolverPort: Clone + Send + Sync + 'static {
    async fn resolve_app_secret(&self, secret_ref: &str) -> Result<String>;
}

#[derive(Debug, Clone, Default)]
pub struct StaticFeishuOutboundSecretResolver {
    app_secrets: HashMap<String, String>,
}

impl StaticFeishuOutboundSecretResolver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_app_secret(
        mut self,
        secret_ref: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        self.app_secrets.insert(secret_ref.into(), value.into());
        self
    }
}

#[async_trait]
impl FeishuOutboundSecretResolverPort for StaticFeishuOutboundSecretResolver {
    async fn resolve_app_secret(&self, secret_ref: &str) -> Result<String> {
        self.app_secrets
            .get(secret_ref)
            .cloned()
            .ok_or_else(|| anyhow!("missing Feishu app secret"))
    }
}

#[derive(Debug, Clone)]
pub struct EnvFeishuOutboundSecretResolver;

#[async_trait]
impl FeishuOutboundSecretResolverPort for EnvFeishuOutboundSecretResolver {
    async fn resolve_app_secret(&self, secret_ref: &str) -> Result<String> {
        let env_key = secret_ref.strip_prefix("env:").unwrap_or(secret_ref).trim();
        if env_key.is_empty() {
            return Err(anyhow!("missing Feishu app secret ref"));
        }
        std::env::var(env_key).map_err(|_| anyhow!("missing Feishu app secret"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuHttpRequest {
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
    pub json_body: Value,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuHttpResponse {
    pub status: u16,
    pub body: String,
}

impl FeishuHttpResponse {
    pub fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            body: body.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeishuHttpFailure {
    Timeout,
    Network,
}

#[async_trait]
pub trait FeishuHttpClientPort: Clone + Send + Sync + 'static {
    async fn request_json(
        &self,
        request: FeishuHttpRequest,
    ) -> Result<FeishuHttpResponse, FeishuHttpFailure>;

    async fn post_json(
        &self,
        request: FeishuHttpRequest,
    ) -> Result<FeishuHttpResponse, FeishuHttpFailure> {
        self.request_json(request).await
    }

    fn calls(&self) -> Vec<FeishuHttpRequest>;
}

#[derive(Debug, Clone)]
pub struct BoundedFeishuHttpClient {
    client: reqwest::Client,
}

impl BoundedFeishuHttpClient {
    pub fn new() -> Result<Self> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .build()
            .context("failed to build Feishu HTTP client")?;
        Ok(Self { client })
    }
}

#[async_trait]
impl FeishuHttpClientPort for BoundedFeishuHttpClient {
    async fn request_json(
        &self,
        request: FeishuHttpRequest,
    ) -> Result<FeishuHttpResponse, FeishuHttpFailure> {
        let url = format!("https://open.feishu.cn{}", request.path);
        let method = match request.method.as_str() {
            "POST" => reqwest::Method::POST,
            "PATCH" => reqwest::Method::PATCH,
            "DELETE" => reqwest::Method::DELETE,
            _ => reqwest::Method::POST,
        };
        let mut builder = self
            .client
            .request(method, url)
            .timeout(std::time::Duration::from_millis(request.timeout_ms))
            .json(&request.json_body);
        if let Some(authorization) = request.authorization {
            builder = builder.header(reqwest::header::AUTHORIZATION, authorization);
        }
        let response = builder.send().await.map_err(map_feishu_reqwest_error)?;
        let status = response.status().as_u16();
        let body = response.text().await.map_err(map_feishu_reqwest_error)?;
        Ok(FeishuHttpResponse { status, body })
    }

    fn calls(&self) -> Vec<FeishuHttpRequest> {
        Vec::new()
    }
}

fn map_feishu_reqwest_error(error: reqwest::Error) -> FeishuHttpFailure {
    if error.is_timeout() {
        FeishuHttpFailure::Timeout
    } else {
        FeishuHttpFailure::Network
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScriptedFeishuHttpClient {
    state: Arc<Mutex<ScriptedFeishuHttpState>>,
}

#[derive(Debug, Default)]
struct ScriptedFeishuHttpState {
    calls: Vec<FeishuHttpRequest>,
    outcomes: VecDeque<Result<FeishuHttpResponse, FeishuHttpFailure>>,
}

impl ScriptedFeishuHttpClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_response(self, response: FeishuHttpResponse) -> Self {
        self.state.lock().unwrap().outcomes.push_back(Ok(response));
        self
    }

    pub fn push_failure(self, failure: FeishuHttpFailure) -> Self {
        self.state.lock().unwrap().outcomes.push_back(Err(failure));
        self
    }
}

#[async_trait]
impl FeishuHttpClientPort for ScriptedFeishuHttpClient {
    async fn request_json(
        &self,
        request: FeishuHttpRequest,
    ) -> Result<FeishuHttpResponse, FeishuHttpFailure> {
        let mut state = self.state.lock().unwrap();
        state.calls.push(request);
        state
            .outcomes
            .pop_front()
            .unwrap_or_else(|| Err(FeishuHttpFailure::Network))
    }

    fn calls(&self) -> Vec<FeishuHttpRequest> {
        self.state.lock().unwrap().calls.clone()
    }
}

#[derive(Debug, Clone)]
pub struct FeishuOutboundTransport<R, H> {
    resolver: R,
    http: H,
    tenant_token_cache: Arc<Mutex<Option<String>>>,
}

impl<R, H> FeishuOutboundTransport<R, H>
where
    R: FeishuOutboundSecretResolverPort,
    H: FeishuHttpClientPort,
{
    pub fn new(resolver: R, http: H) -> Self {
        Self {
            resolver,
            http,
            tenant_token_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_http(self, http: H) -> Self {
        Self {
            resolver: self.resolver,
            http,
            tenant_token_cache: self.tenant_token_cache,
        }
    }

    pub fn http_calls(&self) -> Vec<FeishuHttpRequest> {
        self.http.calls()
    }
}

#[async_trait]
impl<R, H> FeishuOutboundTransportPort for FeishuOutboundTransport<R, H>
where
    R: FeishuOutboundSecretResolverPort,
    H: FeishuHttpClientPort,
{
    async fn check_transport(
        &self,
        request: FeishuTransportCheckRequest,
    ) -> Result<FeishuTransportCheckResult> {
        let token = self
            .resolve_tenant_token(&request.config, request.timeout_ms)
            .await;
        let (state, reason_code, message) = match token {
            Ok(_) => (
                FeishuChannelReadinessState::Ready,
                FeishuChannelReasonCode::DeliveryReady,
                Some("transport check ready".to_owned()),
            ),
            Err(reason_code) => (
                FeishuChannelReadinessState::Warning,
                reason_code,
                Some("check failed".to_owned()),
            ),
        };

        Ok(FeishuTransportCheckResult {
            adapter_id: request.adapter_id,
            state,
            reason_code,
            endpoint_host_summary: request.config.base_url_host_summary,
            credential_ref_summary: vec!["app secret ref:present".to_owned()],
            trust_posture: "allowed".to_owned(),
            network_egress_posture: "allowed".to_owned(),
            redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
            message,
            checked_at: request.checked_at,
        })
    }

    async fn send_text(&self, request: FeishuSendTextRequest) -> Result<FeishuSendTextResult> {
        let token = match self
            .resolve_tenant_token(&request.config, request.timeout_ms)
            .await
        {
            Ok(token) => token,
            Err(reason_code) => {
                let retryable = matches!(
                    reason_code,
                    FeishuChannelReasonCode::DeliveryTimeout
                        | FeishuChannelReasonCode::DeliveryHttpFailed
                        | FeishuChannelReasonCode::DeliveryRateLimited
                );
                return Ok(send_result(
                    request.adapter_id,
                    reason_code,
                    retryable,
                    None,
                    None,
                ));
            }
        };
        let content = json!({ "text": request.text }).to_string();
        let payload = json!({
            "receive_id": request.receive_id,
            "msg_type": "text",
            "content": content,
        });
        let payload_hash = sha256_summary(payload.to_string().as_bytes());
        let response = self
            .http
            .post_json(FeishuHttpRequest {
                method: "POST".to_owned(),
                path: format!(
                    "/open-apis/im/v1/messages?receive_id_type={}",
                    request.receive_id_type
                ),
                authorization: Some(format!("Bearer {token}")),
                json_body: payload,
                timeout_ms: request.timeout_ms,
            })
            .await;

        match response {
            Ok(response) => Ok(normalize_send_response(
                request.adapter_id,
                response,
                Some(payload_hash),
            )),
            Err(FeishuHttpFailure::Timeout) => Ok(send_result(
                request.adapter_id,
                FeishuChannelReasonCode::DeliveryTimeout,
                true,
                None,
                Some(payload_hash),
            )),
            Err(FeishuHttpFailure::Network) => Ok(send_result(
                request.adapter_id,
                FeishuChannelReasonCode::DeliveryHttpFailed,
                true,
                None,
                Some(payload_hash),
            )),
        }
    }
}

#[async_trait]
impl<R, H> ChannelStreamDeliveryPort for FeishuOutboundTransport<R, H>
where
    R: FeishuOutboundSecretResolverPort,
    H: FeishuHttpClientPort,
{
    async fn send_draft(
        &self,
        request: ChannelStreamDraftRequest,
    ) -> Result<ChannelStreamDraftResult> {
        let config = feishu_stream_config(&request.adapter_id);
        let token = self
            .resolve_tenant_token(&config, request.timeout_ms)
            .await
            .map_err(|reason| anyhow!("channel.stream.feishu.token_unavailable:{reason:?}"))?;
        let content = json!({ "text": request.text }).to_string();
        let payload = json!({
            "receive_id": request.external_thread_id,
            "msg_type": "text",
            "content": content,
        });
        let payload_hash = sha256_summary(payload.to_string().as_bytes());
        let response = self
            .http
            .request_json(FeishuHttpRequest {
                method: "POST".to_owned(),
                path: format!(
                    "/open-apis/im/v1/messages?receive_id_type={}",
                    request.receive_id_type
                ),
                authorization: Some(format!("Bearer {token}")),
                json_body: payload,
                timeout_ms: request.timeout_ms,
            })
            .await
            .map_err(|failure| anyhow!("channel.stream.feishu.draft_http_failed:{failure:?}"))?;
        let provider_id = normalize_stream_response(response)
            .map_err(|reason| anyhow!("channel.stream.feishu.draft_rejected:{reason:?}"))?;
        if provider_id.is_empty() {
            return Err(anyhow!(
                "channel.stream.feishu.draft_rejected:{:?}",
                FeishuChannelReasonCode::DeliverySchemaMismatch
            ));
        }

        Ok(ChannelStreamDraftResult {
            adapter_id: request.adapter_id.clone(),
            handle: DraftHandle::new(
                request.adapter_id,
                request.thread_binding_id,
                request.external_thread_id,
                provider_id.clone(),
            ),
            provider_message_id_summary: Some(summarize_message_id(&provider_id)),
            adapter_payload_hash: payload_hash,
            redaction_marker: CHANNEL_STREAM_DELIVERY_REDACTION_MARKER.to_owned(),
            message: Some("redacted Feishu stream draft result".to_owned()),
        })
    }

    async fn update_draft(&self, request: ChannelStreamUpdateRequest) -> Result<()> {
        patch_feishu_draft(
            self,
            request.handle.adapter_id(),
            request.handle.provider_draft_id(),
            request.text,
            request.timeout_ms,
        )
        .await
    }

    async fn finalize_draft(&self, request: ChannelStreamFinalizeRequest) -> Result<()> {
        patch_feishu_draft(
            self,
            request.handle.adapter_id(),
            request.handle.provider_draft_id(),
            request.text,
            request.timeout_ms,
        )
        .await
    }

    async fn abandon_draft(&self, request: ChannelStreamAbandonRequest) -> Result<()> {
        let config = feishu_stream_config(request.handle.adapter_id());
        let token = self
            .resolve_tenant_token(&config, request.timeout_ms)
            .await
            .map_err(|reason| anyhow!("channel.stream.feishu.token_unavailable:{reason:?}"))?;
        let response = self
            .http
            .request_json(FeishuHttpRequest {
                method: "DELETE".to_owned(),
                path: format!(
                    "/open-apis/im/v1/messages/{}",
                    request.handle.provider_draft_id()
                ),
                authorization: Some(format!("Bearer {token}")),
                json_body: json!({}),
                timeout_ms: request.timeout_ms,
            })
            .await
            .map_err(|failure| anyhow!("channel.stream.feishu.abandon_http_failed:{failure:?}"))?;
        normalize_stream_response(response)
            .map(|_| ())
            .map_err(|reason| anyhow!("channel.stream.feishu.abandon_rejected:{reason:?}"))
    }
}

impl<R, H> FeishuOutboundTransport<R, H>
where
    R: FeishuOutboundSecretResolverPort,
    H: FeishuHttpClientPort,
{
    async fn resolve_tenant_token(
        &self,
        config: &zen_agent_domain::FeishuChannelConfig,
        timeout_ms: u64,
    ) -> std::result::Result<String, FeishuChannelReasonCode> {
        if let Some(token) = self.tenant_token_cache.lock().unwrap().clone() {
            return Ok(token);
        }
        let app_secret = self
            .resolver
            .resolve_app_secret(&config.app_secret_ref)
            .await
            .map_err(|_| FeishuChannelReasonCode::CredentialMissing)?;
        let response = self
            .http
            .post_json(FeishuHttpRequest {
                method: "POST".to_owned(),
                path: "/open-apis/auth/v3/tenant_access_token/internal".to_owned(),
                authorization: None,
                json_body: json!({
                    "app_id": config.app_id_summary,
                    "app_secret": app_secret,
                }),
                timeout_ms,
            })
            .await
            .map_err(|failure| match failure {
                FeishuHttpFailure::Timeout => FeishuChannelReasonCode::DeliveryTimeout,
                FeishuHttpFailure::Network => FeishuChannelReasonCode::DeliveryHttpFailed,
            })?;

        if response.status == 401 || response.status == 403 {
            return Err(FeishuChannelReasonCode::DeliveryAuthRejected);
        }
        let body: Value = serde_json::from_str(&response.body)
            .map_err(|_| FeishuChannelReasonCode::DeliverySchemaMismatch)?;
        if body.get("code").and_then(Value::as_i64).unwrap_or(-1) != 0 {
            return Err(FeishuChannelReasonCode::DeliveryAuthRejected);
        }
        let token = body
            .get("tenant_access_token")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or(FeishuChannelReasonCode::DeliverySchemaMismatch)?;
        *self.tenant_token_cache.lock().unwrap() = Some(token.clone());
        Ok(token)
    }
}

async fn patch_feishu_draft<R, H>(
    transport: &FeishuOutboundTransport<R, H>,
    adapter_id: &str,
    provider_draft_id: &str,
    text: String,
    timeout_ms: u64,
) -> Result<()>
where
    R: FeishuOutboundSecretResolverPort,
    H: FeishuHttpClientPort,
{
    let config = feishu_stream_config(adapter_id);
    let token = transport
        .resolve_tenant_token(&config, timeout_ms)
        .await
        .map_err(|reason| anyhow!("channel.stream.feishu.token_unavailable:{reason:?}"))?;
    let payload = json!({
        "content": json!({ "text": text }).to_string(),
    });
    let response = transport
        .http
        .request_json(FeishuHttpRequest {
            method: "PATCH".to_owned(),
            path: format!("/open-apis/im/v1/messages/{provider_draft_id}"),
            authorization: Some(format!("Bearer {token}")),
            json_body: payload,
            timeout_ms,
        })
        .await
        .map_err(|failure| anyhow!("channel.stream.feishu.update_http_failed:{failure:?}"))?;
    normalize_stream_response(response)
        .map(|_| ())
        .map_err(|reason| anyhow!("channel.stream.feishu.update_rejected:{reason:?}"))
}

fn feishu_stream_config(adapter_id: &str) -> zen_agent_domain::FeishuChannelConfig {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        FeishuCallbackEventMode, FeishuChannelConfigId, FeishuChannelReadinessState,
    };

    let now = OffsetDateTime::now_utc();
    zen_agent_domain::FeishuChannelConfig {
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:***prod".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: None,
        encrypted_callback_enabled: false,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust.channel.feishu.egress".to_owned()),
        trust_policy_ref: Some("trust.channel.feishu.source".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

fn normalize_stream_response(response: FeishuHttpResponse) -> Result<String, FeishuChannelReasonCode> {
    if response.status == 401 {
        return Err(FeishuChannelReasonCode::DeliveryAuthRejected);
    }
    if response.status == 403 {
        return Err(FeishuChannelReasonCode::DeliveryPermissionMissing);
    }
    if response.status == 429 {
        return Err(FeishuChannelReasonCode::DeliveryRateLimited);
    }
    if response.status >= 500 {
        return Err(FeishuChannelReasonCode::DeliveryHttpFailed);
    }

    let body: Value = serde_json::from_str(&response.body)
        .map_err(|_| FeishuChannelReasonCode::DeliverySchemaMismatch)?;
    if body.get("code").and_then(Value::as_i64).unwrap_or(-1) != 0 {
        return Err(FeishuChannelReasonCode::DeliveryHttpFailed);
    }

    Ok(body
        .get("data")
        .and_then(|data| data.get("message_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned())
}

fn normalize_send_response(
    adapter_id: String,
    response: FeishuHttpResponse,
    payload_hash: Option<String>,
) -> FeishuSendTextResult {
    if response.status == 401 {
        return send_result(
            adapter_id,
            FeishuChannelReasonCode::DeliveryAuthRejected,
            false,
            None,
            payload_hash,
        );
    }
    if response.status == 403 {
        return send_result(
            adapter_id,
            FeishuChannelReasonCode::DeliveryPermissionMissing,
            false,
            None,
            payload_hash,
        );
    }
    if response.status == 429 {
        return send_result(
            adapter_id,
            FeishuChannelReasonCode::DeliveryRateLimited,
            true,
            None,
            payload_hash,
        );
    }
    if response.status >= 500 {
        return send_result(
            adapter_id,
            FeishuChannelReasonCode::DeliveryHttpFailed,
            true,
            None,
            payload_hash,
        );
    }

    let Ok(body) = serde_json::from_str::<Value>(&response.body) else {
        return send_result(
            adapter_id,
            FeishuChannelReasonCode::DeliverySchemaMismatch,
            false,
            None,
            payload_hash,
        );
    };
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(-1);
    if code == 0 {
        if let Some(message_id) = body
            .get("data")
            .and_then(|data| data.get("message_id"))
            .and_then(Value::as_str)
        {
            return send_result(
                adapter_id,
                FeishuChannelReasonCode::DeliveryReady,
                false,
                Some(summarize_message_id(message_id)),
                payload_hash,
            );
        }
        return send_result(
            adapter_id,
            FeishuChannelReasonCode::DeliverySchemaMismatch,
            false,
            None,
            payload_hash,
        );
    }
    send_result(
        adapter_id,
        FeishuChannelReasonCode::DeliveryHttpFailed,
        response.status >= 500,
        None,
        payload_hash,
    )
}

fn send_result(
    adapter_id: String,
    reason_code: FeishuChannelReasonCode,
    retryable: bool,
    provider_message_id_summary: Option<String>,
    adapter_payload_hash: Option<String>,
) -> FeishuSendTextResult {
    FeishuSendTextResult {
        adapter_id,
        state: if reason_code == FeishuChannelReasonCode::DeliveryReady {
            FeishuChannelReadinessState::Ready
        } else {
            FeishuChannelReadinessState::Warning
        },
        reason_code,
        retryable,
        provider_message_id_summary,
        adapter_payload_hash: adapter_payload_hash.unwrap_or_else(|| {
            "sha256:0000000000000000000000000000000000000000000000000000000000000000".to_owned()
        }),
        redaction_marker: "redacted:feishu-send-text:v1".to_owned(),
        message: Some("redacted Feishu outbound result".to_owned()),
    }
}

fn summarize_message_id(message_id: &str) -> String {
    let suffix = message_id
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    format!("om:***{suffix}")
}

fn sha256_summary(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    format!("sha256:{digest:x}")
}
