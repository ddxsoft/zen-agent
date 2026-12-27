use crate::mcp_protocol::{
    build_mcp_json_rpc_notification, build_mcp_json_rpc_request, extract_mcp_response,
    map_mcp_resource_read_result, map_mcp_resources_list_result, map_mcp_tool_call_result,
    map_mcp_tools_list_result, mcp_initialize_params, negotiate_mcp_initialize,
    McpNegotiatedCapabilities,
};
use crate::mcp_ssrf::{
    error_contains_ssrf_block, validate_http_endpoint_with_policy, McpOutboundPolicy,
    MCP_SSRF_BLOCKED_REASON,
};
use crate::{
    mcp_auth::resolve_mcp_request_headers, mcp_pagination::CatalogPageBudget,
    mcp_sse_parser::SseParser, McpHeaderBinding,
};
use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};
use zen_agent_ports::{
    current_mcp_session_scope, CredentialPoolPort, McpClientPort, McpConnectionStatus,
    McpInitializeRequest, McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor,
    McpToolDescriptor,
};

const MAX_SCOPED_HTTP_SESSIONS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpServerConfig {
    pub server_id: String,
    pub endpoint_url: String,
    pub header_bindings: Vec<McpHeaderBinding>,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub tool_execution_timeout_secs: Option<u64>,
    pub allow_localhost: Option<bool>,
    pub max_response_bytes: u64,
}
#[derive(Clone)]
struct HttpSession {
    session_id: Option<String>,
    capabilities: Option<McpNegotiatedCapabilities>,
    last_used: Instant,
}
impl Default for HttpSession {
    fn default() -> Self {
        Self {
            session_id: None,
            capabilities: None,
            last_used: Instant::now(),
        }
    }
}
#[derive(Clone)]
pub struct McpHttpClient {
    configs: Arc<BTreeMap<String, McpHttpServerConfig>>,
    clients: Arc<BTreeMap<String, reqwest::Client>>,
    statuses: Arc<Mutex<BTreeMap<String, McpConnectionStatus>>>,
    sessions: Arc<Mutex<BTreeMap<String, HttpSession>>>,
    gates: Arc<Mutex<BTreeMap<String, Weak<tokio::sync::RwLock<()>>>>>,
    next_id: Arc<AtomicU64>,
    credential_pool: Arc<dyn CredentialPoolPort>,
}
struct SessionGate<'a> {
    lock: Option<Arc<tokio::sync::RwLock<()>>>,
    client: &'a McpHttpClient,
    session_key: &'a str,
}

impl std::ops::Deref for SessionGate<'_> {
    type Target = tokio::sync::RwLock<()>;

    fn deref(&self) -> &Self::Target {
        self.lock.as_deref().expect("live MCP session gate")
    }
}

impl Drop for SessionGate<'_> {
    fn drop(&mut self) {
        drop(self.lock.take());
        {
            let mut gates = self.client.gates.lock().expect("mcp gates");
            if gates.get(self.session_key).is_some_and(|lock| lock.strong_count() == 0) {
                gates.remove(self.session_key);
            }
        }
        self.client.evict_excess_sessions();
    }
}

