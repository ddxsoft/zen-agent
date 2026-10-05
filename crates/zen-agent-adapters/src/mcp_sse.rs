use crate::mcp_protocol::{
    build_mcp_json_rpc_notification, build_mcp_json_rpc_request, extract_mcp_response,
    map_mcp_resource_read_result, map_mcp_resources_list_result, map_mcp_tool_call_result,
    map_mcp_tools_list_result, mcp_initialize_params, negotiate_mcp_initialize,
    McpNegotiatedCapabilities,
};
use crate::{
    mcp_auth::resolve_mcp_request_headers,
    mcp_pagination::CatalogPageBudget,
    mcp_sse_parser::{SseEvent, SseParser},
    LocalCredentialPool, McpHeaderBinding,
};
use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use reqwest::Url;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinHandle};
use zen_agent_ports::{
    CredentialPoolPort, McpClientPort, McpConnectionStatus, McpInitializeRequest,
    McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest,
    McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSseServerConfig {
    pub server_id: String,
    pub endpoint_url: String,
    pub credential_ref: Option<String>,
    pub header_ref_names: Vec<String>,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub max_response_bytes: u64,
}
type PendingReplies =
    Arc<Mutex<BTreeMap<u64, oneshot::Sender<std::result::Result<Value, String>>>>>;
struct SseSession {
    endpoint: String,
    next_id: AtomicU64,
    pending: PendingReplies,
    closed: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    capabilities: Mutex<Option<McpNegotiatedCapabilities>>,
    receiver: Mutex<Option<JoinHandle<()>>>,
}
impl SseSession {
    fn stop(&self, reason: &str) {
        self.closed.store(true, Ordering::SeqCst);
        *self.failure.lock().expect("sse failure") = Some(reason.into());
        if let Some(task) = self.receiver.lock().expect("sse receiver").take() {
            task.abort();
        }
        for (_, reply) in std::mem::take(&mut *self.pending.lock().expect("sse pending")) {
            let _ = reply.send(Err(reason.into()));
        }
    }
}
impl Drop for SseSession {
    fn drop(&mut self) {
        self.stop("mcp.sse.stream_closed");
    }
}
struct PendingRequest {
    session: Arc<SseSession>,
    id: u64,
}
impl Drop for PendingRequest {
    fn drop(&mut self) {
        let removed = self
            .session
            .pending
            .lock()
            .expect("sse pending")
            .remove(&self.id)
            .is_some();
        if removed {
            self.session.stop("mcp.sse.request_cancelled");
        }
    }
}
#[derive(Clone)]
pub struct McpSseClient {
    configs: Arc<BTreeMap<String, McpSseServerConfig>>,
    clients: Arc<BTreeMap<String, reqwest::Client>>,
    statuses: Arc<Mutex<BTreeMap<String, McpConnectionStatus>>>,
    sessions: Arc<Mutex<BTreeMap<String, Arc<SseSession>>>>,
    gates: Arc<BTreeMap<String, tokio::sync::Mutex<()>>>,
    credential_pool: Arc<dyn CredentialPoolPort>,
    bindings: Arc<BTreeMap<String, Vec<McpHeaderBinding>>>,
}
impl McpSseClient {
    pub fn new(configs: Vec<McpSseServerConfig>) -> Result<Self> {
        Self::new_with_credentials(
            configs,
            Arc::new(LocalCredentialPool::empty()),
            BTreeMap::new(),
        )
    }
    pub fn new_with_credentials(
        configs: Vec<McpSseServerConfig>,
        credential_pool: Arc<dyn CredentialPoolPort>,
        mut bindings: BTreeMap<String, Vec<McpHeaderBinding>>,
    ) -> Result<Self> {
        let mut clients = BTreeMap::new();
        let mut gates = BTreeMap::new();
        let mut indexed = BTreeMap::new();
        for config in configs {
            ensure!(
                config.connect_timeout_secs > 0
                    && config.request_timeout_secs > 0
                    && config.max_response_bytes > 0,
                "mcp.config.invalid_timeout_or_bound"
            );
            validate_sse_endpoint(&config.endpoint_url)?;
            if !bindings.contains_key(&config.server_id) {
                let legacy = match &config.credential_ref {
                    Some(reference) => {
                        ensure!(
                            !config.header_ref_names.is_empty(),
                            "mcp.operator.credential.missing"
                        );
                        config
                            .header_ref_names
                            .iter()
                            .map(|name| McpHeaderBinding {
                                name: name.clone(),
                                credential_ref: reference.clone(),
                                value_format: if name.eq_ignore_ascii_case("Authorization") {
                                    "bearer"
                                } else {
                                    "raw"
                                }
                                .into(),
                            })
                            .collect()
                    }
                    None => {
                        ensure!(
                            config.header_ref_names.is_empty(),
                            "mcp.operator.credential.missing"
                        );
                        vec![]
                    }
                };
                bindings.insert(config.server_id.clone(), legacy);
            }
            // A total request timeout would terminate the persistent GET stream.
            clients.insert(
                config.server_id.clone(),
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(config.connect_timeout_secs))
                    .build()?,
            );
            gates.insert(config.server_id.clone(), tokio::sync::Mutex::new(()));
            ensure!(
                indexed.insert(config.server_id.clone(), config).is_none(),
                "mcp.config.duplicate_server"
            );
        }
        Ok(Self {
            configs: Arc::new(indexed),
            clients: Arc::new(clients),
            statuses: Arc::new(Mutex::new(BTreeMap::new())),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
            gates: Arc::new(gates),
            credential_pool,
            bindings: Arc::new(bindings),
        })
    }
    fn config(&self, id: &str) -> Result<&McpSseServerConfig> {
        self.configs
            .get(id)
            .ok_or_else(|| anyhow!("unknown MCP server: {id}"))
    }
    fn gate(&self, id: &str) -> Result<&tokio::sync::Mutex<()>> {
        self.gates
            .get(id)
            .ok_or_else(|| anyhow!("unknown MCP server: {id}"))
    }
    fn timeout(&self, id: &str) -> Result<Duration> {
        Ok(Duration::from_secs(self.config(id)?.request_timeout_secs))
    }
    fn status(&self, id: &str) -> Result<McpConnectionStatus> {
        self.config(id)?;
        let mut status = self
            .statuses
            .lock()
            .expect("sse status")
            .get(id)
            .cloned()
            .unwrap_or_else(|| McpConnectionStatus {
                server_id: id.into(),
                state: "not_started".into(),
                message: "not initialized".into(),
            });
        if let Ok(session) = self.session(id) {
            if session.closed.load(Ordering::SeqCst) {
                status.state = "degraded".into();
                status.message = session
                    .failure
                    .lock()
                    .expect("sse failure")
                    .clone()
                    .unwrap_or_else(|| "mcp.sse.stream_closed".into());
            }
        }
        Ok(status)
    }
    fn session(&self, id: &str) -> Result<Arc<SseSession>> {
        self.sessions
            .lock()
            .expect("sse sessions")
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("mcp.sse.session_missing"))
    }
    fn capabilities(&self, id: &str) -> Result<McpNegotiatedCapabilities> {
        ensure!(
            self.status(id)?.state == "ready",
            "MCP server is not initialized"
        );
        let session = self.session(id)?;
        if session.closed.load(Ordering::SeqCst) {
            return Err(anyhow!(session
                .failure
                .lock()
                .expect("sse failure")
                .clone()
                .unwrap_or_else(|| "mcp.sse.stream_closed".into())));
        }
        let caps = session
            .capabilities
            .lock()
            .expect("sse capabilities")
            .clone()
            .ok_or_else(|| anyhow!("MCP server is not initialized"))?;
        Ok(caps)
    }
    async fn headers(&self, id: &str) -> Result<reqwest::header::HeaderMap> {
        resolve_mcp_request_headers(self.credential_pool.as_ref(), &self.bindings[id]).await
    }
    async fn connect(&self, id: &str) -> Result<Arc<SseSession>> {
        let config = self.config(id)?;
        let setup = async {
            let mut response = self.clients[id]
                .get(&config.endpoint_url)
                .headers(self.headers(id).await?)
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .send()
                .await
                .map_err(map_network_error)?;
            check_status(response.status())?;
            ensure!(
                response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.split(';').next() == Some("text/event-stream")),
                "mcp.sse.event_malformed"
            );
            let mut parser = SseParser::new(config.max_response_bytes)?;
            loop {
                let chunk = response
                    .chunk()
                    .await
                    .map_err(map_network_error)?
                    .ok_or_else(|| anyhow!("mcp.sse.stream_closed"))?;
                let mut events = parser.push(&chunk)?.into_iter();
                if let Some(event) = events.next() {
                    ensure!(event.event_type == "endpoint", "mcp.sse.event_malformed");
                    let endpoint = resolve_request_endpoint(&config.endpoint_url, &event.data)?;
                    return Ok((response, parser, endpoint, events.collect::<Vec<_>>()));
                }
            }
        };
        let (mut response, mut parser, endpoint, mut queued) =
            tokio::time::timeout(self.timeout(id)?, setup)
                .await
                .map_err(|_| anyhow!("mcp.sse.request_timeout"))??;
        let session = Arc::new(SseSession {
            endpoint,
            next_id: AtomicU64::new(1),
            pending: Arc::new(Mutex::new(BTreeMap::new())),
            closed: Arc::new(AtomicBool::new(false)),
            failure: Arc::new(Mutex::new(None)),
            capabilities: Mutex::new(None),
            receiver: Mutex::new(None),
        });
        let pending = session.pending.clone();
        let closed = session.closed.clone();
        let failure = session.failure.clone();
        let statuses = self.statuses.clone();
        let server_id = id.to_owned();
        let task = tokio::spawn(async move {
            let result: Result<()> = async {
                loop {
                    for event in queued.drain(..) {
                        deliver_event(event, &pending)?;
                    }
                    let chunk = response
                        .chunk()
                        .await
                        .map_err(map_network_error)?
                        .ok_or_else(|| anyhow!("mcp.sse.stream_closed"))?;
                    queued = parser.push(&chunk)?;
                }
            }
            .await;
            let reason = classify_error(result.unwrap_err());
            closed.store(true, Ordering::SeqCst);
            *failure.lock().expect("sse failure") = Some(reason.clone());
            statuses.lock().expect("sse status").insert(
                server_id.clone(),
                McpConnectionStatus {
                    server_id,
                    state: "degraded".into(),
                    message: reason.clone(),
                },
            );
            for (_, sender) in std::mem::take(&mut *pending.lock().expect("sse pending")) {
                let _ = sender.send(Err(reason.clone()));
            }
        });
        *session.receiver.lock().expect("sse receiver") = Some(task);
        Ok(session)
    }
    async fn post(&self, id: &str, session: &SseSession, message: Value) -> Result<()> {
        ensure!(
            !session.closed.load(Ordering::SeqCst),
            "mcp.sse.stream_closed"
        );
        let operation = async {
            let mut response = self.clients[id]
                .post(&session.endpoint)
                .headers(self.headers(id).await?)
                .json(&message)
                .send()
                .await
                .map_err(map_network_error)?;
            check_status(response.status())?;
            let mut bytes = 0u64;
            while let Some(chunk) = response.chunk().await.map_err(map_network_error)? {
                bytes += chunk.len() as u64;
                ensure!(
                    bytes <= self.config(id)?.max_response_bytes,
                    "mcp.sse.event_too_large"
                );
            }
            Ok(())
        };
        tokio::time::timeout(self.timeout(id)?, operation)
            .await
            .map_err(|_| anyhow!("mcp.sse.request_timeout"))?
    }
    async fn send_json_rpc(&self, id: &str, method: &str, params: Value) -> Result<Value> {
        let session = self.session(id)?;
        let request_id = session
            .next_id
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| anyhow!("mcp.sse.event_malformed"))?;
        let (sender, receiver) = oneshot::channel();
        {
            let mut pending = session.pending.lock().expect("sse pending");
            ensure!(pending.len() < 64, "mcp.sse.pending_limit");
            pending.insert(request_id, sender);
        }
        let _pending = PendingRequest {
            session: session.clone(),
            id: request_id,
        };
        let operation = async {
            self.post(
                id,
                &session,
                build_mcp_json_rpc_request(request_id, method, params),
            )
            .await?;
            let response = receiver
                .await
                .map_err(|_| anyhow!("mcp.sse.stream_closed"))?
                .map_err(|reason| anyhow!(reason))?;
            extract_mcp_response(response, request_id)
                .map_err(|_| anyhow!("mcp.sse.event_malformed"))
        };
        match tokio::time::timeout(self.timeout(id)?, operation).await {
            Ok(result) => result,
            Err(_) => {
                session.stop("mcp.sse.request_timeout");
                Err(anyhow!("mcp.sse.request_timeout"))
            }
        }
    }
    async fn list_pages(&self, id: &str, method: &str, field: &str) -> Result<Vec<Value>> {
        let mut budget = CatalogPageBudget::default();
        let mut values = vec![];
        let mut params = json!({});
        loop {
            let result = self.send_json_rpc(id, method, params).await?;
            let page = result
                .get(field)
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow!("mcp.sse.event_malformed"))?;
            let cursor = budget.observe(&result, page.len())?;
            values.extend(page.iter().cloned());
            match cursor {
                Some(cursor) => params = json!({"cursor":cursor}),
                None => return Ok(values),
            }
        }
    }
}
#[async_trait]
impl McpClientPort for McpSseClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.lock().await;
        if self.capabilities(id).is_ok() {
            return self.status(id);
        }
        if let Some(session) = self.sessions.lock().expect("sse sessions").remove(id) {
            session.stop("mcp.sse.stream_closed");
        }
        let result = async {
            let session = self.connect(id).await?;
            self.sessions
                .lock()
                .expect("sse sessions")
                .insert(id.clone(), session.clone());
            let result = self
                .send_json_rpc(id, "initialize", mcp_initialize_params("2024-11-05"))
                .await?;
            *session.capabilities.lock().expect("sse capabilities") =
                Some(negotiate_mcp_initialize(&result)?);
            self.post(
                id,
                &session,
                build_mcp_json_rpc_notification("notifications/initialized", json!({})),
            )
            .await?;
            ensure!(
                !session.closed.load(Ordering::SeqCst),
                "mcp.sse.stream_closed"
            );
            Ok(())
        }
        .await;
        let reason = result
            .as_ref()
            .err()
            .map(|error| classify_error(anyhow!(error.to_string())));
        let status = McpConnectionStatus {
            server_id: id.clone(),
            state: if result.is_ok() { "ready" } else { "degraded" }.into(),
            message: reason
                .clone()
                .unwrap_or_else(|| "MCP SSE server initialized".into()),
        };
        self.statuses
            .lock()
            .expect("sse status")
            .insert(id.clone(), status.clone());
        if let Some(reason) = reason {
            if let Some(session) = self.sessions.lock().expect("sse sessions").remove(id) {
                session.stop(&reason);
            }
            return Err(anyhow!(reason));
        }
        Ok(status)
    }
    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.lock().await;
        if !self.capabilities(id)?.tools {
            return Ok(vec![]);
        }
        map_mcp_tools_list_result(json!({"tools":self.list_pages(id,"tools/list","tools").await?}))
    }
    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.lock().await;
        if !self.capabilities(id)?.resources {
            return Ok(vec![]);
        }
        map_mcp_resources_list_result(
            json!({"resources":self.list_pages(id,"resources/list","resources").await?}),
        )
    }
    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.lock().await;
        ensure!(
            self.capabilities(id)?.resources,
            "mcp.capability_not_supported"
        );
        map_mcp_resource_read_result(
            self.send_json_rpc(id, "resources/read", json!({"uri":request.resource_uri}))
                .await?,
            &request,
        )
    }
    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.lock().await;
        ensure!(self.capabilities(id)?.tools, "mcp.capability_not_supported");
        map_mcp_tool_call_result(self.send_json_rpc(id,"tools/call",json!({"name":request.raw_tool_name,"arguments":serde_json::from_str::<Value>(&request.input_json)?})).await?,&request)
    }
    async fn connection_status(&self, id: &str) -> Result<McpConnectionStatus> {
        self.status(id)
    }
    async fn close(&self, id: &str) -> Result<()> {
        let _guard = self.gate(id)?.lock().await;
        if let Some(session) = self.sessions.lock().expect("sse sessions").remove(id) {
            session.stop("mcp.sse.stream_closed");
        }
        self.statuses.lock().expect("sse status").remove(id);
        Ok(())
    }
}
fn deliver_event(event: SseEvent, pending: &PendingReplies) -> Result<()> {
    ensure!(event.event_type == "message", "mcp.sse.event_malformed");
    let response: Value =
        serde_json::from_str(&event.data).map_err(|_| anyhow!("mcp.sse.event_malformed"))?;
    ensure!(response["jsonrpc"] == "2.0", "mcp.sse.event_malformed");
    if response.get("id").is_none() {
        ensure!(
            response.get("method").and_then(Value::as_str).is_some(),
            "mcp.sse.event_malformed"
        );
        return Ok(());
    }
    let id = response["id"]
        .as_u64()
        .ok_or_else(|| anyhow!("mcp.sse.response_unmatched"))?;
    let sender = pending
        .lock()
        .expect("sse pending")
        .remove(&id)
        .ok_or_else(|| anyhow!("mcp.sse.response_unmatched"))?;
    let _ = sender.send(Ok(response));
    Ok(())
}
fn validate_sse_endpoint(endpoint: &str) -> Result<()> {
    let url = Url::parse(endpoint).map_err(|_| anyhow!("mcp.sse.endpoint_untrusted"))?;
    let loopback = url
        .host_str()
        .is_some_and(|host| matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]"));
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && loopback),
        "mcp.sse.endpoint_untrusted"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "mcp.sse.endpoint_untrusted"
    );
    Ok(())
}
fn resolve_request_endpoint(base_url: &str, endpoint: &str) -> Result<String> {
    let base = Url::parse(base_url).map_err(|_| anyhow!("mcp.sse.endpoint_untrusted"))?;
    let resolved = base
        .join(endpoint.trim())
        .map_err(|_| anyhow!("mcp.sse.session_missing"))?;
    ensure!(
        resolved.scheme() == base.scheme()
            && resolved.host_str() == base.host_str()
            && resolved.port_or_known_default() == base.port_or_known_default()
            && resolved.username().is_empty()
            && resolved.password().is_none(),
        "mcp.sse.endpoint_untrusted"
    );
    Ok(resolved.into())
}
fn check_status(status: reqwest::StatusCode) -> Result<()> {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(anyhow!("mcp.operator.transport.unauthorized"));
    }
    ensure!(status.is_success(), "mcp.sse.stream_closed");
    Ok(())
}
fn map_network_error(error: reqwest::Error) -> anyhow::Error {
    anyhow!(if error.is_timeout() {
        "mcp.sse.request_timeout"
    } else {
        "mcp.sse.stream_closed"
    })
}
fn classify_error(error: anyhow::Error) -> String {
    let message = error.to_string();
    if message.starts_with("mcp.") || message.starts_with("credential.") {
        message
    } else {
        "mcp.sse.event_malformed".into()
    }
}
