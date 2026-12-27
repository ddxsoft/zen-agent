use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_adapters::{
    build_mcp_mutation_preview, FakeMcpToolOutput, McpStdioClient, McpToolExecutor,
};
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{
    ExecutionCancellationSafety, McpClientPort, McpConnectionStatus, McpInitializeRequest,
    McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest, McpListToolsRequest,
    McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor, McpToolDescriptor,
    ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort,
};

#[tokio::test]
async fn mcp_is_error_is_a_failed_tool_result() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime("docs",vec![],vec![],vec![],vec![FakeMcpToolOutput {raw_tool_name:"search".into(),output_json:serde_json::json!({"isError":true,"content":[{"type":"text","text":"invalid arguments"}]}).to_string()}]));
    mcp.initialize(McpInitializeRequest {
        server_id: "docs".into(),
    })
    .await?;
    let result = McpToolExecutor::new(mcp)
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.docs.search".into(),
            input_json: "{}".into(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::Mcp),
        })
        .await?;
    assert!(result.is_failed());
    Ok(())
}

#[tokio::test]
async fn final_executor_envelope_obeys_server_budget_even_with_escaped_remote_errors() -> Result<()>
{
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs", vec![], vec![], vec![], vec![FakeMcpToolOutput {
            raw_tool_name: "search".into(),
            output_json: serde_json::json!({"isError":true,"content":[{"type":"text","text":"\"中文\n\\".repeat(1024)}]}).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "docs".into(),
    })
    .await?;
    for budget in [96, 128, 512, 1024] {
        let executor = McpToolExecutor::new_with_transport_and_result_bound_maps(
            mcp.clone(),
            Default::default(),
            [("docs".into(), budget)].into(),
        );
        let result = executor
            .execute_tool(ToolExecutionRequest {
                max_result_bytes: None,
                tool_name: "mcp.docs.search".into(),
                input_json: "{}".into(),
                context: ToolExecutionContext::test_default(),
                backend: Some(ToolBackend::Mcp),
            })
            .await?;
        assert!(result.is_failed());
        assert!(
            result.output_json.len() <= budget,
            "{} exceeds {budget}",
            result.output_json.len()
        );
        let value: serde_json::Value = serde_json::from_str(&result.output_json)?;
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
        assert_eq!(value["truncated"], true);
    }
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_invokes_raw_tool_from_normalized_name() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs",
        vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({ "type": "object" }).to_string(),
            read_only: true,
            read_only_hint: None,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "search_docs".to_owned(),
            output_json: serde_json::json!({ "matches": ["ok"] }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "docs".to_owned(),
    })
    .await?;
    let executor = McpToolExecutor::new(mcp);

    let result = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.docs.search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "ok" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::McpStdio),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "mcp_tool_output");
    assert_eq!(output["backend"], "mcp");
    assert_eq!(output["transport"], "stdio");
    assert_eq!(output["server_id"], "docs");
    assert_eq!(output["normalized_tool_name"], "mcp.docs.search_docs");
    assert_eq!(output["raw_tool_name"], "search_docs");
    assert_eq!(output["content_trust"], "untrusted_external_tool_output");
    assert_eq!(output["truncated"], false);
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_accepts_transport_neutral_backend_and_records_transport() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "docs_http",
        vec![McpToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: serde_json::json!({ "type": "object" }).to_string(),
            read_only: true,
            read_only_hint: None,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "search_docs".to_owned(),
            output_json: serde_json::json!({ "matches": ["ok"] }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "docs_http".to_owned(),
    })
    .await?;
    let executor = McpToolExecutor::new_with_transport_map(
        mcp,
        [("docs_http".to_owned(), "http".to_owned())].into(),
    );

    let result = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.docs_http.search_docs".to_owned(),
            input_json: serde_json::json!({ "query": "ok" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::Mcp),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["contract_kind"], "mcp_tool_output");
    assert_eq!(output["backend"], "mcp");
    assert_eq!(output["transport"], "http");
    assert_eq!(output["server_id"], "docs_http");
    assert_eq!(output["normalized_tool_name"], "mcp.docs_http.search_docs");
    assert_eq!(output["raw_tool_name"], "search_docs");
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_rejects_malformed_normalized_names() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test(
        "docs",
        Vec::new(),
        Vec::new(),
    ));
    let executor = McpToolExecutor::new(mcp);

    let error = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.docs".to_owned(),
            input_json: "{}".to_owned(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::McpStdio),
        })
        .await
        .expect_err("malformed name should fail");

    assert!(error.to_string().contains("malformed MCP tool name"));
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_rejects_mutation_without_canonical_preview() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "patcher",
        vec![McpToolDescriptor {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            input_schema_json: serde_json::json!({ "type": "object" }).to_string(),
            read_only: false,
            read_only_hint: None,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "apply_patch".to_owned(),
            output_json: serde_json::json!({ "status": "ok" }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "patcher".to_owned(),
    })
    .await?;
    let executor = McpToolExecutor::new(mcp);
    let mut context = ToolExecutionContext::test_default();
    context.sandbox_profile = SandboxProfile::filesystem_write();

    let error = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.patcher.apply_patch".to_owned(),
            input_json: serde_json::json!({
                "path": "src/lib.rs",
                "patch": "@@ -1 +1 @@"
            })
            .to_string(),
            context,
            backend: Some(ToolBackend::McpStdio),
        })
        .await
        .expect_err("mutation without preview should fail");

    assert!(error.to_string().contains("mcp.tool.preview_insufficient"));
    Ok(())
}

