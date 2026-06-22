use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_app::{http_mcp_trust_policy_for_test, RuntimeTestBuilder};
use zen_agent_domain::{ManagedRuntimeKind, RuntimeResolutionState};
use zen_agent_ports::{
    McpClientPort, McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest,
    McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest,
    McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

#[tokio::test]
async fn mcp_operator_lists_toggles_and_checks_server_without_eager_startup() -> anyhow::Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(
            std::env::temp_dir().join(format!("zen-agent-mcp-operator-{}", uuid::Uuid::new_v4())),
        )
        .build_mcp_operator()
        .await?;

    let servers = service.extensions().list_mcp_servers_for_operator().await?;
    let docs = servers
        .iter()
        .find(|server| server.server_id == "docs")
        .expect("docs server");
    assert!(docs.enabled);
    assert_eq!(docs.runtime_state, "enabled");
    assert_eq!(docs.reason_code, "mcp.operator.config.ready");
    assert_eq!(docs.credential_refs, vec!["DOCS_TOKEN".to_owned()]);
    assert!(docs.latest_check.is_none());
    assert!(servers.iter().any(|server| {
        server.server_id == "broken.json" && server.reason_code == "mcp.operator.config.invalid"
    }));

    let disabled = service
        .extensions()
        .disable_mcp_server_for_operator("docs".to_owned(), Some("operator maintenance".to_owned()))
        .await?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.runtime_state, "disabled");
    assert_eq!(disabled.next_action.as_deref(), Some("enable"));

    let enabled = service
        .extensions()
        .enable_mcp_server_for_operator("docs".to_owned())
        .await?;
    assert!(enabled.enabled);
    assert_eq!(enabled.next_action.as_deref(), Some("check"));

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.tool_count, 1);
    assert_eq!(evidence.resource_count, 1);
    assert_eq!(evidence.redaction_marker, "credential_refs_only");
    assert!(evidence.config_digest.starts_with("sha256:"));

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs".to_owned())
        .await?;
    assert_eq!(
        inspected
            .latest_check
            .as_ref()
            .map(|check| check.evidence_id.as_str()),
        Some(evidence.evidence_id.as_str())
    );
    assert_eq!(inspected.runtime_state, "ready");

    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_requires_trusted_network_policy_before_connecting() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-missing-trust")?)
        .build_http_mcp_operator(mcp_client.clone(), None)
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.trust.missing_policy");
    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.network_egress_posture, "denied");
    assert_eq!(mcp_client.initialize_count(), 0);
    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(inspected.reason_code, "mcp.trust.missing_policy");
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("external-source-trust upsert --source-kind mcp --source-id mcp.docs_http --transport http --allow-network-egress")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_runs_when_trust_allows_transport_and_network() -> Result<()> {
    let mcp_client = CountingMcpClient::ready("docs_http");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-trusted")?)
        .build_http_mcp_operator(
            mcp_client.clone(),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000721",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert_eq!(evidence.transport, "http");
    assert_eq!(evidence.network_egress_posture, "allowed");
    assert_eq!(mcp_client.initialize_count(), 1);
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_transport_evidence_without_secret_values() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-evidence")?)
        .build_http_mcp_operator(
            CountingMcpClient::ready_with_catalog("docs_http", 2, 1),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000722",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "ready");
    assert_eq!(evidence.transport, "http");
    assert_eq!(
        evidence.endpoint_summary.as_deref(),
        Some("https://mcp.example.test")
    );
    assert_eq!(evidence.network_egress_posture, "allowed");
    assert_eq!(evidence.tls_policy, "required");
    assert_eq!(evidence.response_byte_bound, 65536);
    assert_eq!(
        evidence.credential_refs,
        vec![
            "credential.mcp.docs".to_owned(),
            "header:Authorization".to_owned()
        ]
    );
    let serialized = serde_json::to_string(&evidence)?;
    assert!(!serialized.contains("sk-live-secret"));
    assert!(!serialized.contains("Bearer"));

    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(
        inspected
            .latest_check
            .as_ref()
            .map(|check| check.transport.as_str()),
        Some("http")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_transport_error_category() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-unauthorized")?)
        .build_http_mcp_operator(
            CountingMcpClient::initialize_error("docs_http", "MCP HTTP unauthorized"),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000723",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "degraded");
    assert_eq!(evidence.reason_code, "mcp.operator.transport.unauthorized");
    assert_eq!(
        evidence.transport_error_category.as_deref(),
        Some("unauthorized")
    );
    Ok(())
}

#[tokio::test]
async fn mcp_operator_http_check_records_missing_credential_category() -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-check-missing-credential")?)
        .build_http_mcp_operator(
            CountingMcpClient::initialize_error(
                "docs_http",
                "mcp.operator.credential.missing: credential.mcp.docs",
            ),
            Some(http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000724",
                "mcp.docs_http",
            )?),
        )
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.runtime_state, "degraded");
    assert_eq!(evidence.reason_code, "mcp.operator.credential.missing");
    assert_eq!(evidence.transport_error_category.as_deref(), Some("credential_missing"));
    let inspected = service
        .extensions()
        .inspect_mcp_server_for_operator("docs_http".to_owned())
        .await?;
    assert_eq!(
        inspected.next_action.as_deref(),
        Some("Set ZEN_AGENT_MCP_DOCS_TOKEN, then run mcp check.")
    );
    Ok(())
}

#[tokio::test]
async fn runtime_declared_stdio_setup_needed_records_runtime_evidence_without_startup() -> Result<()>
{
    let mcp_client = CountingMcpClient::ready("runtime_docs");
    let service = RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-runtime-setup-needed")?)
        .build_runtime_mcp_operator(mcp_client.clone())
        .await?;

    let evidence = service
        .diagnostics()
        .check_mcp_server_for_operator("runtime_docs")
        .await?;

    assert_eq!(evidence.runtime_state, "blocked");
    assert_eq!(evidence.reason_code, "mcp.operator.runtime.setup_needed");
    assert_eq!(mcp_client.initialize_count(), 0);
    let runtime = evidence
        .runtime_resolution
        .as_ref()
        .expect("runtime evidence");
    assert_eq!(runtime.runtime_kind, ManagedRuntimeKind::Node);
    assert_eq!(runtime.state, RuntimeResolutionState::SetupNeeded);
    Ok(())
}

#[derive(Debug, Clone)]
struct CountingMcpClient {
    server_id: String,
    initialize_count: Arc<AtomicUsize>,
    tool_count: usize,
    resource_count: usize,
    initialize_error: Option<String>,
}

impl CountingMcpClient {
    fn ready(server_id: impl Into<String>) -> Arc<Self> {
        Self::ready_with_catalog(server_id, 1, 1)
    }

    fn ready_with_catalog(
        server_id: impl Into<String>,
        tool_count: usize,
        resource_count: usize,
    ) -> Arc<Self> {
        Arc::new(Self {
            server_id: server_id.into(),
            initialize_count: Arc::new(AtomicUsize::new(0)),
            tool_count,
            resource_count,
            initialize_error: None,
        })
    }

    fn initialize_error(server_id: impl Into<String>, message: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            server_id: server_id.into(),
            initialize_count: Arc::new(AtomicUsize::new(0)),
            tool_count: 0,
            resource_count: 0,
            initialize_error: Some(message.into()),
        })
    }

    fn initialize_count(&self) -> usize {
        self.initialize_count.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl McpClientPort for CountingMcpClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        self.initialize_count.fetch_add(1, Ordering::SeqCst);
        if let Some(error) = &self.initialize_error {
            return Err(anyhow!(error.clone()));
        }
        Ok(McpConnectionStatus {
            server_id: request.server_id,
            state: "ready".to_owned(),
            message: "counting MCP server initialized".to_owned(),
        })
    }

    async fn list_tools(&self, request: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        Ok((0..self.tool_count)
            .map(|index| McpToolDescriptor {
                name: format!("search_docs_{index}"),
                description: "Search docs".to_owned(),
                input_schema_json: "{}".to_owned(),
                read_only: true,
            })
            .collect())
    }

    async fn list_resources(
        &self,
        request: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        if request.server_id != self.server_id {
            return Err(anyhow!("unknown MCP server: {}", request.server_id));
        }
        Ok((0..self.resource_count)
            .map(|index| McpResourceDescriptor {
                uri: format!("https://mcp.example.test/resources/readme-{index}"),
                name: "Readme".to_owned(),
                content_type: Some("text/markdown".to_owned()),
            })
            .collect())
    }

    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        Ok(McpReadResourceResult {
            content_json: "{}".to_owned(),
            original_bytes: 2,
            returned_bytes: 2,
            truncated: false,
            server_id: request.server_id,
            resource_uri: request.resource_uri,
        })
    }

    async fn invoke_tool(&self, request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        Ok(McpInvokeToolResult {
            output_json: "{}".to_owned(),
            original_bytes: 2,
            returned_bytes: 2,
            truncated: false,
            server_id: request.server_id,
            raw_tool_name: request.raw_tool_name,
        })
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        Ok(McpConnectionStatus {
            server_id: server_id.to_owned(),
            state: "not_started".to_owned(),
            message: "not initialized".to_owned(),
        })
    }

    async fn close(&self, _server_id: &str) -> Result<()> {
        Ok(())
    }
}

fn unique_workspace(prefix: &str) -> Result<std::path::PathBuf> {
    Ok(std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4())))
}
