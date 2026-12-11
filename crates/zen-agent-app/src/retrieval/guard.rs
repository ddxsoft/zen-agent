//! Only Allow constructs content tokens and guarded source containers.
use super::{
    knowledge_projection, knowledge_references::KnowledgeReferenceStore, snapshots::RetrievalScope,
};
use crate::KnowledgeSearchResponse;
use std::sync::Arc;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::{PromptGuardPort, PromptGuardRequest, ToolExecutionContext};
pub struct RetrievalContentGuard {
    port: Arc<dyn PromptGuardPort>,
    context: ToolExecutionContext,
}
pub struct GuardedContent<'a> {
    content: &'a str,
}
pub(crate) struct GuardedWebSearch {
    pub(crate) result: WebSearchResult,
    pub(crate) blocked: usize,
    pub(crate) reasons: Vec<String>,
}
pub(crate) struct GuardedWebExtract {
    result: WebExtractResult,
}
pub(crate) struct GuardedKnowledgeSearch {
    result: KnowledgeSearchResponse,
    blocked: usize,
    reasons: Vec<String>,
}
pub(crate) struct GuardedDocument {
    document: KnowledgeDocument,
}
impl GuardedContent<'_> {
    pub fn content(&self) -> &str {
        self.content
    }
}
impl GuardedWebSearch {
    pub(crate) fn project(
        &self,
        input: &WebSearchInput,
        charged: u32,
    ) -> Result<serde_json::Value, RetrievalError> {
        super::projection::project_web_search_with_guard(
            input,
            &self.result,
            charged,
            self.blocked,
            &self.reasons,
        )
    }
}
impl GuardedWebExtract {
    pub(crate) fn into_result(self) -> WebExtractResult {
        self.result
    }
}
impl GuardedKnowledgeSearch {
    pub(crate) fn project(
        &self,
        store: &KnowledgeReferenceStore,
        scope: &RetrievalScope,
        budget: usize,
        now: OffsetDateTime,
    ) -> Result<knowledge_projection::PreparedKnowledgeProjection, RetrievalError> {
        self.project_tracked(store, scope, budget, now, None)
    }
    pub(crate) fn project_tracked(
        &self,
        store: &KnowledgeReferenceStore,
        scope: &RetrievalScope,
        budget: usize,
        now: OffsetDateTime,
        search_id: Option<&str>,
    ) -> Result<knowledge_projection::PreparedKnowledgeProjection, RetrievalError> {
        knowledge_projection::project_knowledge_search_with_guard(
            store,
            scope,
            &self.result,
            budget,
            now,
            self.blocked,
            &self.reasons,
            search_id,
        )
    }
}
impl GuardedDocument {
    pub(crate) fn project(
        &self,
        max: usize,
        budget: usize,
        adapter_kind: &zen_agent_domain::KnowledgeAdapterKind,
    ) -> Result<serde_json::Value, RetrievalError> {
        knowledge_projection::project_knowledge_fetch_with_backend(
            &self.document,
            max,
            budget,
            Some(adapter_kind),
        )
    }
}
fn error(code: &'static str) -> RetrievalError {
    RetrievalError::new(code)
}
pub(crate) fn ensure_active(
    deadline: OffsetDateTime,
    cancellation: &CancellationToken,
) -> Result<(), RetrievalError> {
    if cancellation.is_cancelled() {
        return Err(error("retrieval.cancelled"));
    }
    if OffsetDateTime::now_utc() >= deadline {
        return Err(error("retrieval.guard_timeout"));
    }
    Ok(())
}
fn terminal(e: &RetrievalError) -> bool {
    matches!(
        e.reason_code(),
        "retrieval.cancelled" | "retrieval.guard_timeout"
    )
}
fn remember(reasons: &mut Vec<String>, e: &RetrievalError) {
    if !reasons.iter().any(|r| r == e.reason_code()) {
        reasons.push(e.reason_code().into());
    }
}
impl RetrievalContentGuard {
    pub fn new(port: Arc<dyn PromptGuardPort>, context: ToolExecutionContext) -> Self {
        Self { port, context }
    }
    pub async fn check<'a>(
        &self,
        title: &str,
        content: &'a str,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<GuardedContent<'a>, RetrievalError> {
        ensure_active(deadline, cancellation)?;
        if title.len() > 512 || content.len() > 262144 {
            return Err(error("retrieval.source_limit"));
        }
        if [
            &self.context.workspace_id,
            &self.context.session_id,
            &self.context.task_id,
        ]
        .iter()
        .any(|s| s.trim().is_empty() || s.len() > 128)
        {
            return Err(invalid_argument());
        }
        let remaining: std::time::Duration = (deadline - OffsetDateTime::now_utc())
            .try_into()
            .map_err(|_| error("retrieval.guard_timeout"))?;
        let request = PromptGuardRequest {
            workspace_id: self.context.workspace_id.clone(),
            session_id: Some(self.context.session_id.clone()),
            task_id: Some(self.context.task_id.clone()),
            source_kind: PromptGuardSourceKind::ToolResultReentry,
            source_text: format!("{title}\n{content}"),
        };
        let verdict = tokio::select! {biased;
            _=cancellation.cancelled()=>return Err(error("retrieval.cancelled")),
            r=tokio::time::timeout(remaining,self.port.evaluate_prompt(request))=>r.map_err(|_|error("retrieval.guard_timeout"))?.map_err(|_|error("retrieval.guard_unavailable"))?,
        };
        ensure_active(deadline, cancellation)?;
        if verdict.outcome != PromptGuardVerdictOutcome::Allow {
            return Err(error("retrieval.content_blocked"));
        }
        Ok(GuardedContent { content })
    }
    pub(crate) async fn web_search(
        &self,
        result: WebSearchResult,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<GuardedWebSearch, RetrievalError> {
        self.web_search_for_provider(result, deadline, cancellation, WebSearchProvider::Tavily)
            .await
    }

    pub(super) async fn web_search_for_provider(
        &self,
        mut result: WebSearchResult,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        provider: WebSearchProvider,
    ) -> Result<GuardedWebSearch, RetrievalError> {
        if result.items.len() > 10
            || result
                .usage
                .provider_request_id
                .as_ref()
                .is_some_and(|s| s.len() > 128)
        {
            return Err(error("web.provider_response_invalid"));
        }
        let mut retained = Vec::new();
        let mut blocked = 0;
        let mut reasons = Vec::new();
        for item in result.items {
            if item.title.len() > 512
                || item.excerpt.len() > 8192
                || item.url.len() > 2048
                || item.published_at.as_ref().is_some_and(|s| s.len() > 128)
                || !valid_web_citation(&item.citation, provider)
                || item.citation.kind != WebCitationKind::SearchExcerpt
                || item.title != item.citation.title.as_str()
            {
                return Err(error("web.provider_response_invalid"));
            }
            match self
                .check(&item.title, &item.excerpt, deadline, cancellation)
                .await
            {
                Ok(_) => retained.push(item),
                Err(e) if terminal(&e) => return Err(e),
                Err(e) => {
                    blocked += 1;
                    remember(&mut reasons, &e);
                }
            }
        }
        result.items = retained;
        Ok(GuardedWebSearch {
            result,
            blocked,
            reasons,
        })
    }
    pub(crate) async fn web_extract(
        &self,
        mut result: WebExtractResult,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<GuardedWebExtract, RetrievalError> {
        super::snapshots::validate_result(&result)?;
        let mut retained = Vec::new();
        for page in result.pages {
            match self
                .check(
                    page.citation.title.as_str(),
                    &page.content,
                    deadline,
                    cancellation,
                )
                .await
            {
                Ok(_) => retained.push(page),
                Err(e) if terminal(&e) => return Err(e),
                Err(e) => result.failures.push(WebFailure {
                    url: page.url,
                    reason_code: e.reason_code().into(),
                    retryable: false,
                }),
            }
        }
        result.pages = retained;
        Ok(GuardedWebExtract { result })
    }
    pub(crate) async fn existing_extract(
        &self,
        result: &WebExtractResult,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<(), RetrievalError> {
        super::snapshots::validate_result(result)?;
        for page in &result.pages {
            self.check(
                page.citation.title.as_str(),
                &page.content,
                deadline,
                cancellation,
            )
            .await?;
        }
        ensure_active(deadline, cancellation)
    }
    pub(crate) async fn knowledge_search(
        &self,
        mut result: KnowledgeSearchResponse,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<GuardedKnowledgeSearch, RetrievalError> {
        knowledge_projection::validate_hits(&result)?;
        let mut retained = Vec::new();
        let mut blocked = 0;
        let mut reasons = Vec::new();
        for hit in result.hits {
            match self
                .check(
                    hit.citation.title.as_str(),
                    hit.excerpt.as_str(),
                    deadline,
                    cancellation,
                )
                .await
            {
                Ok(_) => retained.push(hit),
                Err(e) if terminal(&e) => return Err(e),
                Err(e) => {
                    blocked += 1;
                    remember(&mut reasons, &e);
                }
            }
        }
        result.hits = retained;
        Ok(GuardedKnowledgeSearch {
            result,
            blocked,
            reasons,
        })
    }
    pub(crate) async fn document(
        &self,
        document: KnowledgeDocument,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<GuardedDocument, RetrievalError> {
        knowledge_projection::validate_document(&document)?;
        self.check(
            document.citation.title.as_str(),
            document.content.as_str(),
            deadline,
            cancellation,
        )
        .await?;
        Ok(GuardedDocument { document })
    }
}
fn valid_web_citation(c: &WebCitation, provider: WebSearchProvider) -> bool {
    let r = &c.reference;
    c.title.as_str().len() <= 512
        && c.provider == provider.as_str()
        && [
            Some(r.backend_id.as_str()),
            Some(r.source_id.as_str()),
            Some(r.document_id.as_str()),
            r.chunk_id.as_ref().map(|s| s.as_str()),
            r.content_digest.as_ref().map(|s| s.as_str()),
        ]
        .into_iter()
        .flatten()
        .all(|s| !s.is_empty() && s.len() <= 128)
        && r.uri.as_ref().is_none_or(|u| u.as_str().len() <= 2048)
}
