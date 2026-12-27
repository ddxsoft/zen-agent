use crate::mcp_protocol::{
    build_mcp_json_rpc_notification, build_mcp_json_rpc_request, extract_mcp_response,
    map_mcp_resource_read_result, map_mcp_resources_list_result, map_mcp_tool_call_result,
    map_mcp_tools_list_result, mcp_initialize_params, negotiate_mcp_initialize,
    McpNegotiatedCapabilities,
};
use crate::mcp_ssrf::{error_contains_ssrf_block, McpOutboundPolicy, MCP_SSRF_BLOCKED_REASON};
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
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, task::JoinHandle};
use zen_agent_ports::{
    current_mcp_session_scope, CredentialPoolPort, McpClientPort, McpConnectionStatus,
    McpInitializeRequest, McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor,
    McpToolDescriptor,
};

const MAX_SCOPED_SSE_SESSIONS: usize = 256;
const MAX_CANCELLED_IDS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSseServerConfig {
    pub server_id: String,
    pub endpoint_url: String,
    pub credential_ref: Option<String>,
    pub header_ref_names: Vec<String>,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub tool_execution_timeout_secs: Option<u64>,
    pub allow_localhost: Option<bool>,
    pub max_response_bytes: u64,
}
type PendingReplies =
    Arc<Mutex<BTreeMap<u64, oneshot::Sender<std::result::Result<Value, String>>>>>;
