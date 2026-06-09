use std::sync::Arc;

use anyhow::Result;
use zen_agent_domain::{LlmCompactionBreakerPolicy, LlmCompactionPolicy};
use zen_agent_ports::{
    ChatModelPort, ContextProjectionStorePort, PromptGuardPort, RuntimeEventStorePort,
};

use crate::app::{
    contracts::{ModelTurnGateway, PromptContextSources, RuntimeSideEffects},
    core_types::{PromptContextSourceData, PromptContextSourceRequest, ProviderCostEstimator},
};

#[derive(Clone)]
pub(crate) struct TurnServiceDeps {
    pub chat_model: Arc<dyn ChatModelPort>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub context_projections: Arc<dyn ContextProjectionStorePort>,
    pub runtime_events: Arc<dyn RuntimeEventStorePort>,
    pub context_sources: Option<Arc<dyn PromptContextSources>>,
    pub provider_cost_estimator: Option<ProviderCostEstimator>,
    pub llm_compaction_policy: LlmCompactionPolicy,
    pub llm_compaction_breaker_policy: LlmCompactionBreakerPolicy,
    pub side_effects: Option<Arc<dyn RuntimeSideEffects>>,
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
            &self.deps.context_sources,
            &self.deps.provider_cost_estimator,
            &self.deps.llm_compaction_policy,
            &self.deps.llm_compaction_breaker_policy,
            &self.deps.side_effects,
        );
        9
    }

    #[allow(dead_code)]
    pub(crate) async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> Result<PromptContextSourceData> {
        let Some(context_sources) = self.deps.context_sources.as_ref() else {
            return Ok(PromptContextSourceData::default());
        };

        context_sources.load(input).await
    }
}

#[async_trait::async_trait]
impl ModelTurnGateway for TurnService {
    async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> Result<PromptContextSourceData> {
        Self::load_prompt_context(self, input).await
    }
}
