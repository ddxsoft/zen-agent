use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use zen_agent_ports::{
    ExecutionCancellationSafety, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
};

#[derive(Debug, Default, Clone)]
pub struct StubToolExecutor;

#[derive(Debug, Deserialize)]
struct EchoInput {
    text: String,
}

#[async_trait]
impl ToolExecutorPort for StubToolExecutor {
    fn cancellation_safety(&self, _: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }

    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        match request.tool_name.as_str() {
            "echo" => {
                let input: EchoInput = serde_json::from_str(&request.input_json)?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "echoed_text": input.text,
                    })
                    .to_string(),
                ))
            }
            other => Err(anyhow!("unsupported tool: {other}")),
        }
    }
}
