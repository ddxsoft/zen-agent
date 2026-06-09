use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::TaskRecord;

use super::super::contracts::{
    ApprovalCommands, ModelTurnGateway, PromptContextSources, RuntimeSideEffects,
    SessionRuntimeReader, TaskCommands, ToolRuntime,
};

#[derive(Clone)]
pub(crate) struct PromptExecutionEngineDeps {
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub tasks: Arc<dyn TaskCommands>,
    pub approvals: Arc<dyn ApprovalCommands>,
    pub tools: Arc<dyn ToolRuntime>,
    pub turns: Arc<dyn ModelTurnGateway>,
    pub context_sources: Arc<dyn PromptContextSources>,
    pub side_effects: Arc<dyn RuntimeSideEffects>,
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
            &self.deps.sessions,
            &self.deps.tasks,
            &self.deps.approvals,
            &self.deps.tools,
            &self.deps.turns,
            &self.deps.context_sources,
            &self.deps.side_effects,
        );
        7
    }
}

#[derive(Clone, Default)]
pub(crate) struct NoopRuntimeSideEffects;

#[async_trait]
impl RuntimeSideEffects for NoopRuntimeSideEffects {
    async fn on_user_prompt_submitted(&self) {}

    async fn on_compaction_checkpoint(&self) {}

    async fn on_post_tool_use(&self) {}

    async fn on_assistant_turn_completed(&self) {}

    async fn on_task_terminal(&self, _task: &TaskRecord) -> Result<()> {
        Ok(())
    }

    async fn on_prompt_completed(&self) {}
}