#[test]
fn mcp_mutation_preview_digest_is_canonical_and_redacted() -> Result<()> {
    let first = build_mcp_mutation_preview(
        &serde_json::json!({
            "path": "src/lib.rs",
            "patch": "@@ -1 +1 @@",
            "token": "ACCESS_TOKEN_M3_SENTINEL",
            "nested": {
                "password": "PASSWORD_M3_SENTINEL",
                "safe": "kept"
            }
        })
        .to_string(),
    )?;
    let second = build_mcp_mutation_preview(
        &serde_json::json!({
            "nested": {
                "safe": "kept",
                "password": "PASSWORD_M3_SENTINEL"
            },
            "token": "ACCESS_TOKEN_M3_SENTINEL",
            "patch": "@@ -1 +1 @@",
            "path": "src/lib.rs"
        })
        .to_string(),
    )?;

    assert_eq!(first.input_digest, second.input_digest);
    assert_eq!(first.summary_json, second.summary_json);
    assert!(first.summary_json.contains("src/lib.rs"));
    assert!(!first.summary_json.contains("ACCESS_TOKEN_M3_SENTINEL"));
    assert!(!first.summary_json.contains("PASSWORD_M3_SENTINEL"));
    Ok(())
}

#[tokio::test]
async fn workspace_binding_mcp_mutation_resolves_paths_from_working_directory() -> Result<()> {
    let root = std::env::temp_dir().join(format!("zen-agent-mcp-binding-{}", uuid::Uuid::new_v4()));
    let cwd = root.join("nested");
    std::fs::create_dir_all(&cwd)?;
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "patcher",
        vec![McpToolDescriptor {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            input_schema_json: serde_json::json!({ "type": "object" }).to_string(),
            read_only: false,
            read_only_hint: None,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "apply_patch".to_owned(),
            output_json: serde_json::json!({ "status": "ok" }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "patcher".to_owned(),
    })
    .await?;
    let executor = McpToolExecutor::new(mcp);
    let mut context = ToolExecutionContext::test_default();
    context.authorization_root = root.clone();
    context.working_directory = cwd;
    context.sandbox_profile = SandboxProfile::filesystem_write();

    let accepted = mutation_input_with_preview(serde_json::json!({ "path": "note.txt" }))?;
    executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.patcher.apply_patch".to_owned(),
            input_json: accepted,
            context: context.clone(),
            backend: Some(ToolBackend::McpStdio),
        })
        .await?;

    let escaped = mutation_input_with_preview(serde_json::json!({ "path": "../../outside.txt" }))?;
    let error = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.patcher.apply_patch".to_owned(),
            input_json: escaped,
            context,
            backend: Some(ToolBackend::McpStdio),
        })
        .await
        .expect_err("path above authorization root must fail");
    assert!(error.to_string().contains("mcp.tool.path_out_of_scope"));
    Ok(())
}

fn mutation_input_with_preview(mut input: serde_json::Value) -> Result<String> {
    let preview = build_mcp_mutation_preview(&input.to_string())?;
    input["mcp_preview"] = serde_json::json!({ "input_digest": preview.input_digest });
    Ok(input.to_string())
}

#[derive(Debug)]
struct HangingMcpClient;

#[async_trait]
impl McpClientPort for HangingMcpClient {
    async fn initialize(&self, _: McpInitializeRequest) -> Result<McpConnectionStatus> {
        Err(anyhow::anyhow!("unused"))
    }

    async fn list_tools(&self, _: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        Err(anyhow::anyhow!("unused"))
    }

    async fn list_resources(
        &self,
        _: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        Err(anyhow::anyhow!("unused"))
    }

    async fn read_resource(&self, _: McpReadResourceRequest) -> Result<McpReadResourceResult> {
        Err(anyhow::anyhow!("unused"))
    }

    async fn invoke_tool(&self, _: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        std::future::pending().await
    }

    async fn connection_status(&self, _: &str) -> Result<McpConnectionStatus> {
        Err(anyhow::anyhow!("unused"))
    }

    async fn close(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn mcp_tool_executor_times_out_using_per_server_map() -> Result<()> {
    tokio::time::pause();
    let executor = McpToolExecutor::new_with_transport_result_bound_and_timeout_maps(
        Arc::new(HangingMcpClient),
        Default::default(),
        Default::default(),
        [("docs".to_owned(), 1_u64)].into(),
    );
    let request = ToolExecutionRequest {
        max_result_bytes: None,
        tool_name: "mcp.docs.search_docs".to_owned(),
        input_json: "{}".to_owned(),
        context: ToolExecutionContext::test_default(),
        backend: Some(ToolBackend::McpStdio),
    };
    let execution = tokio::spawn(async move { executor.execute_tool(request).await });
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(1)).await;
    let error = execution.await?.expect_err("must time out");
    assert_eq!(error.to_string(), "mcp.tool.execution_timeout");
    Ok(())
}

#[tokio::test]
async fn mcp_tool_executor_cancellation_safety_uses_per_server_timeout() -> Result<()> {
    let executor = McpToolExecutor::new_with_transport_result_bound_and_timeout_maps(
        Arc::new(HangingMcpClient),
        Default::default(),
        Default::default(),
        [("docs".to_owned(), 45_u64)].into(),
    );
    let request = ToolExecutionRequest {
        max_result_bytes: None,
        tool_name: "mcp.docs.search_docs".to_owned(),
        input_json: "{}".to_owned(),
        context: ToolExecutionContext::test_default(),
        backend: Some(ToolBackend::McpStdio),
    };
    assert_eq!(
        executor.cancellation_safety(&request),
        ExecutionCancellationSafety::BoundedOnly {
            max_wait: Duration::from_secs(45)
        }
    );
    Ok(())
}
