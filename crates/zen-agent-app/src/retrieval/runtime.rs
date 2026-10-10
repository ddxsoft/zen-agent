//! Unregistered retrieval components; tool lifecycle/approval is connected in M4.
use super::contract::KnowledgeToolSearchInput;
use crate::app::services::knowledge::{KnowledgeSearchResponse, KnowledgeService};
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::ToolExecutionContext;

pub(crate) struct RetrievalRuntime {
    pub(crate) knowledge: Arc<KnowledgeService>,
    pub(crate) references: super::knowledge_references::KnowledgeReferenceStore,
}
impl RetrievalRuntime {
    pub(crate) fn new(knowledge: Arc<KnowledgeService>) -> Self {
        Self {
            knowledge,
            references: Default::default(),
        }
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
    pub(crate) async fn fetch_knowledge(
        &self,
        context: &ToolExecutionContext,
        input: super::contract::KnowledgeToolFetchInput,
        deadline: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<serde_json::Value, RetrievalError> {
        input.validate()?;
        let scope = super::snapshots::RetrievalScope::from_context(context)?;
        let reference = self.references.resolve(&scope, &input.reference_id, now)?;
        let doc = self
            .knowledge
            .fetch_for_tool(context, reference, deadline)
            .await?;
        super::knowledge_projection::project_knowledge_fetch(
            &doc,
            input.max_bytes,
            input.max_output_bytes,
        )
    }
}
