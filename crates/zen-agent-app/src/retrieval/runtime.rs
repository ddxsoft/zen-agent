//! Unregistered retrieval components; tool lifecycle/approval is connected in M4.
use super::contract::KnowledgeToolSearchInput;
use crate::app::services::knowledge::{KnowledgeSearchResponse, KnowledgeService};
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::ToolExecutionContext;

pub(crate) struct RetrievalRuntime {
    pub(crate) knowledge: Arc<KnowledgeService>,
}
impl RetrievalRuntime {
    pub(crate) fn new(knowledge: Arc<KnowledgeService>) -> Self {
        Self { knowledge }
    }
    pub(crate) async fn search_knowledge(
        &self,
        context: &ToolExecutionContext,
        input: KnowledgeToolSearchInput,
        deadline: OffsetDateTime,
    ) -> Result<KnowledgeSearchResponse, RetrievalError> {
        input.validate()?;
        self.knowledge
            .search_for_tool(context, input, deadline)
            .await
    }
}
