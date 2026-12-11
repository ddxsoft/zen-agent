//! Unregistered orchestration. M4 adds original approval and tool lifecycle gates.
use super::{
    guard::{ensure_active, RetrievalContentGuard},
    runtime::RetrievalRuntime,
    snapshots::RetrievalScope,
};
use serde_json::Value;
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::ToolExecutionContext;
fn knowledge_deadline(
    deadline: OffsetDateTime,
) -> Result<(OffsetDateTime, std::time::Duration), RetrievalError> {
    let now = OffsetDateTime::now_utc();
    if deadline <= now {
        return Err(RetrievalError::new("knowledge.timeout"));
    }
    let end = deadline.min(now + time::Duration::seconds(5));
    Ok((
        end,
        (end - now)
            .try_into()
            .map_err(|_| RetrievalError::new("knowledge.timeout"))?,
    ))
}
impl RetrievalRuntime {
    fn guard(&self, context: &ToolExecutionContext) -> RetrievalContentGuard {
        RetrievalContentGuard::new(self.prompt_guard.clone(), context.clone())
    }
    pub(crate) async fn search_projected(
        &self,
        context: &ToolExecutionContext,
        input: super::contract::KnowledgeToolSearchInput,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
    ) -> Result<Value, RetrievalError> {
        self.search_projected_tracked(context, input, deadline, cancellation, now, None)
            .await
    }
    pub(crate) async fn search_projected_tracked(
        &self,
        context: &ToolExecutionContext,
        input: super::contract::KnowledgeToolSearchInput,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
        search_id: Option<&str>,
    ) -> Result<Value, RetrievalError> {
        input.validate()?;
        if cancellation.is_cancelled() {
            return Err(RetrievalError::new("retrieval.cancelled"));
        }
        let (deadline, left) = knowledge_deadline(deadline)?;
        let work = async {
            let budget = input.max_output_bytes;
            let result = self.search_knowledge(context, input, deadline).await?;
            let guarded = self
                .guard(context)
                .knowledge_search(result, deadline, cancellation)
                .await?;
            ensure_active(deadline, cancellation)?;
            let scope = RetrievalScope::from_context(context)?;
            let p = guarded.project_tracked(&self.references, &scope, budget, now, search_id)?;
            ensure_active(deadline, cancellation)?;
            p.commit(now)
        };
        tokio::select! {biased;_=cancellation.cancelled()=>Err(RetrievalError::new("retrieval.cancelled")),r=tokio::time::timeout(left,work)=>r.map_err(|_|RetrievalError::new("knowledge.timeout"))?}
    }
    pub(crate) async fn fetch_guarded(
        &self,
        context: &ToolExecutionContext,
        input: super::contract::KnowledgeToolFetchInput,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
    ) -> Result<Value, RetrievalError> {
        input.validate()?;
        if cancellation.is_cancelled() {
            return Err(RetrievalError::new("retrieval.cancelled"));
        }
        let (deadline, left) = knowledge_deadline(deadline)?;
        let work = async {
            let scope = RetrievalScope::from_context(context)?;
            let reference = self.references.resolve(&scope, &input.reference_id, now)?;
            let (doc, adapter_kind) = self
                .knowledge
                .fetch_for_tool(context, reference, deadline)
                .await?;
            let guarded = self
                .guard(context)
                .document(doc, deadline, cancellation)
                .await?;
            let value = guarded.project(input.max_bytes, input.max_output_bytes, &adapter_kind)?;
            ensure_active(deadline, cancellation)?;
            Ok(value)
        };
        tokio::select! {biased;_=cancellation.cancelled()=>Err(RetrievalError::new("retrieval.cancelled")),r=tokio::time::timeout(left,work)=>r.map_err(|_|RetrievalError::new("knowledge.timeout"))?}
    }
    pub(crate) async fn web_search(
        &self,
        context: &ToolExecutionContext,
        input: WebSearchInput,
        result: WebSearchResult,
        charged: u32,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
    ) -> Result<Value, RetrievalError> {
        input.validate()?;
        ensure_active(deadline, cancellation)?;
        let guarded = self
            .guard(context)
            .web_search(result, deadline, cancellation)
            .await?;
        let value = guarded.project(&input, charged)?;
        ensure_active(deadline, cancellation)?;
        Ok(value)
    }
    pub(crate) async fn web_extract(
        &self,
        context: &ToolExecutionContext,
        result: WebExtractResult,
        kind: WebCitationKind,
        budget: usize,
        charged: u32,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
        research_grant: Option<(uuid::Uuid, u64)>,
    ) -> Result<Value, RetrievalError> {
        validate_output_bytes(budget)?;
        ensure_active(deadline, cancellation)?;
        if result.pages.iter().any(|page| page.citation.kind != kind) {
            return Err(RetrievalError::new("web.provider_response_invalid"));
        }
        let result = self
            .guard(context)
            .web_extract(result, deadline, cancellation)
            .await?
            .into_result();
        self.project_guarded_extract(
            context,
            result,
            kind,
            budget,
            charged,
            deadline,
            cancellation,
            now,
            research_grant,
            &Default::default(),
            None,
        )
    }

