use anyhow::Result;
use zen_agent_adapters::NativeToolExecutor;
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn native_echo_tool_returns_structured_json_output() -> Result<()> {
    let executor = NativeToolExecutor::for_p4_m3();
    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["echoed_text"], "hello");
    assert_eq!(output["tool_mode"], "native");
    Ok(())
}
