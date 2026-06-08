use std::{path::PathBuf, sync::Arc};

use anyhow::{bail, Result};
use async_trait::async_trait;
use zen_agent_domain::PersonalBudgetLimit;
use zen_agent_ports::{
    BudgetLedgerPort, PolicyEvaluatorPort, SandboxProfileCatalogPort, ToolCallStorePort,
    ToolExecutorPort, ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort,
    ToolSpecQuery,
};

use crate::{
    app::{
        contracts::{CoreRuntimeObservers, ToolRuntime},
        core_types::{ExecuteToolCallInput, PromptExecutionMode, ToolCallExecutionOutcome},
    },
    task::workflow::visible_tools::{
        resolve_visible_tools, runtime_visible_tool_sandbox_capabilities, VisibleToolPromptMode,
        VisibleToolResolution, VisibleToolResolverContext,
    },
};

#[derive(Clone)]
pub(crate) struct ToolServiceDeps {
    pub registry: Arc<dyn ToolRegistryPort>,
    pub executor: Arc<dyn ToolExecutorPort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
    pub output_compactor: Arc<dyn ToolOutputCompactorPort>,
    pub workspace_root: PathBuf,
    pub local_approval_profile_id: String,
    pub session_tool_budget_limit: PersonalBudgetLimit,
    pub model_supports_tools: bool,
    pub observers: Option<Arc<dyn CoreRuntimeObservers>>,
}

#[derive(Clone)]
pub(crate) struct ToolService {
    deps: ToolServiceDeps,
}

impl ToolService {
    pub(crate) fn new(deps: ToolServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "tool"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.registry,
            &self.deps.executor,
            &self.deps.tool_calls,
            &self.deps.policy,
            &self.deps.sandbox_profiles,
            &self.deps.budget,
            &self.deps.output_compactor,
            &self.deps.workspace_root,
            &self.deps.local_approval_profile_id,
            &self.deps.session_tool_budget_limit,
            &self.deps.model_supports_tools,
            &self.deps.observers,
        );
        12
    }

    pub(crate) async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        self.deps.registry.list_tools(query).await
    }

    pub(crate) async fn list_visible_tools_for_model(
        &self,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(self
            .resolve_visible_tools(PromptExecutionMode::Normal)
            .await?
            .visible_tools)
    }

    pub(crate) async fn resolve_visible_tools(
        &self,
        mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        let registered_tools = self.deps.registry.list_tools(ToolSpecQuery::all()).await?;
        Ok(resolve_visible_tools(
            registered_tools,
            VisibleToolResolverContext {
                prompt_mode: match mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools: self.deps.model_supports_tools,
                sandbox_capabilities: runtime_visible_tool_sandbox_capabilities(),
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn list_registry_conflicts(&self) -> Result<Vec<ToolRegistryConflict>> {
        self.deps.registry.list_conflicts().await
    }
}

#[async_trait]
impl ToolRuntime for ToolService {
    async fn visible_tools(&self, mode: PromptExecutionMode) -> Result<VisibleToolResolution> {
        self.resolve_visible_tools(mode).await
    }

    async fn execute(&self, _input: ExecuteToolCallInput) -> Result<ToolCallExecutionOutcome> {
        bail!("tool execution ownership is scheduled for v0.8.2.5-m2 task 7")
    }
}
