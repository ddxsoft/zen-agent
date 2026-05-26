use std::{collections::BTreeMap, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::ToolBackend;
use zen_agent_ports::{McpClientPort, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

use super::{
    LegacyToolCompatibilityExecutor, LocalSkillExecutableToolExecutor, McpToolExecutor,
    NativeToolExecutor,
};

#[derive(Debug, Default, Clone)]
pub struct NativeAndLegacyToolExecutor {
    native: NativeToolExecutor,
    legacy: LegacyToolCompatibilityExecutor,
    mcp: Option<McpToolExecutor>,
    local_skill: Option<LocalSkillExecutableToolExecutor>,
}

impl NativeAndLegacyToolExecutor {
    pub fn for_p4_m3() -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: None,
            local_skill: None,
        }
    }

    pub fn for_p4_m3_with_mcp_client(mcp_client: Arc<dyn McpClientPort>) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: Some(McpToolExecutor::new(mcp_client)),
            local_skill: None,
        }
    }

    pub fn for_p4_m3_with_mcp_client_and_transport_map(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
    ) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: Some(McpToolExecutor::new_with_transport_map(
                mcp_client,
                transports_by_server_id,
            )),
            local_skill: None,
        }
    }

    pub fn for_p4_m3_with_local_skill_executor(
        local_skill: LocalSkillExecutableToolExecutor,
    ) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: None,
            local_skill: Some(local_skill),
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
            ToolBackend::Mcp | ToolBackend::McpStdio => {
                self.mcp
                    .as_ref()
                    .ok_or_else(|| anyhow!("mcp backend is not configured"))?
                    .execute_tool(request)
                    .await
            }
            ToolBackend::LocalPluginExecutable => Err(anyhow!(
                "local plugin executable backend is catalog-only in v0.6.6 M2"
            )),
            ToolBackend::LocalSkillExecutable => {
                self.local_skill
                    .as_ref()
                    .ok_or_else(|| anyhow!("local skill executable backend is not configured"))?
                    .execute_tool(request)
                    .await
            }
        }
    }
}
