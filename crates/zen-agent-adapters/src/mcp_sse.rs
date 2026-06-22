use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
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
    client: reqwest::Client,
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
        let response = self
            .client
            .post(&config.endpoint_url)
            .json(&build_mcp_json_rpc_request(1, method, params))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(anyhow!("MCP SSE request failed with status {status}"));
        }
        let body = response.text().await?;
        if body.len() as u64 > config.max_response_bytes.max(1) * 1024 {
            return Err(anyhow!("MCP SSE response exceeds configured bound"));
        }
        let response_json: serde_json::Value = serde_json::from_str(&body)
            .map_err(|error| anyhow!("MCP SSE protocol_invalid: {error}"))?;
        extract_mcp_json_rpc_result(response_json)
            .map_err(|error| anyhow!("MCP SSE {}: {error}", classify_sse_mcp_error(&error)))
    }
}

#[async_trait]
impl McpClientPort for McpSseClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        let result = async {
            let config = self.config(&request.server_id)?;
            let response = self
                .client
                .get(&config.endpoint_url)
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .send()
                .await?;
            if !response.status().is_success() {
                return Err(anyhow!(
                    "MCP SSE stream failed with status {}",
                    response.status()
                ));
            }
            if let Some(content_type) = response.headers().get(reqwest::header::CONTENT_TYPE) {
                let content_type = content_type.to_str().unwrap_or_default();
                if !content_type.starts_with("text/event-stream") {
                    return Err(anyhow!("MCP SSE protocol_invalid content type"));
                }
            }
            let body = response.text().await?;
            let event = parse_first_sse_json_rpc_event(&body)
                .map_err(|error| anyhow!("MCP SSE protocol_invalid: {error}"))?;
            extract_mcp_json_rpc_result(event)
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
                let category = classify_sse_mcp_error(&error);
                let status = McpConnectionStatus {
                    server_id: request.server_id,
                    state: McpConnectionState::Degraded.as_str().to_owned(),
                    message: format!("MCP SSE {category}"),
                };
                self.set_status(status);
                Err(anyhow!("MCP SSE {category}: {error}"))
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
        Ok(())
    }
}

fn parse_first_sse_json_rpc_event(body: &str) -> Result<serde_json::Value> {
    let data = body
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n");
    if data.is_empty() {
        return Err(anyhow!("missing SSE data event"));
    }
    Ok(serde_json::from_str(&data)?)
}

fn classify_sse_mcp_error(error: &anyhow::Error) -> &'static str {
    let message = error.to_string().to_ascii_lowercase();
    if message.contains("401") || message.contains("unauthorized") {
        "unauthorized"
    } else if message.contains("timeout") {
        "timeout"
    } else if message.contains("tls") || message.contains("certificate") {
        "tls_failed"
    } else if message.contains("missing sse")
        || message.contains("missing mcp json-rpc result")
        || message.contains("protocol")
        || message.contains("json")
    {
        "protocol_invalid"
    } else {
        "connect_failed"
    }
}
