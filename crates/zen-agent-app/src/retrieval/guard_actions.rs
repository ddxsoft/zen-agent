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
        budget: usize,
        charged: u32,
        deadline: OffsetDateTime,
        cancellation: &CancellationToken,
        now: OffsetDateTime,
    ) -> Result<Value, RetrievalError> {
        validate_output_bytes(budget)?;
        ensure_active(deadline, cancellation)?;
        let scope = RetrievalScope::from_context(context)?;
        let result = self
            .guard(context)
            .web_extract(result, deadline, cancellation)
            .await?
            .into_result();
        ensure_active(deadline, cancellation)?;
        if result.pages.is_empty() {
            return super::projection::project_web_failed(&result, charged, budget);
        }
        let prepared = self.snapshots.prepare(&scope, result, charged, now)?;
        let v = super::projection::project_initial_web_fetch(
            &self.snapshots,
            &scope,
            &prepared,
            budget,
            now,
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
        validate_output_bytes(budget)?;
        ensure_active(deadline, cancellation)?;
        let scope = RetrievalScope::from_context(context)?;
        let (view, _) = self.snapshots.resolve_cursor(&scope, token, now)?;
        self.guard(context)
            .existing_extract(view.result(), deadline, cancellation)
            .await?;
        let v = super::projection::project_web_fetch(&self.snapshots, &scope, token, budget, now)?;
        ensure_active(deadline, cancellation)?;
        Ok(v)
    }
}
