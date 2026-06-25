use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use reqwest::Url;
use zen_agent_domain::McpConnectionState;
use zen_agent_ports::{
    McpClientPort, McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest,
    McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest,
    McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

use crate::mcp_protocol::{
    build_mcp_json_rpc_request, extract_mcp_json_rpc_result, map_mcp_resource_read_result,
    map_mcp_resources_list_result, map_mcp_tool_call_result, map_mcp_tools_list_result,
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

#[derive(Debug, Clone)]
pub struct McpSseClient {
    configs: Arc<BTreeMap<String, McpSseServerConfig>>,
    statuses: Arc<Mutex<BTreeMap<String, McpConnectionStatus>>>,
    sessions: Arc<Mutex<BTreeMap<String, McpSseSession>>>,
    client: reqwest::Client,
}

#[derive(Debug, Clone)]
struct McpSseSession {
    request_endpoint_url: String,
    next_request_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSseEvent {
    event_type: String,
    data: String,
}

impl McpSseClient {
    pub fn new(configs: Vec<McpSseServerConfig>) -> Result<Self> {
        let connect_timeout_secs = configs
            .iter()
            .map(|config| config.connect_timeout_secs)
            .min()
            .unwrap_or(5);
        let request_timeout_secs = configs
            .iter()
            .map(|config| config.request_timeout_secs)
            .min()
            .unwrap_or(30);
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(connect_timeout_secs))
            .timeout(Duration::from_secs(request_timeout_secs))
            .build()?;
        Ok(Self {
            configs: Arc::new(
                configs
                    .into_iter()
                    .map(|config| (config.server_id.clone(), config))
                    .collect(),
            ),
            statuses: Arc::new(Mutex::new(BTreeMap::new())),
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
            client,
        })
    }

    fn config(&self, server_id: &str) -> Result<&McpSseServerConfig> {
        self.configs
            .get(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))
    }

    fn configured_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        self.config(server_id)?;
        Ok(self
            .statuses
            .lock()
            .expect("mcp sse status mutex")
            .get(server_id)
            .cloned()
            .unwrap_or_else(|| McpConnectionStatus {
                server_id: server_id.to_owned(),
                state: McpConnectionState::NotStarted.as_str().to_owned(),
                message: "not initialized".to_owned(),
            }))
    }

    fn set_status(&self, status: McpConnectionStatus) {
        self.statuses
            .lock()
            .expect("mcp sse status mutex")
            .insert(status.server_id.clone(), status);
    }

    fn ensure_ready(&self, server_id: &str) -> Result<()> {
        let status = self.configured_status(server_id)?;
        if status.state != McpConnectionState::Ready.as_str() {
            return Err(anyhow!("MCP server is not initialized"));
        }
        Ok(())
    }

    async fn send_json_rpc(
        &self,
        server_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let config = self.config(server_id)?;
        let (request_endpoint_url, request_id) = {
            let mut sessions = self.sessions.lock().expect("mcp sse session mutex");
            let session = sessions
                .get_mut(server_id)
                .ok_or_else(|| anyhow!("mcp.sse.session_missing"))?;
            let request_id = session.next_request_id;
            session.next_request_id += 1;
            (session.request_endpoint_url.clone(), request_id)
        };
        let response = self
            .client
            .post(&request_endpoint_url)
            .json(&build_mcp_json_rpc_request(request_id, method, params))
            .send()
            .await
            .map_err(map_reqwest_error)?;
        let status = response.status();
        if !status.is_success() {
            return Err(anyhow!("mcp.sse.stream_closed"));
        }
        let body = response.text().await.map_err(map_reqwest_error)?;
        let event = parse_first_sse_event(&body, config.max_response_bytes)?;
        if event.event_type != "message" {
            return Err(anyhow!("mcp.sse.event_malformed"));
        }
        let response_json: serde_json::Value =
            serde_json::from_str(&event.data).map_err(|_| anyhow!("mcp.sse.event_malformed"))?;
        let response_id = response_json
            .get("id")
            .and_then(|value| value.as_u64())
            .ok_or_else(|| anyhow!("mcp.sse.response_unmatched"))?;
        if response_id != request_id {
            return Err(anyhow!("mcp.sse.response_unmatched"));
        }
        extract_mcp_json_rpc_result(response_json).map_err(|_| anyhow!("mcp.sse.event_malformed"))
    }
}

