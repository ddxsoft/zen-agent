use anyhow::Result;
use zen_agent_adapters::StubToolExecutor;
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn stub_tool_executor_returns_deterministic_echo_output() -> Result<()> {
    let executor = StubToolExecutor;

    let result = executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "echo".to_owned(),
            input_json: r#"{"text":"hello world"}"#.to_owned(),
            context: ToolExecutionContext::test_default(),
            backend: None,
        })
        .await?;

    assert_eq!(result.output_json, r#"{"echoed_text":"hello world"}"#);
    Ok(())
}
