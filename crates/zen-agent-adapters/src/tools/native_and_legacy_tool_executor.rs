use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

use super::{LegacyToolCompatibilityExecutor, NativeToolExecutor};

#[derive(Debug, Default, Clone)]
pub struct NativeAndLegacyToolExecutor {
    native: NativeToolExecutor,
    legacy: LegacyToolCompatibilityExecutor,
}

impl NativeAndLegacyToolExecutor {
    pub fn for_p4_m3() -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
        }
    }
}

#[async_trait]
impl ToolExecutorPort for NativeAndLegacyToolExecutor {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        if request.tool_name.starts_with("native.") {
            return self.native.execute_tool(request).await;
        }

        if request.tool_name.starts_with("legacy.") || request.tool_name == "echo" {
            return self.legacy.execute_tool(request).await;
        }

        Err(anyhow!("unsupported tool: {}", request.tool_name))
    }
}
