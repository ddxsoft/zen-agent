use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tokio::process::Command;
use zen_agent_domain::McpConnectionState;
use zen_agent_ports::{
    McpClientPort, McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest,
    McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest,
    McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

const MAX_MCP_FRAME_BYTES: usize = 128 * 1024;

pub fn encode_mcp_json_rpc_frame(value: &serde_json::Value) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(value)?;
    if body.len() > MAX_MCP_FRAME_BYTES {
        return Err(anyhow!("MCP frame exceeds {} bytes", MAX_MCP_FRAME_BYTES));
    }
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend(body);
    Ok(frame)
}

pub fn decode_mcp_json_rpc_frame(frame: &[u8]) -> Result<serde_json::Value> {
    let split = frame
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| anyhow!("missing MCP frame header terminator"))?;
    let header = std::str::from_utf8(&frame[..split])?;
    let content_length = header
        .lines()
        .find_map(|line| line.strip_prefix("Content-Length: "))
        .ok_or_else(|| anyhow!("missing MCP Content-Length header"))?
        .parse::<usize>()?;
    if content_length > MAX_MCP_FRAME_BYTES {
        return Err(anyhow!("MCP frame exceeds {} bytes", MAX_MCP_FRAME_BYTES));
    }
    let body_start = split + 4;
    let body_end = body_start + content_length;
    if frame.len() < body_end {
        return Err(anyhow!("incomplete MCP frame body"));
    }
    Ok(serde_json::from_slice(&frame[body_start..body_end])?)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStdioServerConfig {
    pub server_id: String,
    pub command: String,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct McpStdioClient {
    configs: Arc<BTreeMap<String, McpStdioServerConfig>>,
    statuses: Arc<Mutex<BTreeMap<String, McpConnectionStatus>>>,
    mode: Arc<McpClientMode>,
}

#[derive(Debug, Clone, Default)]
struct FakeMcpCatalog {
    tools: Vec<McpToolDescriptor>,
    resources: Vec<McpResourceDescriptor>,
}

#[derive(Debug, Clone)]
enum McpClientMode {
    Stdio,
    Fake(BTreeMap<String, FakeMcpCatalog>),
}

impl McpStdioClient {
    pub fn new(configs: Vec<McpStdioServerConfig>) -> Self {
        Self {
            configs: Arc::new(
                configs
                    .into_iter()
                    .map(|config| (config.server_id.clone(), config))
                    .collect(),
            ),
            statuses: Arc::new(Mutex::new(BTreeMap::new())),
            mode: Arc::new(McpClientMode::Stdio),
        }
    }

    pub fn fake_for_test(
        server_id: impl Into<String>,
        tools: Vec<McpToolDescriptor>,
        resources: Vec<McpResourceDescriptor>,
    ) -> Self {
        let server_id = server_id.into();
        let config = McpStdioServerConfig {
            server_id: server_id.clone(),
            command: "<fake>".to_owned(),
            args: Vec::new(),
            working_dir: None,
            timeout_secs: 1,
        };
        let mut catalogs = BTreeMap::new();
        catalogs.insert(server_id, FakeMcpCatalog { tools, resources });
        Self {
            configs: Arc::new([(config.server_id.clone(), config)].into_iter().collect()),
            statuses: Arc::new(Mutex::new(BTreeMap::new())),
            mode: Arc::new(McpClientMode::Fake(catalogs)),
        }
    }

    fn configured_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        if !self.configs.contains_key(server_id) {
            return Err(anyhow!("unknown MCP server: {server_id}"));
        }
        Ok(self
            .statuses
            .lock()
            .expect("mcp status mutex")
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
            .expect("mcp status mutex")
            .insert(status.server_id.clone(), status);
    }
}

fn bounded_message(message: impl AsRef<str>) -> String {
    let message = message.as_ref();
    if message.len() > 2048 {
        format!("{}...[truncated]", &message[..2048])
    } else {
        message.to_owned()
    }
}

#[async_trait]
impl McpClientPort for McpStdioClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        let _ = self.configured_status(&request.server_id)?;
        if matches!(self.mode.as_ref(), McpClientMode::Fake(_)) {
            let status = McpConnectionStatus {
                server_id: request.server_id.clone(),
                state: McpConnectionState::Ready.as_str().to_owned(),
                message: "fake MCP server initialized".to_owned(),
            };
            self.set_status(status.clone());
            return Ok(status);
        }

        let config = self
            .configs
            .get(&request.server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {}", request.server_id))?;
        let mut command = Command::new(&config.command);
        command.args(&config.args);
        if let Some(working_dir) = &config.working_dir {
            command.current_dir(working_dir);
        }
        command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        match command.spawn() {
            Ok(mut child) => {
                let _ = child.kill().await;
                let status = McpConnectionStatus {
                    server_id: request.server_id,
                    state: McpConnectionState::Degraded.as_str().to_owned(),
                    message: "MCP stdio protocol initialization is not implemented in M2"
                        .to_owned(),
                };
                self.set_status(status.clone());
                Err(anyhow!(status.message))
            }
            Err(error) => {
                let message = bounded_message(format!(
                    "failed to start MCP stdio server {}: {error}",
                    request.server_id
                ));
                let status = McpConnectionStatus {
                    server_id: request.server_id,
                    state: McpConnectionState::Degraded.as_str().to_owned(),
                    message: message.clone(),
                };
                self.set_status(status);
                Err(anyhow!(message))
            }
        }
    }

    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        let status = self.configured_status(&request.server_id)?;
        if let McpClientMode::Fake(catalogs) = self.mode.as_ref() {
            if status.state != McpConnectionState::Ready.as_str() {
                return Err(anyhow!("MCP server is not initialized"));
            }
            return Ok(catalogs
                .get(&request.server_id)
                .map(|catalog| catalog.tools.clone())
                .unwrap_or_default());
        }
        Err(anyhow!("MCP list_tools stdio protocol is not implemented yet"))
    }

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        let status = self.configured_status(&request.server_id)?;
        if let McpClientMode::Fake(catalogs) = self.mode.as_ref() {
            if status.state != McpConnectionState::Ready.as_str() {
                return Err(anyhow!("MCP server is not initialized"));
            }
            return Ok(catalogs
                .get(&request.server_id)
                .map(|catalog| catalog.resources.clone())
                .unwrap_or_default());
        }
        Err(anyhow!(
            "MCP list_resources stdio protocol is not implemented yet"
        ))
    }

    async fn read_resource(
        &self,
        _request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        Err(anyhow!("MCP read_resource is deferred to v0.6.2 M3"))
    }

    async fn invoke_tool(&self, _request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        Err(anyhow!("MCP invoke_tool is deferred to v0.6.2 M3"))
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        self.configured_status(server_id)
    }

    async fn close(&self, server_id: &str) -> Result<()> {
        let _ = self.configured_status(server_id)?;
        Ok(())
    }
}