impl McpHttpClient {
    pub fn new(
        configs: Vec<McpHttpServerConfig>,
        credential_pool: Arc<dyn CredentialPoolPort>,
    ) -> Result<Self> {
        Self::new_with_policy(configs, credential_pool, McpOutboundPolicy::default())
    }
    pub fn new_with_policy(
        configs: Vec<McpHttpServerConfig>,
        credential_pool: Arc<dyn CredentialPoolPort>,
        policy: McpOutboundPolicy,
    ) -> Result<Self> {
        let mut clients = BTreeMap::new();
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
            validate_http_endpoint_with_policy(&config.endpoint_url, &server_policy)?;
            let client = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .dns_resolver(server_policy.dns_resolver())
                .connect_timeout(Duration::from_secs(config.connect_timeout_secs))
                .build()?;
            clients.insert(config.server_id.clone(), client);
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
            gates: Arc::new(Mutex::new(BTreeMap::new())),
            next_id: Arc::new(AtomicU64::new(1)),
            credential_pool,
        })
    }
    fn session_key(&self, server_id: &str) -> String {
        match current_mcp_session_scope() {
            Some(scope) => scope.scoped_server_key(server_id),
            None => server_id.to_owned(),
        }
    }
    fn config(&self, id: &str) -> Result<&McpHttpServerConfig> {
        self.configs
            .get(id)
            .ok_or_else(|| anyhow!("unknown MCP server: {id}"))
    }
    fn gate<'a>(&'a self, server_id: &str, session_key: &'a str) -> Result<SessionGate<'a>> {
        self.config(server_id)?;
        let mut gates = self.gates.lock().expect("mcp gates");
        let lock = match gates.get(session_key).and_then(Weak::upgrade) {
            Some(lock) => lock,
            None => {
                // Never remove a live lock, even after the associated session expires.
                let lock = Arc::new(tokio::sync::RwLock::new(()));
                gates.insert(session_key.to_owned(), Arc::downgrade(&lock));
                lock
            }
        };
        Ok(SessionGate {
            lock: Some(lock),
            client: self,
            session_key,
        })
    }
    fn configured_status(&self, server_id: &str, session_key: &str) -> Result<McpConnectionStatus> {
        self.config(server_id)?;
        Ok(self
            .statuses
            .lock()
            .expect("mcp status")
            .get(session_key)
            .cloned()
            .unwrap_or_else(|| McpConnectionStatus {
                server_id: server_id.into(),
                state: "not_started".into(),
                message: "not initialized".into(),
            }))
    }
    fn set_status(&self, session_key: &str, status: McpConnectionStatus) {
        self.statuses
            .lock()
            .expect("mcp status")
            .insert(session_key.to_owned(), status);
    }
    fn invalidate_session(&self, server_id: &str, session_key: &str, reason: &str) {
        let mut sessions = self.sessions.lock().expect("mcp sessions");
        sessions.remove(session_key);
        if self.configs.contains_key(session_key) {
            self.set_status(
                session_key,
                McpConnectionStatus {
                    server_id: server_id.to_owned(),
                    state: "degraded".into(),
                    message: reason.to_owned(),
                },
            );
        } else {
            self.statuses.lock().expect("mcp status").remove(session_key);
        }
    }
    fn invalidate_if_session_error(
        &self,
        server_id: &str,
        session_key: &str,
        error: anyhow::Error,
    ) -> anyhow::Error {
        let message = error.to_string();
        if is_session_error(&message) {
            self.invalidate_session(server_id, session_key, &message);
        }
        error
    }
    fn evict_excess_sessions(&self) {
        let mut sessions = self.sessions.lock().expect("mcp sessions");
        if sessions.len() <= MAX_SCOPED_HTTP_SESSIONS {
            return;
        }
        let gates = self.gates.lock().expect("mcp gates");
        while sessions.len() > MAX_SCOPED_HTTP_SESSIONS {
            let oldest = sessions
                .iter()
                .filter(|(key, _)| {
                    !self.configs.contains_key(*key)
                        && gates.get(*key).is_none_or(|gate| gate.strong_count() == 0)
                })
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone());
            let Some(oldest_key) = oldest else {
                break;
            };
            sessions.remove(&oldest_key);
            self.statuses
                .lock()
                .expect("mcp status")
                .remove(&oldest_key);
        }
    }
    fn capabilities(
        &self,
        server_id: &str,
        session_key: &str,
    ) -> Result<McpNegotiatedCapabilities> {
        let mut sessions = self.sessions.lock().expect("mcp sessions");
        ensure!(
            self.configured_status(server_id, session_key)?.state == "ready",
            "MCP server is not initialized"
        );
        let session = sessions
            .get_mut(session_key)
            .ok_or_else(|| anyhow!("MCP server is not initialized"))?;
        session.last_used = Instant::now();
        session
            .capabilities
            .clone()
            .ok_or_else(|| anyhow!("MCP server is not initialized"))
    }
    fn should_initialize_for_call(&self, server_id: &str, session_key: &str) -> Result<bool> {
        let status = self.configured_status(server_id, session_key)?;
        // A degraded default session has already attempted initialization.
        // A transient failure during a reconnect must not disable future attempts.
        Ok(session_key != server_id || status.state == "degraded")
    }
    async fn ensure_initialized_for_call(&self, server_id: &str, session_key: &str) -> Result<()> {
        if self.capabilities(server_id, session_key).is_err() {
            ensure!(
                self.should_initialize_for_call(server_id, session_key)?,
                "MCP server is not initialized"
            );
            self.initialize_key(server_id, session_key).await?;
        }
        Ok(())
    }
    async fn session_read_guard<'a>(
        &self,
        server_id: &str,
        session_key: &str,
        gate: &'a tokio::sync::RwLock<()>,
    ) -> Result<tokio::sync::RwLockReadGuard<'a, ()>> {
        let guard = gate.read().await;
        if self.capabilities(server_id, session_key).is_ok() {
            return Ok(guard);
        }
        drop(guard);
        let guard = gate.write().await;
        self.ensure_initialized_for_call(server_id, session_key).await?;
        Ok(tokio::sync::RwLockWriteGuard::downgrade(guard))
    }
    async fn request_builder(
        &self,
        server_id: &str,
        session_key: &str,
        method: reqwest::Method,
        initializing: bool,
    ) -> Result<(reqwest::RequestBuilder, bool)> {
        let config = self.config(server_id)?;
        let headers =
            resolve_mcp_request_headers(self.credential_pool.as_ref(), &config.header_bindings)
                .await?;
        // Resolve credentials first, then take one session snapshot for both the
        // request headers and response status classification.
        let session = if initializing {
            HttpSession::default()
        } else {
            self.sessions
                .lock()
                .expect("mcp sessions")
                .get(session_key)
                .filter(|session| session.capabilities.is_some())
                .cloned()
                .ok_or_else(|| anyhow!("mcp.operator.transport.session_expired"))?
        };
        let has_session_id = session.session_id.is_some();
        let mut builder = self.clients[server_id]
            .request(method, &config.endpoint_url)
            .headers(headers)
            .header(
                reqwest::header::ACCEPT,
                "application/json, text/event-stream",
            );
        if let Some(session_id) = session.session_id {
            builder = builder.header("MCP-Session-Id", session_id);
        }
        if let Some(caps) = session.capabilities {
            builder = builder.header("MCP-Protocol-Version", caps.protocol_version);
        }
        Ok((builder, has_session_id))
    }
    async fn send_json_rpc(
        &self,
        server_id: &str,
        session_key: &str,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let request_id = self
            .next_id
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?;
        let config = self.config(server_id)?;
        let rpc_timeout_secs = if method == "tools/call" {
            config
                .tool_execution_timeout_secs
                .unwrap_or(config.request_timeout_secs)
        } else {
            config.request_timeout_secs
        };
        let (builder, has_session_id) = self
            .request_builder(server_id, session_key, reqwest::Method::POST, method == "initialize")
            .await?;
        let mut response = builder
            .timeout(Duration::from_secs(rpc_timeout_secs))
            .json(&build_mcp_json_rpc_request(request_id, method, params))
            .send()
            .await
            .map_err(http_network_error)?;
        if let Err(error) = check_status(response.status(), has_session_id) {
            return Err(self.invalidate_if_session_error(server_id, session_key, error));
        }
        if method == "initialize" {
            if let Some(value) = response.headers().get("MCP-Session-Id") {
                let value = value
                    .to_str()
                    .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?;
                ensure!(
                    !value.is_empty()
                        && value.len() <= 1024
                        && value.bytes().all(|byte| (0x21..=0x7e).contains(&byte)),
                    "mcp.operator.transport.protocol_invalid"
                );
                let mut sessions = self.sessions.lock().expect("mcp sessions");
                let entry = sessions.entry(session_key.to_owned()).or_default();
                entry.session_id = Some(value.into());
                entry.last_used = Instant::now();
            }
        }
        let limit = self.config(server_id)?.max_response_bytes;
        ensure!(
            !response.content_length().is_some_and(|size| size > limit),
            "mcp.operator.transport.response_too_large"
        );
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let is_sse = content_type == "text/event-stream";
        ensure!(
            is_sse || content_type == "application/json",
            "mcp.operator.transport.protocol_invalid"
        );
        let mut bytes = Vec::new();
        let mut received = 0u64;
        let mut parser = SseParser::new(limit)?;
        while let Some(chunk) = response.chunk().await.map_err(http_network_error)? {
            received = received
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| anyhow!("mcp.operator.transport.response_too_large"))?;
            ensure!(
                received <= limit,
                "mcp.operator.transport.response_too_large"
            );
            if is_sse {
                for event in parser.push(&chunk)? {
                    ensure!(
                        event.event_type == "message",
                        "mcp.operator.transport.protocol_invalid"
                    );
                    let value: Value = serde_json::from_str(&event.data)
                        .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?;
                    if value.get("id").is_none() {
                        ensure!(
                            value["jsonrpc"] == "2.0"
                                && value.get("method").and_then(Value::as_str).is_some(),
                            "mcp.operator.transport.protocol_invalid"
                        );
                        continue;
                    }
                    return extract_mcp_response(value, request_id);
                }
            } else {
                bytes.extend_from_slice(&chunk);
            }
        }
        ensure!(!is_sse, "mcp.operator.transport.protocol_invalid");
        extract_mcp_response(
            serde_json::from_slice(&bytes)
                .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?,
            request_id,
        )
    }
    async fn initialized_notification(&self, server_id: &str, session_key: &str) -> Result<()> {
        let (builder, has_session_id) = self
            .request_builder(server_id, session_key, reqwest::Method::POST, false)
            .await?;
        let mut response = builder
            .json(&build_mcp_json_rpc_notification(
                "notifications/initialized",
                json!({}),
            ))
            .send()
            .await
            .map_err(http_network_error)?;
        if let Err(error) = check_status(response.status(), has_session_id) {
            return Err(self.invalidate_if_session_error(server_id, session_key, error));
        }
        let mut received = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(http_network_error)? {
            received += chunk.len() as u64;
            ensure!(
                received <= self.config(server_id)?.max_response_bytes,
                "mcp.operator.transport.response_too_large"
            );
            ensure!(
                chunk.iter().all(u8::is_ascii_whitespace),
                "mcp.operator.transport.protocol_invalid"
            );
        }
        Ok(())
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
                .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?;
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
            return self.configured_status(server_id, session_key);
        }
        self.sessions
            .lock()
            .expect("mcp sessions")
            .remove(session_key);
        let result: Result<String> = async {
            let result = self
                .send_json_rpc(
                    server_id,
                    session_key,
                    "initialize",
                    mcp_initialize_params("2025-06-18"),
                )
                .await?;
            let caps = negotiate_mcp_initialize(&result)?;
            let selected_protocol = caps.protocol_version.clone();
            {
                let mut sessions = self.sessions.lock().expect("mcp sessions");
                let entry = sessions.entry(session_key.to_owned()).or_default();
                entry.capabilities = Some(caps);
                entry.last_used = Instant::now();
            }
            self.initialized_notification(server_id, session_key)
                .await?;
            Ok(selected_protocol)
        }
        .await;
        let status = McpConnectionStatus {
            server_id: server_id.to_owned(),
            state: if result.is_ok() { "ready" } else { "degraded" }.into(),
            message: match &result {
                Ok(selected) => format!("MCP HTTP server initialized; protocol_version={selected}"),
                Err(error) => normalize_http_mcp_error(error).to_string(),
            },
        };
        if let Err(error) = result {
            self.sessions
                .lock()
                .expect("mcp sessions")
                .remove(session_key);
            if !self.configs.contains_key(session_key) {
                self.statuses
                    .lock()
                    .expect("mcp status")
                    .remove(session_key);
            } else {
                self.set_status(session_key, status);
            }
            return Err(normalize_http_mcp_error(&error));
        }
        self.set_status(session_key, status.clone());
        Ok(status)
    }
}
#[async_trait]
impl McpClientPort for McpHttpClient {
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
        self.ensure_initialized_for_call(id, &key).await?;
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
        self.ensure_initialized_for_call(id, &key).await?;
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
        let _guard = self.session_read_guard(id, &key, &gate).await?;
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
        let _guard = self.session_read_guard(id, &key, &gate).await?;
        ensure!(
            self.capabilities(id, &key)?.tools,
            "mcp.capability_not_supported"
        );
        let arguments: Value = serde_json::from_str(&request.input_json)?;
        map_mcp_tool_call_result(
            self.send_json_rpc(
                id,
                &key,
                "tools/call",
                json!({"name":request.raw_tool_name,"arguments":arguments}),
            )
            .await?,
            &request,
        )
    }
    async fn connection_status(&self, id: &str) -> Result<McpConnectionStatus> {
        let key = self.session_key(id);
        self.configured_status(id, &key)
    }
    async fn close(&self, id: &str) -> Result<()> {
        let key = self.session_key(id);
        let gate = self.gate(id, &key)?;
        let _guard = gate.write().await;
        let session = self
            .sessions
            .lock()
            .expect("mcp sessions")
            .get(&key)
            .cloned();
        let has_session_id = session
            .as_ref()
            .is_some_and(|session| session.session_id.is_some());
        let result = async {
            if has_session_id {
                let (builder, has_session_id) = self
                    .request_builder(id, &key, reqwest::Method::DELETE, false)
                    .await?;
                let response = builder
                    .send()
                    .await
                    .map_err(http_network_error)?;
                if !matches!(response.status().as_u16(), 404 | 405 | 410 | 501) {
                    check_status(response.status(), has_session_id)?;
                }
            }
            Ok(())
        }
        .await;
        self.sessions.lock().expect("mcp sessions").remove(&key);
        self.statuses.lock().expect("mcp status").remove(&key);
        result
    }
}
fn is_session_error(reason: &str) -> bool {
    matches!(
        reason,
        "mcp.operator.transport.unauthorized" | "mcp.operator.transport.session_expired"
    )
}