#[async_trait]
impl McpClientPort for McpSseClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        let result = async {
            let config = self.config(&request.server_id)?;
            validate_sse_endpoint(config)?;
            let response = self
                .client
                .get(&config.endpoint_url)
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .send()
                .await
                .map_err(map_reqwest_error)?;
            if !response.status().is_success() {
                return Err(anyhow!("mcp.sse.stream_closed"));
            }
            if let Some(content_type) = response.headers().get(reqwest::header::CONTENT_TYPE) {
                let content_type = content_type.to_str().unwrap_or_default();
                if !content_type.starts_with("text/event-stream") {
                    return Err(anyhow!("mcp.sse.event_malformed"));
                }
            }
            let body = response.text().await.map_err(map_reqwest_error)?;
            let event = parse_first_sse_event(&body, config.max_response_bytes)?;
            if event.event_type != "endpoint" {
                return Err(anyhow!("mcp.sse.session_missing"));
            }
            let request_endpoint_url = resolve_request_endpoint(&config.endpoint_url, &event.data)?;
            self.sessions
                .lock()
                .expect("mcp sse session mutex")
                .insert(
                    request.server_id.clone(),
                    McpSseSession {
                        request_endpoint_url,
                        next_request_id: 1,
                    },
                );
            Ok(())
        }
        .await;

        match result {
            Ok(_) => {
                let status = McpConnectionStatus {
                    server_id: request.server_id,
                    state: McpConnectionState::Ready.as_str().to_owned(),
                    message: "MCP SSE server initialized".to_owned(),
                };
                self.set_status(status.clone());
                Ok(status)
            }
            Err(error) => {
                let reason = classify_sse_mcp_error(&error);
                let status = McpConnectionStatus {
                    server_id: request.server_id,
                    state: McpConnectionState::Degraded.as_str().to_owned(),
                    message: reason.to_owned(),
                };
                self.set_status(status);
                Err(anyhow!("{reason}"))
            }
        }
    }

    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        self.ensure_ready(&request.server_id)?;
        let result = self
            .send_json_rpc(&request.server_id, "tools/list", serde_json::json!({}))
            .await?;
        map_mcp_tools_list_result(result)
    }

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        self.ensure_ready(&request.server_id)?;
        let result = self
            .send_json_rpc(&request.server_id, "resources/list", serde_json::json!({}))
            .await?;
        map_mcp_resources_list_result(result)
    }

    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        self.ensure_ready(&request.server_id)?;
        let result = self
            .send_json_rpc(
                &request.server_id,
                "resources/read",
                serde_json::json!({ "uri": request.resource_uri }),
            )
            .await?;
        map_mcp_resource_read_result(result, &request)
    }

    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        self.ensure_ready(&request.server_id)?;
        let input_json: serde_json::Value = serde_json::from_str(&request.input_json)?;
        let result = self
            .send_json_rpc(
                &request.server_id,
                "tools/call",
                serde_json::json!({ "name": request.raw_tool_name, "arguments": input_json }),
            )
            .await?;
        map_mcp_tool_call_result(result, &request)
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        self.configured_status(server_id)
    }

    async fn close(&self, server_id: &str) -> Result<()> {
        self.config(server_id)?;
        self.statuses
            .lock()
            .expect("mcp sse status mutex")
            .remove(server_id);
        self.sessions
            .lock()
            .expect("mcp sse session mutex")
            .remove(server_id);
        Ok(())
    }
}

fn validate_sse_endpoint(config: &McpSseServerConfig) -> Result<()> {
    let url = Url::parse(&config.endpoint_url).map_err(|_| anyhow!("mcp.sse.endpoint_untrusted"))?;
    let scheme = url.scheme();
    let is_loopback = url.host_str().is_some_and(|host| {
        matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
    });
    if scheme == "https" || (scheme == "http" && is_loopback) {
        Ok(())
    } else {
        Err(anyhow!("mcp.sse.endpoint_untrusted"))
    }
}

fn parse_first_sse_event(body: &str, max_response_bytes: u64) -> Result<ParsedSseEvent> {
    if body.is_empty() {
        return Err(anyhow!("mcp.sse.stream_closed"));
    }
    if body.len() as u64 > max_response_bytes {
        return Err(anyhow!("mcp.sse.event_too_large"));
    }
    let first = body.split("\n\n").next().unwrap_or_default();
    if first.trim().is_empty() {
        return Err(anyhow!("mcp.sse.stream_closed"));
    }
    let event_type = first
        .lines()
        .find_map(|line| line.strip_prefix("event:"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("message")
        .to_owned();
    let data = first
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    if data.is_empty() {
        return Err(anyhow!("mcp.sse.event_malformed"));
    }
    if data.len() as u64 > max_response_bytes {
        return Err(anyhow!("mcp.sse.event_too_large"));
    }
    Ok(ParsedSseEvent { event_type, data })
}

fn resolve_request_endpoint(base_url: &str, endpoint: &str) -> Result<String> {
    let base = Url::parse(base_url).map_err(|_| anyhow!("mcp.sse.endpoint_untrusted"))?;
    let endpoint = endpoint.trim();
    let resolved = if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        Url::parse(endpoint).map_err(|_| anyhow!("mcp.sse.session_missing"))?
    } else {
        base.join(endpoint)
            .map_err(|_| anyhow!("mcp.sse.session_missing"))?
    };
    if resolved.scheme() != base.scheme()
        || resolved.host_str() != base.host_str()
        || resolved.port_or_known_default() != base.port_or_known_default()
    {
        return Err(anyhow!("mcp.sse.endpoint_untrusted"));
    }
    Ok(resolved.to_string())
}

fn map_reqwest_error(error: reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        anyhow!("mcp.sse.request_timeout")
    } else {
        anyhow!("mcp.sse.stream_closed")
    }
}

fn classify_sse_mcp_error(error: &anyhow::Error) -> &'static str {
    let message = error.to_string().to_ascii_lowercase();
    if message.contains("mcp.sse.endpoint_untrusted") {
        "mcp.sse.endpoint_untrusted"
    } else if message.contains("mcp.sse.session_missing") {
        "mcp.sse.session_missing"
    } else if message.contains("mcp.sse.event_too_large") {
        "mcp.sse.event_too_large"
    } else if message.contains("mcp.sse.response_unmatched") {
        "mcp.sse.response_unmatched"
    } else if message.contains("mcp.sse.request_timeout") || message.contains("timeout") {
        "mcp.sse.request_timeout"
    } else if message.contains("mcp.sse.stream_closed") {
        "mcp.sse.stream_closed"
    } else if message.contains("mcp.sse.event_malformed")
        || message.contains("json")
        || message.contains("protocol")
    {
        "mcp.sse.event_malformed"
    } else if message.contains("401") || message.contains("unauthorized") {
        "mcp.sse.negotiation_failed"
    } else if message.contains("timeout") {
        "mcp.sse.request_timeout"
    } else if message.contains("tls") || message.contains("certificate") {
        "mcp.sse.negotiation_failed"
    } else {
        "mcp.sse.negotiation_failed"
    }
}
