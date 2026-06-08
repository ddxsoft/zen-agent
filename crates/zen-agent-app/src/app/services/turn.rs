use std::sync::Arc;

use zen_agent_ports::{
    ChatModelPort, ContextProjectionStorePort, PromptGuardPort, RuntimeEventStorePort,
};

#[derive(Clone)]
pub(crate) struct TurnServiceDeps {
    pub chat_model: Arc<dyn ChatModelPort>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
}

#[derive(Clone)]
pub(crate) struct TurnService {
    deps: TurnServiceDeps,
}

impl TurnService {
    pub(crate) fn new(deps: TurnServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "turn"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.chat_model,
            &self.deps.prompt_guard,
            &self.deps.context_projections,
            &self.deps.runtime_events,
        );
        4
    }
}