fn check_status(status: reqwest::StatusCode, has_session_id: bool) -> Result<()> {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(anyhow!("mcp.operator.transport.unauthorized"));
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(anyhow!("mcp.operator.transport.forbidden"));
    }
    if has_session_id
        && matches!(
            status,
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE
        )
    {
        return Err(anyhow!("mcp.operator.transport.session_expired"));
    }
    ensure!(status.is_success(), "mcp.operator.transport.connect_failed");
    Ok(())
}
fn http_network_error(error: reqwest::Error) -> anyhow::Error {
    if error_contains_ssrf_block(&error) {
        anyhow!("{MCP_SSRF_BLOCKED_REASON}")
    } else if error.is_timeout() {
        anyhow!("mcp.operator.transport.timeout")
    } else {
        normalize_http_mcp_error(&error.into())
    }
}
fn normalize_http_mcp_error(error: &anyhow::Error) -> anyhow::Error {
    let message = error.to_string().to_ascii_lowercase();
    if message.starts_with("mcp.") || message.starts_with("credential.") {
        anyhow!(error.to_string())
    } else if message.contains("timeout") {
        anyhow!("mcp.operator.transport.timeout")
    } else if message.contains("tls") || message.contains("certificate") {
        anyhow!("mcp.operator.transport.tls_failed")
    } else if message.contains("protocol") || message.contains("json") {
        anyhow!("mcp.operator.transport.protocol_invalid")
    } else {
        anyhow!("mcp.operator.transport.connect_failed")
    }
}
