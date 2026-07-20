use std::{sync::Arc, time::Duration};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_adapters::{
    AnthropicCompatibleChatModel, LegacyToolCompatibilityExecutor,
    LocalPluginExecutableToolExecutor, LocalSkillExecutableToolExecutor, McpToolExecutor,
    NativeAndLegacyToolExecutor, NativeToolExecutor, OpenAiCompatibleChatModel, StubChatModel,
    StubToolExecutor,
};
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{
    ChatModelPort, ExecutionCancellationSafety, McpClientPort, McpConnectionStatus,
    McpInitializeRequest, McpInvokeToolRequest, McpInvokeToolResult, McpListResourcesRequest,
    McpListToolsRequest, McpReadResourceRequest, McpReadResourceResult, McpResourceDescriptor,
    McpToolDescriptor, ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort,
};

fn request(tool_name: &str, backend: ToolBackend) -> ToolExecutionRequest {
    ToolExecutionRequest {
        tool_name: tool_name.to_owned(),
        input_json: "{}".to_owned(),
        context: ToolExecutionContext::test_default(),
        backend: Some(backend),
    }
}

#[test]
fn production_model_and_tool_adapters_declare_locked_cancellation_safety() -> Result<()> {
    let openai = OpenAiCompatibleChatModel::new(
        "http://localhost".to_owned(),
        "test".to_owned(),
        "key".to_owned(),
        Duration::from_secs(1),
    )?;
    let anthropic = AnthropicCompatibleChatModel::new(
        "http://localhost".to_owned(),
        "test".to_owned(),
        "key".to_owned(),
        "2023-06-01".to_owned(),
        Duration::from_secs(1),
    )?;
    assert_eq!(
        StubChatModel.cancellation_safety(),
        ExecutionCancellationSafety::Cooperative
    );
    assert_eq!(
        openai.cancellation_safety(),
        ExecutionCancellationSafety::Cooperative
    );
    assert_eq!(
        anthropic.cancellation_safety(),
        ExecutionCancellationSafety::Cooperative
    );

    let shell = request("native.shell.run", ToolBackend::NativeBuiltin);
    let fs = request("native.fs.read", ToolBackend::NativeBuiltin);
    assert_eq!(
        NativeToolExecutor::for_p4_m3().cancellation_safety(&shell),
        ExecutionCancellationSafety::Cooperative
    );
    assert_eq!(
        NativeToolExecutor::for_p4_m3().cancellation_safety(&fs),
        ExecutionCancellationSafety::BoundedOnly {
            max_wait: Duration::from_secs(30)
        }
    );
    assert_eq!(
        StubToolExecutor.cancellation_safety(&fs),
        ExecutionCancellationSafety::Cooperative
    );
    assert_eq!(
        LegacyToolCompatibilityExecutor::for_p4_m3()
            .cancellation_safety(&request("legacy.echo", ToolBackend::LegacyCompat,)),
        ExecutionCancellationSafety::BoundedOnly {
            max_wait: Duration::from_secs(30)
        }
    );
    assert_eq!(
        LocalSkillExecutableToolExecutor::new(Vec::new()).cancellation_safety(&request(
            "skill.test.run",
            ToolBackend::LocalSkillExecutable,
        )),
        ExecutionCancellationSafety::Cooperative
    );
    assert_eq!(
        LocalPluginExecutableToolExecutor::new(Vec::new()).cancellation_safety(&request(
            "plugin.test.run",
            ToolBackend::LocalPluginExecutable,
        )),
        ExecutionCancellationSafety::Cooperative
    );
    assert_eq!(
        NativeAndLegacyToolExecutor::for_p4_m3().cancellation_safety(&shell),
        ExecutionCancellationSafety::Cooperative
    );
    Ok(())
}

#[derive(Debug)]
struct NeverMcpClient;

#[async_trait]
impl McpClientPort for NeverMcpClient {
    async fn initialize(&self, _: McpInitializeRequest) -> Result<McpConnectionStatus> {
        Err(anyhow!("unused"))
    }

    async fn list_tools(&self, _: McpListToolsRequest) -> Result<Vec<McpToolDescriptor>> {
        Err(anyhow!("unused"))
    }

    async fn list_resources(
        &self,
        _: McpListResourcesRequest,
    ) -> Result<Vec<McpResourceDescriptor>> {
        Err(anyhow!("unused"))
    }

    async fn read_resource(&self, _: McpReadResourceRequest) -> Result<McpReadResourceResult> {
        Err(anyhow!("unused"))
    }

    async fn invoke_tool(&self, _: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        std::future::pending().await
    }

    async fn connection_status(&self, _: &str) -> Result<McpConnectionStatus> {
        Err(anyhow!("unused"))
    }

    async fn close(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn mcp_tool_execution_has_hard_thirty_second_ceiling() -> Result<()> {
    tokio::time::pause();
    let executor = McpToolExecutor::new(Arc::new(NeverMcpClient));
    let mcp_request = request("mcp.docs.search", ToolBackend::Mcp);
    assert_eq!(
        executor.cancellation_safety(&mcp_request),
        ExecutionCancellationSafety::BoundedOnly {
            max_wait: Duration::from_secs(30)
        }
    );
    let execution = tokio::spawn(async move { executor.execute_tool(mcp_request).await });
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(30)).await;
    let error = execution.await?.unwrap_err();
    assert_eq!(error.to_string(), "mcp.tool.execution_timeout");
    Ok(())
}

#[tokio::test]
async fn dropping_native_shell_future_kills_child_before_delayed_side_effect() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let marker = workspace.path().join("should-not-exist.txt");
    let command = if cfg!(windows) {
        format!(
            "Start-Sleep -Milliseconds 1200; Set-Content -LiteralPath '{}' -Value done",
            marker.to_string_lossy().replace('\'', "''")
        )
    } else {
        format!("sleep 1.2; printf done > '{}'", marker.to_string_lossy())
    };
    let request = ToolExecutionRequest {
        tool_name: "native.shell.run".to_owned(),
        input_json: serde_json::json!({ "command": command }).to_string(),
        context: ToolExecutionContext {
            authorization_root: workspace.path().to_path_buf(),
            working_directory: workspace.path().to_path_buf(),
            sandbox_profile: SandboxProfile::workspace_shell(),
            ..ToolExecutionContext::test_default()
        },
        backend: Some(ToolBackend::NativeBuiltin),
    };
    let execution =
        tokio::spawn(async move { NativeToolExecutor::for_p4_m3().execute_tool(request).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    execution.abort();
    let _ = execution.await;
    tokio::time::sleep(Duration::from_millis(1400)).await;
    assert!(
        !marker.exists(),
        "dropped shell future left its child running"
    );
    Ok(())
}
