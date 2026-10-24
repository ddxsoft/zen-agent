use crate::mcp_protocol::{
    build_mcp_json_rpc_notification, build_mcp_json_rpc_request, extract_mcp_response,
    map_mcp_resource_read_result, map_mcp_resources_list_result, map_mcp_tool_call_result,
    map_mcp_tools_list_result, mcp_initialize_params, negotiate_mcp_initialize,
    McpNegotiatedCapabilities,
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
        Arc, Mutex,
    },
    time::Duration,
};
use zen_agent_ports::{
    CredentialPoolPort, McpClientPort, McpConnectionStatus, McpInitializeRequest,
    McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest,
    McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpServerConfig {
    pub server_id: String,
    pub endpoint_url: String,
    pub header_bindings: Vec<McpHeaderBinding>,
    pub connect_timeout_secs: u64,
    pub request_timeout_secs: u64,
    pub max_response_bytes: u64,
}
#[derive(Clone, Default)]
struct HttpSession {
    session_id: Option<String>,
    capabilities: Option<McpNegotiatedCapabilities>,
}
#[derive(Clone)]
pub struct McpHttpClient {
    configs: Arc<BTreeMap<String, McpHttpServerConfig>>,
    clients: Arc<BTreeMap<String, reqwest::Client>>,
    statuses: Arc<Mutex<BTreeMap<String, McpConnectionStatus>>>,
    sessions: Arc<Mutex<BTreeMap<String, HttpSession>>>,
    gates: Arc<BTreeMap<String, tokio::sync::RwLock<()>>>,
    next_id: Arc<AtomicU64>,
    credential_pool: Arc<dyn CredentialPoolPort>,
}
impl McpHttpClient {
    pub fn new(
        configs: Vec<McpHttpServerConfig>,
        credential_pool: Arc<dyn CredentialPoolPort>,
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
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(config.connect_timeout_secs))
                .timeout(Duration::from_secs(config.request_timeout_secs))
                .build()?;
            clients.insert(config.server_id.clone(), client);
            gates.insert(config.server_id.clone(), tokio::sync::RwLock::new(()));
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
            next_id: Arc::new(AtomicU64::new(1)),
            credential_pool,
        })
    }
    fn config(&self, id: &str) -> Result<&McpHttpServerConfig> {
        self.configs
            .get(id)
            .ok_or_else(|| anyhow!("unknown MCP server: {id}"))
    }
    fn gate(&self, id: &str) -> Result<&tokio::sync::RwLock<()>> {
        self.gates
            .get(id)
            .ok_or_else(|| anyhow!("unknown MCP server: {id}"))
    }
    fn configured_status(&self, id: &str) -> Result<McpConnectionStatus> {
        self.config(id)?;
        Ok(self
            .statuses
            .lock()
            .expect("mcp status")
            .get(id)
            .cloned()
            .unwrap_or_else(|| McpConnectionStatus {
                server_id: id.into(),
                state: "not_started".into(),
                message: "not initialized".into(),
            }))
    }
    fn set_status(&self, status: McpConnectionStatus) {
        self.statuses
            .lock()
            .expect("mcp status")
            .insert(status.server_id.clone(), status);
    }
    fn capabilities(&self, id: &str) -> Result<McpNegotiatedCapabilities> {
        self.config(id)?;
        ensure!(
            self.configured_status(id)?.state == "ready",
            "MCP server is not initialized"
        );
        self.sessions
            .lock()
            .expect("mcp sessions")
            .get(id)
            .and_then(|session| session.capabilities.clone())
            .ok_or_else(|| anyhow!("MCP server is not initialized"))
    }
    async fn request_builder(
        &self,
        id: &str,
        method: reqwest::Method,
    ) -> Result<reqwest::RequestBuilder> {
        let config = self.config(id)?;
        let headers =
            resolve_mcp_request_headers(self.credential_pool.as_ref(), &config.header_bindings)
                .await?;
        let session = self
            .sessions
            .lock()
            .expect("mcp sessions")
            .get(id)
            .cloned()
            .unwrap_or_default();
        let mut builder = self.clients[id]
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
        Ok(builder)
    }
    async fn send_json_rpc(&self, id: &str, method: &str, params: Value) -> Result<Value> {
        let request_id = self
            .next_id
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| anyhow!("mcp.operator.transport.protocol_invalid"))?;
        let mut response = self
            .request_builder(id, reqwest::Method::POST)
            .await?
            .json(&build_mcp_json_rpc_request(request_id, method, params))
            .send()
            .await
            .map_err(http_network_error)?;
        check_status(response.status())?;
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
                self.sessions
                    .lock()
                    .expect("mcp sessions")
                    .entry(id.into())
                    .or_default()
                    .session_id = Some(value.into());
            }
        }
        let limit = self.config(id)?.max_response_bytes;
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
    async fn initialized_notification(&self, id: &str) -> Result<()> {
        let mut response = self
            .request_builder(id, reqwest::Method::POST)
            .await?
            .json(&build_mcp_json_rpc_notification(
                "notifications/initialized",
                json!({}),
            ))
            .send()
            .await
            .map_err(http_network_error)?;
        check_status(response.status())?;
        let mut received = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(http_network_error)? {
            received += chunk.len() as u64;
            ensure!(
                received <= self.config(id)?.max_response_bytes,
                "mcp.operator.transport.response_too_large"
            );
            ensure!(
                chunk.iter().all(u8::is_ascii_whitespace),
                "mcp.operator.transport.protocol_invalid"
            );
        }
        Ok(())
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
                .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?;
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
impl McpClientPort for McpHttpClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.write().await;
        if self.capabilities(id).is_ok() {
            return self.configured_status(id);
        }
        self.sessions.lock().expect("mcp sessions").remove(id);
        let result: Result<String> = async {
            let result = self
                .send_json_rpc(id, "initialize", mcp_initialize_params("2025-06-18"))
                .await?;
            let caps = negotiate_mcp_initialize(&result)?;
            let selected_protocol = caps.protocol_version.clone();
            self.sessions
                .lock()
                .expect("mcp sessions")
                .entry(id.clone())
                .or_default()
                .capabilities = Some(caps);
            self.initialized_notification(id).await?;
            Ok(selected_protocol)
        }
        .await;
        let status = McpConnectionStatus {
            server_id: id.clone(),
            state: if result.is_ok() { "ready" } else { "degraded" }.into(),
            message: match &result {
                Ok(selected) => format!("MCP HTTP server initialized; protocol_version={selected}"),
                Err(error) => normalize_http_mcp_error(error).to_string(),
            },
        };
        self.set_status(status.clone());
        if let Err(error) = result {
            self.sessions.lock().expect("mcp sessions").remove(id);
            return Err(normalize_http_mcp_error(&error));
        }
        Ok(status)
    }
    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        let id = &request.server_id;
        let _guard = self.gate(id)?.write().await;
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
        let _guard = self.gate(id)?.write().await;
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
        let _guard = self.gate(id)?.write().await;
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
        // Tool requests share the initialized session and use unique atomic RPC IDs.
        // Initialization, catalogs and close retain exclusive access.
        let _guard = self.gate(id)?.read().await;
        ensure!(self.capabilities(id)?.tools, "mcp.capability_not_supported");
        let arguments: Value = serde_json::from_str(&request.input_json)?;
        map_mcp_tool_call_result(
            self.send_json_rpc(
                id,
                "tools/call",
                json!({"name":request.raw_tool_name,"arguments":arguments}),
            )
            .await?,
            &request,
        )
    }
    async fn connection_status(&self, id: &str) -> Result<McpConnectionStatus> {
        self.configured_status(id)
    }
    async fn close(&self, id: &str) -> Result<()> {
        let _guard = self.gate(id)?.write().await;
        let session = self.sessions.lock().expect("mcp sessions").get(id).cloned();
        let result = async {
            if session.is_some_and(|session| session.session_id.is_some()) {
                let response = self
                    .request_builder(id, reqwest::Method::DELETE)
                    .await?
                    .send()
                    .await
                    .map_err(http_network_error)?;
                if !matches!(response.status().as_u16(), 404 | 405 | 501) {
                    check_status(response.status())?;
                }
            }
            Ok(())
        }
        .await;
        self.sessions.lock().expect("mcp sessions").remove(id);
        self.statuses.lock().expect("mcp status").remove(id);
        result
    }
}
fn check_status(status: reqwest::StatusCode) -> Result<()> {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(anyhow!("mcp.operator.transport.unauthorized"));
    }
    ensure!(status.is_success(), "mcp.operator.transport.connect_failed");
    Ok(())
}
fn http_network_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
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
