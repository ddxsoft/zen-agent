use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_app::{
    http_mcp_trust_policy_for_test, stdio_mcp_trust_policy_for_test, McpOperatorConfigCatalogInput,
    McpOperatorConfigInput, ReadMcpResourceRequest, RuntimeTestBuilder,
};
use zen_agent_ports::{
    McpClientPort, McpConnectionStatus, McpInitializeRequest, McpInvokeToolRequest,
    McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest, McpReadResourceRequest,
    McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
};

#[derive(Debug, Default)]
struct CountingClient {
    calls: AtomicUsize,
}

impl CountingClient {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn called(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl McpClientPort for CountingClient {
    async fn initialize(&self, request: McpInitializeRequest) -> Result<McpConnectionStatus> {
        self.called();
        Ok(McpConnectionStatus {
            server_id: request.server_id,
            state: "ready".to_owned(),
            message: "ready".to_owned(),
        })
    }

    async fn list_tools(&self, _: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        self.called();
        Ok(Vec::new())
    }

    async fn list_resources(
        &self,
        _: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        self.called();
        Ok(Vec::new())
    }

    async fn read_resource(
        &self,
        request: McpReadResourceRequest,
    ) -> Result<McpReadResourceResult> {
        self.called();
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
        self.called();
        Ok(McpInvokeToolResult {
            is_error: false,
            output_json: "{}".to_owned(),
            original_bytes: 2,
            returned_bytes: 2,
            truncated: false,
            server_id: request.server_id,
            raw_tool_name: request.raw_tool_name,
        })
    }

    async fn connection_status(&self, server_id: &str) -> Result<McpConnectionStatus> {
        self.called();
        Ok(McpConnectionStatus {
            server_id: server_id.to_owned(),
            state: "ready".to_owned(),
            message: "ready".to_owned(),
        })
    }

    async fn close(&self, _: &str) -> Result<()> {
        self.called();
        Ok(())
    }
}

#[tokio::test]
async fn stdio_operator_and_resource_calls_require_context_without_client_use() -> Result<()> {
    let client = Arc::new(CountingClient::default());
    let app = RuntimeTestBuilder::sqlite()
        .build_mcp_operator_with_config(
            client.clone(),
            McpOperatorConfigCatalogInput {
                configs: vec![operator_config("docs", "stdio")],
                errors: Vec::new(),
            },
            vec![stdio_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000901",
                "mcp.docs",
            )?],
        )
        .await?;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("docs")
        .await?;
    assert_eq!(evidence.reason_code, "mcp.stdio_session_context_required");
    let catalog_error = app
        .extensions()
        .current_mcp_catalog_snapshot_for_operator("docs".to_owned())
        .await
        .unwrap_err();
    assert_eq!(
        catalog_error.to_string(),
        "mcp.stdio_session_context_required"
    );
    let error = app
        .read_mcp_resource_for_test(ReadMcpResourceRequest {
            server_id: "docs".to_owned(),
            resource_uri: "fixture://readme".to_owned(),
            allowed_uri_prefixes: vec!["mcp://docs/fixture://".to_owned()],
            max_result_bytes: 1024,
        })
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "mcp.stdio_session_context_required");
    assert_eq!(client.calls(), 0);
    Ok(())
}

#[tokio::test]
async fn http_operator_calls_still_use_context_free_client() -> Result<()> {
    let client = Arc::new(CountingClient::default());
    let app = RuntimeTestBuilder::sqlite()
        .build_mcp_operator_with_config(
            client.clone(),
            McpOperatorConfigCatalogInput {
                configs: vec![operator_config("docs_http", "http")],
                errors: Vec::new(),
            },
            vec![http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000902",
                "mcp.docs_http",
            )?],
        )
        .await?;

    let evidence = app
        .diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;

    assert_eq!(evidence.reason_code, "mcp.operator.check.succeeded");
    assert!(client.calls() >= 3);
    Ok(())
}

#[test]
fn product_stdio_sources_contain_no_host_process_or_session_map() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let session =
        std::fs::read_to_string(root.join("zen-agent-adapters/src/mcp_stdio_session.rs")).unwrap();
    let client = std::fs::read_to_string(root.join("zen-agent-adapters/src/mcp_stdio.rs")).unwrap();
    for forbidden in ["tokio::process::Command", "Command::new", "process.spawn()"] {
        assert!(!session.contains(forbidden), "{forbidden}");
        assert!(!client.contains(forbidden), "{forbidden}");
    }
    assert!(!client.contains("BTreeMap<String, McpStdioSession>"));

    let dispatcher = root.join("zen-agent-app/src/app/services/tool/container_dispatcher");
    let continuation = std::fs::read_to_string(dispatcher.join("process/continuation.rs")).unwrap();
    let dispatch = std::fs::read_to_string(dispatcher.join("mod.rs")).unwrap();
    assert!(continuation.contains(".initialize_mcp_stdio_session("));
    assert!(dispatch.contains(".invoke_mcp_stdio_tool("));
}

fn operator_config(server_id: &str, transport: &str) -> McpOperatorConfigInput {
    McpOperatorConfigInput {
        server_id: server_id.to_owned(),
        display_name: server_id.to_owned(),
        enabled: true,
        transport: transport.to_owned(),
        command: (transport == "stdio").then(|| "fixture-mcp".to_owned()),
        runtime_kind: None,
        script_entrypoint: None,
        runtime_resolution: None,
        endpoint_url: (transport != "stdio").then(|| "https://mcp.example.test/rpc".to_owned()),
        args: Vec::new(),
        working_dir: None,
        env_keys: Vec::new(),
        credential_ref: None,
        header_ref_names: Vec::new(),
        credential_env_keys: Vec::new(),
        timeout_secs: 5,
        connect_timeout_secs: 2,
        request_timeout_secs: 2,
        tool_execution_timeout_secs: 30,
        max_response_bytes: 1024,
        allow_localhost: false,
        startup_policy: "manual".to_owned(),
        allowed_tool_name_prefixes: vec![server_id.to_owned()],
        allowed_tool_names: Vec::new(),
        allowed_resource_uri_prefixes: vec!["fixture://".to_owned()],
        read_only: true,
        operator_attest_read_only: false,
        trust_state: None,
        oauth_registration: None,
        ..Default::default()
    }
}
