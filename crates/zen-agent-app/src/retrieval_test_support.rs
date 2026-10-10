//! Narrow component harnesses. These do not dispatch tools or replace runtime approval.
pub use crate::retrieval::budget::{
    WebConcurrency, WebConcurrencyLease, WebCreditBudget, WebCreditReservation, WebCreditUsage,
};
pub use crate::retrieval::knowledge_projection::{
    project_knowledge_fetch, project_knowledge_search, PreparedKnowledgeProjection,
};
pub use crate::retrieval::knowledge_references::{KnowledgeReferenceStore, ReferenceUsage};
pub use crate::retrieval::projection::{
    project_initial_web_fetch, project_web_fetch, project_web_search,
};
pub use crate::retrieval::snapshots::{
    PagePosition, PreparedSnapshot, RetrievalScope, SnapshotId, SnapshotUsage, SnapshotView,
    WebSnapshotStore,
};
use std::sync::Arc;
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{CredentialPoolPort, ToolExecutionContext};
pub struct KnowledgeToolHarness(crate::retrieval::runtime::RetrievalRuntime);
impl KnowledgeToolHarness {
    pub fn references(&self) -> KnowledgeReferenceStore {
        self.0.references.clone()
    }
    pub async fn fetch(
        &self,
        context: &ToolExecutionContext,
        input: &str,
        deadline: time::OffsetDateTime,
        now: time::OffsetDateTime,
    ) -> Result<serde_json::Value, RetrievalError> {
        self.0
            .fetch_knowledge(
                context,
                serde_json::from_str(input).map_err(|_| zen_agent_domain::invalid_argument())?,
                deadline,
                now,
            )
            .await
    }
    pub fn new(app: &crate::ZenAgentApp) -> Self {
        Self(crate::retrieval::runtime::RetrievalRuntime::new(
            app.architecture().retrieval_knowledge_service(),
        ))
    }
    pub async fn search(
        &self,
        context: &ToolExecutionContext,
        input: &str,
        deadline: time::OffsetDateTime,
    ) -> Result<crate::KnowledgeSearchResponse, RetrievalError> {
        let input =
            serde_json::from_str(input).map_err(|_| zen_agent_domain::invalid_argument())?;
        self.0.search_knowledge(context, input, deadline).await
    }
}
pub fn issue_snapshot_cursor(
    store: &WebSnapshotStore,
    scope: &RetrievalScope,
    id: &str,
    page: usize,
    offset: usize,
    now: time::OffsetDateTime,
) -> Result<String, RetrievalError> {
    store.issue_cursor(
        scope,
        id,
        PagePosition {
            page_index: page,
            offset_bytes: offset,
        },
        now,
    )
}

pub async fn check_web_admission(
    profile: Option<WebRetrievalProfileConfig>,
    credentials: Arc<dyn CredentialPoolPort>,
    context: ToolExecutionContext,
    name: &str,
    json: &str,
) -> Result<(String, String, u32), RetrievalError> {
    let input = crate::retrieval::contract::parse_retrieval_input(name, json)?;
    crate::retrieval::admission::WebAdmission::new(profile, credentials)
        .check(&context, &input)
        .await
        .map(|v| v.evidence())
}
