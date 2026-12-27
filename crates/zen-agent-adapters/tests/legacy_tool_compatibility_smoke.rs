use anyhow::Result;
use zen_agent_adapters::LegacyToolCompatibilityExecutor;
use zen_agent_domain::ToolBackend;
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn legacy_compatibility_adapter_maps_legacy_echo_to_native_shape() -> Result<()> {
    let executor = LegacyToolCompatibilityExecutor::for_p4_m3();
    let result = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "legacy.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::LegacyCompat),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["echoed_text"], "hello");
    assert_eq!(output["tool_mode"], "legacy_compat");
    assert_eq!(output["compatibility_adapter"], "p4-m3");
    Ok(())
}
