use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tokio::process::Command;
use zen_agent_domain::{
    ManagedRuntimeKind, McpConnectionState, RuntimeResolutionEvidence, RuntimeResolutionState,
};
use zen_agent_ports::{
    McpClientPort, McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest,
    McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest,
    McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

use crate::mcp_protocol::{bound_mcp_json_output, build_mcp_json_rpc_request};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStdioServerConfig {
    pub server_id: String,
    pub command: String,
    pub args: Vec<String>,
    pub working_dir: Option<PathBuf>,
    pub timeout_secs: u64,
    pub runtime_kind: Option<ManagedRuntimeKind>,
    pub script_entrypoint: Option<String>,
    pub runtime_resolution: Option<RuntimeResolutionEvidence>,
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
    resource_contents: Vec<FakeMcpResourceContent>,
    tool_outputs: Vec<FakeMcpToolOutput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FakeMcpResourceContent {
    pub uri: String,
    pub content_json: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FakeMcpToolOutput {
    pub raw_tool_name: String,
    pub output_json: String,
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
        Self::fake_for_test_with_runtime(server_id, tools, resources, Vec::new(), Vec::new())
    }

    pub fn fake_for_test_with_runtime(
        server_id: impl Into<String>,
        tools: Vec<McpToolDescriptor>,
        resources: Vec<McpResourceDescriptor>,
        resource_contents: Vec<FakeMcpResourceContent>,
        tool_outputs: Vec<FakeMcpToolOutput>,
    ) -> Self {
        let server_id = server_id.into();
        let config = McpStdioServerConfig {
            server_id: server_id.clone(),
            command: "<fake>".to_owned(),
            args: Vec::new(),
            working_dir: None,
            timeout_secs: 1,
            runtime_kind: None,
            script_entrypoint: None,
            runtime_resolution: None,
        };
        let mut catalogs = BTreeMap::new();
        catalogs.insert(
            server_id,
            FakeMcpCatalog {
                tools,
                resources,
                resource_contents,
                tool_outputs,
            },
        );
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
        command.args(command_args(config)?);
        if let Some(working_dir) = &config.working_dir {
            command.current_dir(working_dir);
        }
        command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        match command.spawn() {
            Ok(mut child) => {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(config.timeout_secs.max(1).min(5)),
                    child.wait(),
                )
                .await;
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
        Err(anyhow!(
            "MCP list_tools stdio protocol is not implemented yet"
        ))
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
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        let status = self.configured_status(&request.server_id)?;
        if let McpClientMode::Fake(catalogs) = self.mode.as_ref() {
            if status.state != McpConnectionState::Ready.as_str() {
                return Err(anyhow!("MCP server is not initialized"));
            }
            let catalog = catalogs
                .get(&request.server_id)
                .ok_or_else(|| anyhow!("unknown MCP server: {}", request.server_id))?;
            let content = catalog
                .resource_contents
                .iter()
                .find(|content| content.uri == request.resource_uri)
                .ok_or_else(|| anyhow!("unknown MCP resource: {}", request.resource_uri))?;
            let (content_json, original_bytes, returned_bytes, truncated) =
                bound_mcp_json_output(content.content_json.clone(), request.max_result_bytes);
            return Ok(McpReadResourceResult {
                content_json,
                original_bytes,
                returned_bytes,
                truncated,
                server_id: request.server_id,
                resource_uri: request.resource_uri,
            });
        }

        let _request = build_mcp_json_rpc_request(
            "resources/read",
            serde_json::json!({ "uri": request.resource_uri }),
        );
        Err(anyhow!(
            "MCP read_resource stdio protocol is not implemented yet"
        ))
    }

    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        let status = self.configured_status(&request.server_id)?;
        if let McpClientMode::Fake(catalogs) = self.mode.as_ref() {
            if status.state != McpConnectionState::Ready.as_str() {
                return Err(anyhow!("MCP server is not initialized"));
            }
            let catalog = catalogs
                .get(&request.server_id)
                .ok_or_else(|| anyhow!("unknown MCP server: {}", request.server_id))?;
            let output = catalog
                .tool_outputs
                .iter()
                .find(|output| output.raw_tool_name == request.raw_tool_name)
                .ok_or_else(|| anyhow!("unknown MCP tool: {}", request.raw_tool_name))?;
            let (output_json, original_bytes, returned_bytes, truncated) =
                bound_mcp_json_output(output.output_json.clone(), request.max_result_bytes);
            return Ok(McpInvokeToolResult {
                output_json,
                original_bytes,
                returned_bytes,
                truncated,
                server_id: request.server_id,
                raw_tool_name: request.raw_tool_name,
            });
        }

        let input_json: serde_json::Value = serde_json::from_str(&request.input_json)?;
        let _request = build_mcp_json_rpc_request(
            "tools/call",
            serde_json::json!({ "name": request.raw_tool_name, "arguments": input_json }),
        );
        Err(anyhow!(
            "MCP invoke_tool stdio protocol is not implemented yet"
        ))
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        self.configured_status(server_id)
    }

    async fn close(&self, server_id: &str) -> Result<()> {
        let _ = self.configured_status(server_id)?;
        Ok(())
    }
}

fn command_args(config: &McpStdioServerConfig) -> Result<Vec<String>> {
    if config.runtime_kind.is_none() {
        return Ok(config.args.clone());
    }
    let runtime_resolution = config
        .runtime_resolution
        .as_ref()
        .ok_or_else(|| anyhow!("MCP stdio runtime evidence is missing"))?;
    if runtime_resolution.state != RuntimeResolutionState::Ready {
        return Err(anyhow!("MCP stdio runtime is not ready"));
    }
    let script_entrypoint = config
        .script_entrypoint
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow!("MCP stdio script_entrypoint is missing"))?;
    let script_path = if let Some(working_dir) = &config.working_dir {
        let root = working_dir.canonicalize()?;
        let candidate = root.join(script_entrypoint);
        let canonical = candidate.canonicalize()?;
        if !canonical.starts_with(&root) || !canonical.is_file() {
            return Err(anyhow!("MCP stdio script_entrypoint escapes working_dir"));
        }
        canonical.to_string_lossy().to_string()
    } else {
        script_entrypoint.to_owned()
    };
    let mut args = Vec::with_capacity(config.args.len() + 1);
    if is_powershell_command(&config.command) {
        args.push("-File".to_owned());
    }
    args.push(script_path);
    args.extend(config.args.clone());
    Ok(args)
}

pub fn mcp_stdio_command_args_for_test(config: &McpStdioServerConfig) -> Result<Vec<String>> {
    command_args(config)
}

fn is_powershell_command(command: &str) -> bool {
    let name = std::path::Path::new(command)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(command)
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe"
    )
}
