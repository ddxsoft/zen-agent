use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use zen_agent_ports::{
    ExecutionCancellationSafety, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
};

#[derive(Debug, Default, Clone)]
pub struct LegacyToolCompatibilityExecutor;

impl LegacyToolCompatibilityExecutor {
    pub fn for_p4_m3() -> Self {
        Self
    }
}

#[derive(Debug, Deserialize)]
struct EchoInput {
    text: String,
}

#[async_trait]
impl ToolExecutorPort for LegacyToolCompatibilityExecutor {
    fn cancellation_safety(&self, _: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::BoundedOnly {
            max_wait: std::time::Duration::from_secs(30),
        }
    }

    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        match request.tool_name.as_str() {
            "legacy.echo" => {
                let input: EchoInput = serde_json::from_str(&request.input_json)?;
                Ok(ToolExecutionResult::succeeded(
                    serde_json::json!({
                        "echoed_text": input.text,
                        "tool_mode": "legacy_compat",
                        "compatibility_adapter": "p4-m3",
                        "sandbox_profile": request.context.sandbox_profile.name,
                    })
                    .to_string(),
                ))
            }
            "echo" => Err(anyhow!(
                "tool alias `echo` retired in p5-m4; use `legacy.echo` or `native.echo`"
            )),
            other => Err(anyhow!("unsupported legacy tool: {other}")),
        }
    }
}