    pub(super) fn project_guarded_extract(
        &self,
        context: &ToolExecutionContext,
        result: WebExtractResult,
        kind: WebCitationKind,
        budget: usize,
        charged: u32,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
        research_grant: Option<(uuid::Uuid, u64)>,
        cache: &super::cache::CacheUsage,
        evidence_id: Option<&str>,
    ) -> Result<Value, RetrievalError> {
        let scope = RetrievalScope::from_context(context)?;
        ensure_active(deadline, cancellation)?;
        if result.pages.is_empty() {
            let mut value = super::projection::project_web_failed(
                &result,
                charged,
                budget,
                kind == WebCitationKind::ExtractedExcerpt,
            )?;
            cache.include_in(&mut value, charged > 0);
            if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > budget) {
                return Err(RetrievalError::new("retrieval.output_budget_too_small"));
            }
            return Ok(value);
        }
        let prepared = self.snapshots.prepare_with_research_grant(
            &scope,
            result,
            charged,
            now,
            research_grant,
        )?;
        let v = super::projection::project_initial_web_fetch_with_cache(
            &self.snapshots,
            &scope,
            &prepared,
            budget,
            now,
            cache,
            evidence_id,
        )?;
        ensure_active(deadline, cancellation)?;
        prepared.commit(now)?;
        Ok(v)
    }
    pub(crate) async fn web_continue(
        &self,
        context: &ToolExecutionContext,
        token: &str,
        budget: usize,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
    ) -> Result<Value, RetrievalError> {
        self.web_continue_for_run(context, token, budget, deadline, cancellation, now, None).await
    }

    pub(super) async fn web_continue_for_run(
        &self,
        context: &ToolExecutionContext,
        token: &str,
        budget: usize,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
        run_call: Option<(&super::research_run::ResearchRun, &str)>,
    ) -> Result<Value, RetrievalError> {
        validate_output_bytes(budget)?;
        ensure_active(deadline, cancellation)?;
        let scope = RetrievalScope::from_context(context)?;
        let (view, position) = self.snapshots.resolve_cursor(&scope, token, now)?;
        let evidence_id = if let Some((run, call_id)) = run_call {
            run.reserve(
                call_id, zen_agent_ports::ResearchRunCall::Continue { snapshot_id: view.snapshot_id().into() }, &[],
            ).await?;
            let page = view.result().pages.get(position.page_index)
                .ok_or_else(|| RetrievalError::new("web.cursor_expired"))?;
            run.store.research_extract_origin(&run.key, view.snapshot_id(), &page.url)
                .await.map_err(super::research_run::store_error)?
                .map(|_| super::research_evidence::evidence_id(call_id))
        } else { None };
        self.guard(context)
            .existing_extract(view.result(), deadline, cancellation)
            .await?;
        let v = super::projection::project_web_fetch_view(
            &self.snapshots, &scope, &view, position, budget, now, evidence_id.as_deref(),
        )?;
        ensure_active(deadline, cancellation)?;
        Ok(v)
    }
}
