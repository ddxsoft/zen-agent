use std::{path::PathBuf, sync::Arc};

use zen_agent_domain::PersonalBudgetLimit;
use zen_agent_ports::{
    BudgetLedgerPort, PolicyEvaluatorPort, SandboxProfileCatalogPort, ToolCallStorePort,
    ToolExecutorPort, ToolOutputCompactorPort, ToolRegistryPort,
};

use crate::app::contracts::CoreRuntimeObservers;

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
            &self.deps.observers,
        );
        11
    }
}
