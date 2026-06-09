use std::sync::Arc;

use super::super::contracts::{ApprovalCommands, PromptContextSources, TaskCommands, ToolRuntime};

#[derive(Clone)]
pub(crate) struct PromptExecutionEngineDeps {
    pub tasks: Arc<dyn TaskCommands>,
    pub approvals: Arc<dyn ApprovalCommands>,
    pub tools: Arc<dyn ToolRuntime>,
    pub context_sources: Arc<dyn PromptContextSources>,
}

#[derive(Clone)]
pub(crate) struct PromptExecutionEngine {
    deps: PromptExecutionEngineDeps,
}

impl PromptExecutionEngine {
    pub(crate) fn new(deps: PromptExecutionEngineDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "prompt_execution"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.tasks,
            &self.deps.approvals,
            &self.deps.tools,
            &self.deps.context_sources,
        );
        4
    }
}
