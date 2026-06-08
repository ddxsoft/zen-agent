use std::path::PathBuf;

use zen_agent_domain::PersonalBudgetLimit;

use crate::app::composition::RuntimeOptions;

#[derive(Clone)]
pub(crate) struct ReadinessServiceDeps {
    pub options: RuntimeOptions,
    pub workspace_root: PathBuf,
    pub session_tool_budget_limit: PersonalBudgetLimit,
}

#[derive(Clone)]
pub(crate) struct ReadinessService {
    deps: ReadinessServiceDeps,
}

impl ReadinessService {
    pub(crate) fn new(deps: ReadinessServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "readiness"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.options,
            &self.deps.workspace_root,
            &self.deps.session_tool_budget_limit,
        );
        0
    }
}