type CancelledIds = Arc<Mutex<BTreeSet<u64>>>;
struct SseSession {
    endpoint: String,
    next_id: AtomicU64,
    pending: PendingReplies,
    cancelled_ids: CancelledIds,
    closed: Arc<AtomicBool>,
    failure: Arc<Mutex<Option<String>>>,
    capabilities: Mutex<Option<McpNegotiatedCapabilities>>,
    receiver: Mutex<Option<JoinHandle<()>>>,
    last_used: Mutex<Instant>,
}
impl SseSession {
    fn touch(&self) {
        *self.last_used.lock().expect("sse last_used") = Instant::now();
    }
    fn mark_cancelled(&self, id: u64) {
        let mut cancelled = self.cancelled_ids.lock().expect("sse cancelled");
        if cancelled.len() >= MAX_CANCELLED_IDS {
            if let Some(oldest) = cancelled.iter().next().copied() {
                cancelled.remove(&oldest);
            }
        }
        cancelled.insert(id);
    }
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
        // Cancel or timeout of a single in-flight RPC must NOT tear down the
        // shared SSE stream or abort other requests; merely detach this RPC ID
        // and record it so any late server reply is safely ignored.
        let removed = self
            .session
            .pending
            .lock()
            .expect("sse pending")
            .remove(&self.id)
            .is_some();
        if removed {
            self.session.mark_cancelled(self.id);
        }
    }
}
#[derive(Clone)]
pub struct McpSseClient {
    configs: Arc<BTreeMap<String, McpSseServerConfig>>,
    clients: Arc<BTreeMap<String, reqwest::Client>>,
    statuses: Arc<Mutex<BTreeMap<String, McpConnectionStatus>>>,
    sessions: Arc<Mutex<BTreeMap<String, Arc<SseSession>>>>,
    gates: Arc<Mutex<BTreeMap<String, Arc<tokio::sync::RwLock<()>>>>>,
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
        bindings: BTreeMap<String, Vec<McpHeaderBinding>>,
    ) -> Result<Self> {
        Self::new_with_credentials_and_policy(
            configs,
            credential_pool,
            bindings,
            McpOutboundPolicy::default(),
        )
    }
    pub fn new_with_credentials_and_policy(
        configs: Vec<McpSseServerConfig>,
        credential_pool: Arc<dyn CredentialPoolPort>,
        mut bindings: BTreeMap<String, Vec<McpHeaderBinding>>,
        policy: McpOutboundPolicy,
    ) -> Result<Self> {
        let mut clients = BTreeMap::new();
        let mut gates = BTreeMap::new();
        let mut indexed = BTreeMap::new();
        for config in configs {
            let effective_tool_timeout = config
                .tool_execution_timeout_secs
                .unwrap_or(config.request_timeout_secs);
            ensure!(
                config.connect_timeout_secs > 0
                    && config.request_timeout_secs > 0
                    && effective_tool_timeout > 0
                    && config.max_response_bytes > 0,
                "mcp.config.invalid_timeout_or_bound"
            );
            let mut server_policy = policy.clone();
            if let Some(allow_localhost) = config.allow_localhost {
                server_policy.allow_loopback = policy.allow_loopback && allow_localhost;
            }
            validate_sse_endpoint(&config.endpoint_url, &server_policy)?;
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
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .dns_resolver(server_policy.dns_resolver())
                    .connect_timeout(Duration::from_secs(config.connect_timeout_secs))
                    .build()?,
            );
            gates.insert(
                config.server_id.clone(),
                Arc::new(tokio::sync::RwLock::new(())),
            );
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
            gates: Arc::new(Mutex::new(gates)),
            credential_pool,
            bindings: Arc::new(bindings),
        })
    }
    fn session_key(&self, server_id: &str) -> String {
        match current_mcp_session_scope() {
            Some(scope) => scope.scoped_server_key(server_id),
            None => server_id.to_owned(),
        }
    }
    fn config(&self, id: &str) -> Result<&McpSseServerConfig> {
        self.configs
            .get(id)
            .ok_or_else(|| anyhow!("unknown MCP server: {id}"))
    }
    fn gate(&self, server_id: &str, session_key: &str) -> Result<Arc<tokio::sync::RwLock<()>>> {
        self.config(server_id)?;
        let mut gates = self.gates.lock().expect("sse gates");
        if let Some(gate) = gates.get(session_key) {
            return Ok(gate.clone());
        }
        let gate = Arc::new(tokio::sync::RwLock::new(()));
        gates.insert(session_key.to_owned(), gate.clone());
        Ok(gate)
    }
    fn timeout(&self, id: &str) -> Result<Duration> {
        Ok(Duration::from_secs(self.config(id)?.request_timeout_secs))
    }
    fn status(&self, server_id: &str, session_key: &str) -> Result<McpConnectionStatus> {
        self.config(server_id)?;
        let mut status = self
            .statuses
            .lock()
            .expect("sse status")
            .get(session_key)
            .cloned()
            .unwrap_or_else(|| McpConnectionStatus {
                server_id: server_id.into(),
                state: "not_started".into(),
                message: "not initialized".into(),
            });
        if let Ok(session) = self.session(session_key) {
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
    fn session(&self, session_key: &str) -> Result<Arc<SseSession>> {
        self.sessions
            .lock()
            .expect("sse sessions")
            .get(session_key)
            .cloned()
            .ok_or_else(|| anyhow!("mcp.sse.session_missing"))
    }
    fn evict_excess_sessions(&self) {
        let mut evicted = Vec::new();
        {
            let mut sessions = self.sessions.lock().expect("sse sessions");
            while sessions.len() > MAX_SCOPED_SSE_SESSIONS {
                let oldest = sessions
                    .iter()
                    .filter(|(k, v)| {
                        !self.configs.contains_key(*k)
                            && v.pending.lock().map_or(true, |pending| pending.is_empty())
                    })
                    .min_by_key(|(_, v)| *v.last_used.lock().expect("sse last_used"))
                    .map(|(k, _)| k.clone());
                let Some(oldest_key) = oldest else {
                    break;
                };
                if let Some(session) = sessions.remove(&oldest_key) {
                    evicted.push(session);
                }
                self.statuses
                    .lock()
                    .expect("sse status")
                    .remove(&oldest_key);
                self.gates.lock().expect("sse gates").remove(&oldest_key);
            }
        }
        for session in evicted {
            session.stop("mcp.sse.session_evicted");
        }
    }
    fn capabilities(
        &self,
        server_id: &str,
        session_key: &str,
    ) -> Result<McpNegotiatedCapabilities> {
        ensure!(
            self.status(server_id, session_key)?.state == "ready",
            "MCP server is not initialized"
        );
        let session = self.session(session_key)?;
        if session.closed.load(Ordering::SeqCst) {
            return Err(anyhow!(session
                .failure
                .lock()
                .expect("sse failure")
                .clone()
                .unwrap_or_else(|| "mcp.sse.stream_closed".into())));
        }
        session.touch();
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
    async fn connect(&self, server_id: &str, session_key: &str) -> Result<Arc<SseSession>> {
        let config = self.config(server_id)?;
        let setup = async {
            let mut response = self.clients[server_id]
                .get(&config.endpoint_url)
                .headers(self.headers(server_id).await?)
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
            tokio::time::timeout(self.timeout(server_id)?, setup)
                .await
                .map_err(|_| anyhow!("mcp.sse.request_timeout"))??;
        let session = Arc::new(SseSession {
            endpoint,
            next_id: AtomicU64::new(1),
            pending: Arc::new(Mutex::new(BTreeMap::new())),
            cancelled_ids: Arc::new(Mutex::new(BTreeSet::new())),
            closed: Arc::new(AtomicBool::new(false)),
            failure: Arc::new(Mutex::new(None)),
            capabilities: Mutex::new(None),
            receiver: Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
        });
        let pending = session.pending.clone();
        let cancelled_ids = session.cancelled_ids.clone();
        let closed = session.closed.clone();
        let failure = session.failure.clone();
        let statuses = self.statuses.clone();
        let server_id_owned = server_id.to_owned();
        let status_key = session_key.to_owned();
        let task = tokio::spawn(async move {
            let result: Result<()> = async {
                loop {
                    for event in queued.drain(..) {
                        deliver_event(event, &pending, &cancelled_ids)?;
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
                status_key,
                McpConnectionStatus {
                    server_id: server_id_owned,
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
    async fn post(&self, server_id: &str, session: &SseSession, message: Value) -> Result<()> {
        ensure!(
            !session.closed.load(Ordering::SeqCst),
            "mcp.sse.stream_closed"
        );
        session.touch();
        let operation = async {
            let mut response = self.clients[server_id]
                .post(&session.endpoint)
                .headers(self.headers(server_id).await?)
                .json(&message)
                .send()
                .await
                .map_err(map_network_error)?;
            check_status(response.status())?;
            let mut bytes = 0u64;
            while let Some(chunk) = response.chunk().await.map_err(map_network_error)? {
                bytes += chunk.len() as u64;
                ensure!(
                    bytes <= self.config(server_id)?.max_response_bytes,
                    "mcp.sse.event_too_large"
                );
            }
            Ok(())
        };
        tokio::time::timeout(self.timeout(server_id)?, operation)
            .await
            .map_err(|_| anyhow!("mcp.sse.request_timeout"))?
    }
    async fn send_json_rpc(
        &self,
        server_id: &str,
        session_key: &str,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let session = self.session(session_key)?;
        session.touch();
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
                server_id,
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
        let timeout = if method == "tools/call" {
            let config = self.config(server_id)?;
            Duration::from_secs(
                config
                    .tool_execution_timeout_secs
                    .unwrap_or(config.request_timeout_secs),
            )
        } else {
            self.timeout(server_id)?
        };
        match tokio::time::timeout(timeout, operation).await {
            Ok(result) => result,
            Err(_) => {
                // PendingRequest::drop removes request_id and marks it cancelled
                // without tearing down the live SSE session for other callers.
                Err(anyhow!("mcp.sse.request_timeout"))
            }
        }
    }
    async fn list_pages(
        &self,
        server_id: &str,
        session_key: &str,
        method: &str,
        field: &str,
    ) -> Result<Vec<Value>> {
        let mut budget = CatalogPageBudget::default();
        let mut values = vec![];
        let mut params = json!({});
        loop {
            let result = self
                .send_json_rpc(server_id, session_key, method, params)
                .await?;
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
    async fn initialize_key(
        &self,
        server_id: &str,
        session_key: &str,
    ) -> Result<McpConnectionStatus> {
        if self.capabilities(server_id, session_key).is_ok() {
            return self.status(server_id, session_key);
        }
        if let Some(session) = self
            .sessions
            .lock()
            .expect("sse sessions")
            .remove(session_key)
        {
            session.stop("mcp.sse.stream_closed");
        }
        let result = async {
            let session = self.connect(server_id, session_key).await?;
            self.sessions
                .lock()
                .expect("sse sessions")
                .insert(session_key.to_owned(), session.clone());
            let result = self
                .send_json_rpc(
                    server_id,
                    session_key,
                    "initialize",
                    mcp_initialize_params("2024-11-05"),
                )
                .await?;
            *session.capabilities.lock().expect("sse capabilities") =
                Some(negotiate_mcp_initialize(&result)?);
            self.post(
                server_id,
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
            server_id: server_id.to_owned(),
            state: if result.is_ok() { "ready" } else { "degraded" }.into(),
            message: reason
                .clone()
                .unwrap_or_else(|| "MCP SSE server initialized".into()),
        };
        if let Some(reason) = reason {
            if let Some(session) = self
                .sessions
                .lock()
                .expect("sse sessions")
                .remove(session_key)
            {
                session.stop(&reason);
            }
            if !self.configs.contains_key(session_key) {
                self.statuses
                    .lock()
                    .expect("sse status")
                    .remove(session_key);
                self.gates.lock().expect("sse gates").remove(session_key);
            } else {
                self.statuses
                    .lock()
                    .expect("sse status")
                    .insert(session_key.to_owned(), status);
            }
            return Err(anyhow!(reason));
        }
        self.statuses
            .lock()
            .expect("sse status")
            .insert(session_key.to_owned(), status.clone());
        self.evict_excess_sessions();
        Ok(status)
    }
}
#[async_trait]
impl McpClientPort for McpSseClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        let id = &request.server_id;
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        let _guard = gate.write().await;
        self.initialize_key(id, &key).await
    }
    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        let id = &request.server_id;
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        let _guard = gate.write().await;
        if !self.capabilities(id, &key)?.tools {
            return Ok(vec![]);
        }
        map_mcp_tools_list_result(
            json!({"tools":self.list_pages(id, &key, "tools/list", "tools").await?}),
        )
    }
    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        let id = &request.server_id;
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        let _guard = gate.write().await;
        if !self.capabilities(id, &key)?.resources {
            return Ok(vec![]);
        }
        map_mcp_resources_list_result(
            json!({"resources":self.list_pages(id, &key, "resources/list", "resources").await?}),
        )
    }
    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        let id = &request.server_id;
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        if key != *id && self.capabilities(id, &key).is_err() {
            let _init_guard = gate.write().await;
            if self.capabilities(id, &key).is_err() {
                self.initialize_key(id, &key).await?;
            }
        }
        let _guard = gate.read().await;
        ensure!(
            self.capabilities(id, &key)?.resources,
            "mcp.capability_not_supported"
        );
        map_mcp_resource_read_result(
            self.send_json_rpc(
                id,
                &key,
                "resources/read",
                json!({"uri":request.resource_uri}),
            )
            .await?,
            &request,
        )
    }
    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        let id = &request.server_id;
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        if key != *id && self.capabilities(id, &key).is_err() {
            let _init_guard = gate.write().await;
            if self.capabilities(id, &key).is_err() {
                self.initialize_key(id, &key).await?;
            }
        }
        // Concurrent tool calls within the same scoped session share the SSE
        // stream safely via unique JSON-RPC IDs; different users/sessions have
        // independent streams and gates.
        let _guard = gate.read().await;
        ensure!(
            self.capabilities(id, &key)?.tools,
            "mcp.capability_not_supported"
        );
        map_mcp_tool_call_result(
            self.send_json_rpc(
                id,
                &key,
                "tools/call",
                json!({"name":request.raw_tool_name,"arguments":serde_json::from_str::<Value>(&request.input_json)?}),
            )
            .await?,
            &request,
        )
    }
    async fn connection_status(&self, id: &str) -> Result<McpConnectionStatus> {
        let key = self.session_key(id);
        self.status(id, &key)
    }
    async fn close(&self, id: &str) -> Result<()> {
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        let _guard = gate.write().await;
        if let Some(session) = self.sessions.lock().expect("sse sessions").remove(&key) {
            session.stop("mcp.sse.stream_closed");
        }
        self.statuses.lock().expect("sse status").remove(&key);
        Ok(())
    }
}
fn deliver_event(
    event: SseEvent,
    pending: &PendingReplies,
    cancelled_ids: &CancelledIds,
) -> Result<()> {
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
    let sender = pending.lock().expect("sse pending").remove(&id);
    if let Some(sender) = sender {
        let _ = sender.send(Ok(response));
        return Ok(());
    }
    if cancelled_ids.lock().expect("sse cancelled").remove(&id) {
        return Ok(());
    }
    Err(anyhow!("mcp.sse.response_unmatched"))
}
fn validate_sse_endpoint(endpoint: &str, policy: &McpOutboundPolicy) -> Result<()> {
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
    policy.validate_url_literal(endpoint)?;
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
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(anyhow!("mcp.operator.transport.forbidden"));
    }
    ensure!(status.is_success(), "mcp.sse.stream_closed");
    Ok(())
}
fn map_network_error(error: reqwest::Error) -> anyhow::Error {
    if error_contains_ssrf_block(&error) {
        anyhow!("{MCP_SSRF_BLOCKED_REASON}")
    } else if error.is_timeout() {
        anyhow!("mcp.sse.request_timeout")
    } else {
        anyhow!("mcp.sse.stream_closed")
    }
}
fn classify_error(error: anyhow::Error) -> String {
    let message = error.to_string();
    if message.starts_with("mcp.") || message.starts_with("credential.") {
        message
    } else {
        "mcp.sse.event_malformed".into()
    }
}
