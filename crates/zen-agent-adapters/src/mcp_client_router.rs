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
    routes: Arc<std::sync::RwLock<BTreeMap<String, McpRoute>>>,
}

impl McpClientRouter {
    pub fn new(routes: Vec<McpRoute>) -> Result<Self> {
        let mapped = Self::validate_routes(routes)?;
        Ok(Self {
            routes: Arc::new(std::sync::RwLock::new(mapped)),
        })
    }

    pub fn replace_routes(&self, routes: Vec<McpRoute>) -> Result<()> {
        let mapped = Self::validate_routes(routes)?;
        *self
            .routes
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = mapped;
        Ok(())
    }

    fn validate_routes(routes: Vec<McpRoute>) -> Result<BTreeMap<String, McpRoute>> {
        let mut mapped = BTreeMap::new();
        for route in routes {
            if route.transport.eq_ignore_ascii_case("stdio") {
                return Err(anyhow!(MCP_STDIO_SESSION_CONTEXT_REQUIRED));
            }
            if mapped.insert(route.server_id.clone(), route).is_some() {
                return Err(anyhow!("duplicate MCP server route"));
            }
        }
        Ok(mapped)
    }

    fn route(&self, server_id: &str) -> Result<McpRoute> {
        self.routes
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(server_id)
            .cloned()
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

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyClient {
        label: &'static str,
    }

    #[async_trait]
    impl McpClientPort for DummyClient {
        async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
            Ok(McpConnectionStatus {
                server_id: request.server_id,
                state: "ready".to_owned(),
                message: self.label.to_owned(),
            })
        }

        async fn list_tools(
            &self,
            _request: McpListToolsRequest,
        ) -> Result<Vec<McpToolDescriptor>> {
            Ok(Vec::new())
        }

        async fn list_resources(
            &self,
            _request: McpListResourcesRequest,
        ) -> Result<Vec<McpResourceDescriptor>> {
            Ok(Vec::new())
        }

        async fn read_resource(
            &self,
            _request: McpReadResourceRequest,
        ) -> Result<McpReadResourceResult> {
            anyhow::bail!("unused")
        }

        async fn invoke_tool(&self, _request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
            anyhow::bail!("unused")
        }

        async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
            Ok(McpConnectionStatus {
                server_id: server_id.to_owned(),
                state: "ready".to_owned(),
                message: self.label.to_owned(),
            })
        }

        async fn close(&self, _server_id: &str) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn replace_routes_adds_updates_and_removes_routes() {
        let router = McpClientRouter::new(Vec::new()).unwrap();
        assert!(router.connection_status("docs").await.is_err());

        router
            .replace_routes(vec![McpRoute::new(
                "docs",
                "http",
                Arc::new(DummyClient { label: "v1" }),
            )])
            .unwrap();
        assert_eq!(
            router.connection_status("docs").await.unwrap().message,
            "v1"
        );

        router
            .replace_routes(vec![McpRoute::new(
                "docs",
                "http",
                Arc::new(DummyClient { label: "v2" }),
            )])
            .unwrap();
        assert_eq!(
            router.connection_status("docs").await.unwrap().message,
            "v2"
        );

        assert!(router
            .replace_routes(vec![McpRoute::new(
                "local",
                "stdio",
                Arc::new(DummyClient { label: "bad" }),
            )])
            .is_err());

        router.replace_routes(Vec::new()).unwrap();
        assert!(router.connection_status("docs").await.is_err());
    }
}
