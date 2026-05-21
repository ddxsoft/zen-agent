use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::ToolBackend;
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
        let backend = request
            .backend
            .clone()
            .ok_or_else(|| anyhow!("missing tool backend for {}", request.tool_name))?;

        match backend {
            ToolBackend::NativeBuiltin => self.native.execute_tool(request).await,
            ToolBackend::LegacyCompat => self.legacy.execute_tool(request).await,
            ToolBackend::McpStdio => Err(anyhow!(
                "mcp stdio backend is not executable by native/legacy executor in v0.6.2 M1"
            )),
        }
    }
}
