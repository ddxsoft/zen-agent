use anyhow::Result;
use zen_agent_adapters::NativeAndLegacyToolExecutor;
use zen_agent_domain::ToolBackend;
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn composite_executor_routes_native_tool_by_backend_metadata() -> Result<()> {
    let result = NativeAndLegacyToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["tool_mode"], "native");
    Ok(())
}

#[tokio::test]
async fn composite_executor_routes_legacy_tool_by_backend_metadata() -> Result<()> {
    let result = NativeAndLegacyToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "legacy.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::LegacyCompat),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["compatibility_adapter"], "p4-m3");
    Ok(())
}

#[tokio::test]
async fn composite_executor_rejects_missing_backend_metadata() -> Result<()> {
    let error = NativeAndLegacyToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: None,
        })
        .await
        .expect_err("missing backend should fail");

    assert!(error.to_string().contains("missing tool backend"));
    Ok(())
}

#[tokio::test]
async fn composite_executor_does_not_route_by_name_prefix_when_backend_disagrees() -> Result<()> {
    let error = NativeAndLegacyToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "native.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::LegacyCompat),
        })
        .await
        .expect_err("wrong backend should route to legacy adapter and fail");

    assert!(error.to_string().contains("unsupported legacy tool"));
    Ok(())
}
