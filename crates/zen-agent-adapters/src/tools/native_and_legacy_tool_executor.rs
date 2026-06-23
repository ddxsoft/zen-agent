use std::{collections::BTreeMap, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::ToolBackend;
use zen_agent_ports::{McpClientPort, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

use super::{
    LegacyToolCompatibilityExecutor, LocalPluginExecutableToolExecutor,
    LocalSkillExecutableToolExecutor, McpToolExecutor, NativeToolExecutor,
};

#[derive(Debug, Default, Clone)]
pub struct NativeAndLegacyToolExecutor {
    native: NativeToolExecutor,
    legacy: LegacyToolCompatibilityExecutor,
    mcp: Option<McpToolExecutor>,
    local_plugin: Option<LocalPluginExecutableToolExecutor>,
    local_skill: Option<LocalSkillExecutableToolExecutor>,
}

impl NativeAndLegacyToolExecutor {
    pub fn for_p4_m3() -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: None,
            local_plugin: None,
            local_skill: None,
        }
    }

    pub fn for_p4_m3_with_mcp_client(mcp_client: Arc<dyn McpClientPort>) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: Some(McpToolExecutor::new(mcp_client)),
            local_plugin: None,
            local_skill: None,
        }
    }

    pub fn for_p4_m3_with_mcp_client_and_transport_map(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
    ) -> Self {
        Self::for_p4_m3_with_mcp_client_and_transport_and_result_bound_maps(
            mcp_client,
            transports_by_server_id,
            BTreeMap::new(),
        )
    }

    pub fn for_p4_m3_with_mcp_client_and_transport_and_result_bound_maps(
        mcp_client: Arc<dyn McpClientPort>,
        transports_by_server_id: BTreeMap<String, String>,
        max_result_bytes_by_server_id: BTreeMap<String, usize>,
    ) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: Some(McpToolExecutor::new_with_transport_and_result_bound_maps(
                mcp_client,
                transports_by_server_id,
                max_result_bytes_by_server_id,
            )),
            local_plugin: None,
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
            local_plugin: None,
            local_skill: Some(local_skill),
        }
    }

    pub fn for_p4_m3_with_local_plugin_executor(
        local_plugin: LocalPluginExecutableToolExecutor,
    ) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: None,
            local_plugin: Some(local_plugin),
            local_skill: None,
        }
    }

    pub fn for_p4_m3_with_local_executable_executors(
        local_plugin: LocalPluginExecutableToolExecutor,
        local_skill: LocalSkillExecutableToolExecutor,
    ) -> Self {
        Self {
            native: NativeToolExecutor::for_p4_m3(),
            legacy: LegacyToolCompatibilityExecutor::for_p4_m3(),
            mcp: None,
            local_plugin: Some(local_plugin),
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
            ToolBackend::LocalPluginExecutable => {
                self.local_plugin
                    .as_ref()
                    .ok_or_else(|| anyhow!("local plugin executable backend is not configured"))?
                    .execute_tool(request)
                    .await
            }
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
