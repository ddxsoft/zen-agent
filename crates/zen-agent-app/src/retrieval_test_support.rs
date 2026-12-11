//! Narrow component harnesses. These do not dispatch tools or replace runtime approval.
pub use crate::retrieval::budget::{
    WebConcurrency, WebConcurrencyLease, WebCreditBudget, WebCreditReservation, WebCreditUsage,
};
pub use crate::retrieval::guard::RetrievalContentGuard;
pub use crate::retrieval::knowledge_projection::{
    project_knowledge_fetch, project_knowledge_search, PreparedKnowledgeProjection,
};
pub use crate::retrieval::knowledge_references::{KnowledgeReferenceStore, ReferenceUsage};
pub use crate::retrieval::projection::{
    project_initial_web_fetch, project_web_fetch, project_web_search,
};
#[cfg(feature = "web-test-fixture")]
pub use crate::retrieval::research_grant::{
    VerifiedWebResearchTurn, WebResearchCoverage, WebResearchSources,
};
pub use crate::retrieval::snapshots::{
    PagePosition, PreparedSnapshot, RetrievalScope, SnapshotId, SnapshotUsage, SnapshotView,
    WebSnapshotStore,
};
use std::sync::Arc;
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{CredentialPoolPort, ToolExecutionContext};
pub fn runtime_web_usage(
    app: &crate::ZenAgentApp,
    workspace: &str,
    session: &str,
) -> (WebCreditUsage, (usize, usize)) {
    app.architecture()
        .retrieval_state()
        .web_usage(workspace, session)
}
pub fn runtime_retained_usage(app: &crate::ZenAgentApp) -> (SnapshotUsage, ReferenceUsage) {
    app.architecture().retrieval_state().retained_usage()
}
pub struct KnowledgeToolHarness(crate::retrieval::runtime::RetrievalRuntime);
impl KnowledgeToolHarness {
    pub fn with_guard(
        app: &crate::ZenAgentApp,
        guard: Arc<dyn zen_agent_ports::PromptGuardPort>,
    ) -> Self {
        Self(crate::retrieval::runtime::RetrievalRuntime::new(
            app.architecture().retrieval_knowledge_service(),
            guard,
        ))
    }
    pub fn snapshots(&self) -> WebSnapshotStore {
        self.0.snapshots.clone()
    }
    pub async fn search_projected(
        &self,
        c: &ToolExecutionContext,
        input: &str,
        deadline: time::OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
        now: time::OffsetDateTime,
    ) -> Result<serde_json::Value, RetrievalError> {
        self.0
            .search_projected(
                c,
                serde_json::from_str(input).map_err(|_| zen_agent_domain::invalid_argument())?,
                deadline,
                cancel,
                now,
            )
            .await
    }
    pub async fn web_extract(
        &self,
        c: &ToolExecutionContext,
        r: zen_agent_domain::WebExtractResult,
        budget: usize,
        charged: u32,
        deadline: time::OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
        now: time::OffsetDateTime,
    ) -> Result<serde_json::Value, RetrievalError> {
        self.0
            .web_extract(
                c,
                r,
                zen_agent_domain::WebCitationKind::ExtractedPage,
                budget,
                charged,
                deadline,
                cancel,
                now,
                None,
            )
            .await
    }
    pub async fn web_search(
        &self,
        c: &ToolExecutionContext,
        input: zen_agent_domain::WebSearchInput,
        r: zen_agent_domain::WebSearchResult,
        charged: u32,
        deadline: time::OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<serde_json::Value, RetrievalError> {
        self.0
            .web_search(c, input, r, charged, deadline, cancel)
            .await
    }
    pub async fn web_continue(
        &self,
        c: &ToolExecutionContext,
        token: &str,
        budget: usize,
        deadline: time::OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
        now: time::OffsetDateTime,
    ) -> Result<serde_json::Value, RetrievalError> {
        self.0
            .web_continue(c, token, budget, deadline, cancel, now)
            .await
    }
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
            app.architecture().retrieval_prompt_guard(),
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
#[cfg(feature = "web-test-fixture")]
pub fn verify_research_report_for_fixture(
    draft: &str,
    evidence: &[(&str, &str, &str)],
) -> Result<String, zen_agent_domain::RetrievalError> {
    crate::retrieval::research_evidence::verify_for_fixture(draft, evidence)
}
