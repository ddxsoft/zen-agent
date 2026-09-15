use std::{collections::BTreeMap, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_ports::{
    McpClientPort, McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest,
    McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest,
    McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
    MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};

#[derive(Clone)]
pub struct McpRoute {
    pub server_id: String,
    pub transport: String,
    pub client: Arc<dyn McpClientPort>,
}

impl McpRoute {
    pub fn new(
        server_id: impl Into<String>,
        transport: impl Into<String>,
        client: Arc<dyn McpClientPort>,
    ) -> Self {
        Self {
            server_id: server_id.into(),
            transport: transport.into(),
            client,
        }
    }
}

#[derive(Clone)]
pub struct McpClientRouter {
    routes: Arc<BTreeMap<String, McpRoute>>,
}

impl McpClientRouter {
    pub fn new(routes: Vec<McpRoute>) -> Result<Self> {
        let mut mapped = BTreeMap::new();
        for route in routes {
            if route.transport.eq_ignore_ascii_case("stdio") {
                return Err(anyhow!(MCP_STDIO_SESSION_CONTEXT_REQUIRED));
            }
            if mapped.insert(route.server_id.clone(), route).is_some() {
                return Err(anyhow!("duplicate MCP server route"));
            }
        }
        Ok(Self {
            routes: Arc::new(mapped),
        })
    }

    fn route(&self, server_id: &str) -> Result<&McpRoute> {
        self.routes
            .get(server_id)
            .ok_or_else(|| anyhow!("unknown MCP server: {server_id}"))
    }
}

#[async_trait]
impl McpClientPort for McpClientRouter {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        self.route(&request.server_id)?
            .client
            .initialize(request)
            .await
    }

    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        self.route(&request.server_id)?
            .client
            .list_tools(request)
            .await
    }

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        self.route(&request.server_id)?
            .client
            .list_resources(request)
            .await
    }

    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        self.route(&request.server_id)?
            .client
            .read_resource(request)
            .await
    }

    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        self.route(&request.server_id)?
            .client
            .invoke_tool(request)
            .await
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        self.route(server_id)?
            .client
            .connection_status(server_id)
            .await
    }

    async fn close(&self, server_id: &str) -> Result<()> {
        self.route(server_id)?.client.close(server_id).await
    }
}
