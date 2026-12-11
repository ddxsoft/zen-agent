//! Session-scoped retrieval invoked after the original tool policy and audit gates.
use super::contract::KnowledgeToolSearchInput;
use super::research_dispatch::{PreparedWebResearchCall, WebResearchCallOutcome};
use crate::app::services::knowledge::{KnowledgeSearchResponse, KnowledgeService};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};
use time::OffsetDateTime;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::ToolExecutionContext;

pub(crate) struct RetrievalRuntime {
    pub(super) web: Option<crate::RuntimeWebRetrievalDeps>,
    history: Option<crate::RuntimeHistoryDeps>,
    sessions: Option<Arc<dyn zen_agent_ports::SessionStorePort>>,
    pub(super) credits: super::budget::WebCreditBudget,
    pub(super) concurrency: super::budget::WebConcurrency,
    pub(super) research_store: Option<Arc<dyn zen_agent_ports::WebResearchGrantStorePort>>,
    pub(super) research_sources: Arc<super::research_grant::WebResearchSources>,
    pub(crate) prompt_guard: Arc<dyn zen_agent_ports::PromptGuardPort>,
    pub(crate) snapshots: super::snapshots::WebSnapshotStore,
    pub(crate) knowledge: Arc<KnowledgeService>,
    pub(crate) references: super::knowledge_references::KnowledgeReferenceStore,
    pub(crate) knowledge_use_tracker: Option<Arc<crate::KnowledgeUseTracker>>,
    pub(crate) knowledge_feedback: Option<crate::RuntimeKnowledgeFeedbackDeps>,
}
#[derive(Clone)]
pub(crate) struct RetrievalState {
    credits: super::budget::WebCreditBudget,
    concurrency: super::budget::WebConcurrency,
    snapshots: super::snapshots::WebSnapshotStore,
    references: super::knowledge_references::KnowledgeReferenceStore,
    research_store: Option<Arc<dyn zen_agent_ports::WebResearchGrantStorePort>>,
    research_sources: Arc<super::research_grant::WebResearchSources>,
}
impl Default for RetrievalState {
    fn default() -> Self {
        Self {
            credits: super::budget::WebCreditBudget::new(20, 200),
            concurrency: Default::default(),
            snapshots: Default::default(),
            references: Default::default(),
            research_store: None,
            research_sources: Default::default(),
        }
    }
}
impl RetrievalState {
    pub(crate) fn with_research_store(
        mut self,
        store: Arc<dyn zen_agent_ports::WebResearchGrantStorePort>,
    ) -> Self {
        self.research_store = Some(store);
        self
    }

    pub(crate) async fn recover_web_research_budget(
        &self,
        store: &dyn zen_agent_ports::WebResearchGrantStorePort,
    ) -> anyhow::Result<()> {
        let charges = store
            .recover_web_research_dispatches(OffsetDateTime::now_utc())
            .await?;
        self.credits.restore_research_dispatches(charges)?;
        Ok(())
    }

    pub(crate) fn retained_usage(
        &self,
    ) -> (
        super::snapshots::SnapshotUsage,
        super::knowledge_references::ReferenceUsage,
    ) {
        (self.snapshots.usage(), self.references.usage())
    }
    pub(crate) fn web_usage(
        &self,
        workspace: &str,
        session: &str,
    ) -> (super::budget::WebCreditUsage, (usize, usize)) {
        (
            self.credits.usage(workspace, session),
            self.concurrency.available_slots(),
        )
    }
}
impl RetrievalRuntime {
    async fn search_batch(
        &self,
        deps: &crate::RuntimeWebRetrievalDeps,
        context: &ToolExecutionContext,
        session: &zen_agent_domain::SessionRecord,
        input: &zen_agent_domain::WebSearchInput,
        deadline: OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
        charged: &AtomicU32,
    ) -> Result<serde_json::Value, RetrievalError> {
        use zen_agent_domain::{SearchDepth, WebSearchRequest};

        use super::cache::{
            cached_search, saved_search, search_children, search_key, search_ttl, CacheBatch,
        };

        let queries = input
            .queries
            .as_deref()
            .unwrap_or_else(|| std::slice::from_ref(&input.query));
        let cost = if input.search_depth == SearchDepth::Advanced {
            2
        } else {
            1
        };
        let children = search_children(input).collect::<Vec<_>>();
        let keys = children
            .iter()
            .map(|child| search_key(deps, child))
            .collect();
        let mut cache = CacheBatch::load(
            deps,
            web_cache_scope(session),
            keys,
            search_ttl(deps, input),
        )
        .await;
        let misses = cache.hits.iter().filter(|entry| entry.is_none()).count();
        let mut reservations = if misses == 0 {
            Vec::new()
        } else {
            self.credits.try_reserve_batch(
                &context.workspace_id,
                &context.session_id,
                &vec![cost; misses],
            )?
        }
        .into_iter();
        let guard =
            super::guard::RetrievalContentGuard::new(self.prompt_guard.clone(), context.clone());
        let work = children
            .into_iter()
            .zip(cache.hits.iter_mut().map(Option::take))
            .map(|(child_input, hit)| {
                let reservation = hit
                    .is_none()
                    .then(|| reservations.next().expect("reserved miss"));
                let guard = &guard;
                async move {
                    let mut child_charged = 0;
                    let result = async {
                        let result = if let Some(hit) = hit {
                            cached_search(hit)
                                .ok_or_else(|| RetrievalError::new("web.cache_unavailable"))?
                        } else {
                            let mut reservation = reservation.expect("reserved miss");
                            let _slot = self
                                .concurrency
                                .acquire(&context.session_id, deadline, cancel)
                                .await?;
                            super::guard::ensure_active(deadline, cancel)?;
                            reservation.commit_dispatch()?;
                            child_charged = cost;
                            charged.fetch_add(cost, Ordering::Relaxed);
                            reservation
                                .settle_search_result(
                                    deps.port
                                        .search(WebSearchRequest {
                                            input: child_input,
                                            deadline,
                                        })
                                        .await,
                                )
                                .map_err(safe_error)?
                        };
                        guard.web_search(result, deadline, cancel).await
                    }
                    .await;
                    (result, child_charged)
                }
            });
        let mut outcomes = futures::future::join_all(work).await;
        cache
            .write(
                outcomes
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (outcome, charged))| {
                        let guarded = outcome.as_ref().ok()?;
                        (*charged > 0).then(|| (index, saved_search(&guarded.result)))
                    }),
            )
            .await;
        if input.queries.is_some() {
            super::projection::project_web_search_batch_with_cache(
                input,
                queries,
                outcomes,
                &cache.usage,
            )
        } else {
            let (result, charged) = outcomes.pop().expect("single search");
            let guarded = result?;
            super::projection::project_web_search_with_cache(
                input,
                &guarded.result,
                charged,
                guarded.blocked,
                &guarded.reasons,
                &cache.usage,
            )
        }
    }

    async fn extract_with_cache(
        &self,
        deps: &crate::RuntimeWebRetrievalDeps,
        session: &zen_agent_domain::SessionRecord,
        context: &ToolExecutionContext,
        extract: &zen_agent_domain::WebExtractInput,
        output_bytes: usize,
        deadline: OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
        charged: &AtomicU32,
    ) -> Result<serde_json::Value, RetrievalError> {
        use super::cache::CachedExtract;
        use zen_agent_domain::{WebExtractRequest, WebExtractResult};

        let mut cache = CachedExtract::load(deps, web_cache_scope(session), extract).await?;
        let mut result = WebExtractResult {
            pages: Vec::new(),
            failures: Vec::new(),
            usage: Default::default(),
        };
        if !cache.misses.urls.is_empty() {
            let cost = super::admission::extract_credits(&cache.misses);
            let mut reservation =
                self.credits
                    .try_reserve(&context.workspace_id, &context.session_id, cost)?;
            let _slot = self
                .concurrency
                .acquire(&context.session_id, deadline, cancel)
                .await?;
            super::guard::ensure_active(deadline, cancel)?;
            reservation.commit_dispatch()?;
            charged.fetch_add(cost, Ordering::Relaxed);
            result = deps
                .port
                .extract(WebExtractRequest {
                    input: cache.misses.clone(),
                    deadline,
                })
                .await
                .map_err(safe_error)?;
            reservation.settle_reported(result.usage.provider_reported_credits)?;
        }
        let result = cache.merge(result);
        let kind = extract.citation_kind();
        if result.pages.iter().any(|page| page.citation.kind != kind) {
            return Err(RetrievalError::new("web.provider_response_invalid"));
        }
        let guard =
            super::guard::RetrievalContentGuard::new(self.prompt_guard.clone(), context.clone());
        let result = guard
            .web_extract(result, deadline, cancel)
            .await?
            .into_result();
        cache.save(&result).await;
        self.project_guarded_extract(
            context,
            result,
            kind,
            output_bytes,
            charged.load(Ordering::Relaxed),
            deadline,
            cancel,
            OffsetDateTime::now_utc(),
            None,
            cache.usage(),
        )
    }

    pub(crate) fn with_knowledge_feedback(
        mut self,
        deps: Option<crate::RuntimeKnowledgeFeedbackDeps>,
    ) -> Self {
        self.knowledge_feedback = deps;
        self
    }
    pub(crate) fn with_knowledge_use_tracker(
        mut self,
        tracker: Option<Arc<crate::KnowledgeUseTracker>>,
    ) -> Self {
        self.knowledge_use_tracker = tracker;
        self
    }
    pub(crate) fn new(
        knowledge: Arc<KnowledgeService>,
        prompt_guard: Arc<dyn zen_agent_ports::PromptGuardPort>,
    ) -> Self {
        Self {
            web: None,
            history: None,
            sessions: None,
            credits: super::budget::WebCreditBudget::new(20, 200),
            concurrency: Default::default(),
            research_store: None,
            research_sources: Default::default(),
            prompt_guard,
            snapshots: Default::default(),
            knowledge,
            references: Default::default(),
            knowledge_use_tracker: None,
            knowledge_feedback: None,
        }
    }
    pub(crate) fn with_history(
        mut self,
        history: Option<crate::RuntimeHistoryDeps>,
        sessions: Arc<dyn zen_agent_ports::SessionStorePort>,
    ) -> Self {
        self.history = history;
        self.sessions = Some(sessions);
        self
    }
    pub(crate) fn with_web_deps(mut self, web: Option<crate::RuntimeWebRetrievalDeps>) -> Self {
        if let Some(deps) = &web {
            self.credits = self.credits.with_limits(
                deps.config.profile().session_credit_limit,
                deps.config.profile().runtime_credit_limit,
            );
        }
        self.web = web;
        self
    }
    pub(crate) fn with_state(mut self, state: RetrievalState) -> Self {
        self.credits = state.credits;
        self.concurrency = state.concurrency;
        self.snapshots = state.snapshots;
        self.references = state.references;
        self.research_store = state.research_store;
        self.research_sources = state.research_sources;
        self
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
        self.fetch_guarded(
            context,
            input,
            deadline,
            &tokio_util::sync::CancellationToken::new(),
            now,
        )
        .await
    }
}

#[async_trait::async_trait]
pub(crate) trait RetrievalToolRuntime: Send + Sync {
    fn configure_web_tool(&self, tool: &mut zen_agent_domain::ToolSpec);
    fn feedback_availability(&self) -> zen_agent_domain::ToolAvailability;
    fn delivered_knowledge_result(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        name: &str,
        input: &str,
        provider_tool: &str,
        output: &str,
    );
    async fn history_availability(
        &self,
        _turn: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> zen_agent_domain::ToolAvailability {
        zen_agent_domain::ToolAvailability::Disabled
    }
    fn rollback_result(
        &self,
        context: &ToolExecutionContext,
        name: &str,
        input: &str,
        output: &str,
    );
    async fn availability(
        &self,
        root: &std::path::Path,
        context: Option<&ToolExecutionContext>,
    ) -> (
        zen_agent_domain::ToolAvailability,
        zen_agent_domain::ToolAvailability,
    );
    async fn approval_binding(
        &self,
        context: &ToolExecutionContext,
        name: &str,
        input: &str,
    ) -> Result<super::admission::WebApprovalBinding, RetrievalError>;
    async fn prepare_research_call(
        &self,
        context: &ToolExecutionContext,
        owner_id: &zen_agent_domain::UserId,
        name: &str,
        input: &str,
        turn: &crate::session::cancellation::TurnExecutionContext,
        tool_call_id: zen_agent_domain::ToolCallId,
        policy_revision: &str,
    ) -> Result<PreparedWebResearchCall, RetrievalError>;
    async fn execute_research_call(
        &self,
        request: &zen_agent_ports::ToolExecutionRequest,
        prepared: &PreparedWebResearchCall,
        current_policy: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    ) -> WebResearchCallOutcome;
    fn delivered_research_result(&self, prepared: &PreparedWebResearchCall, output: &str);
    async fn execute_retrieval_tool(
        &self,
        request: zen_agent_ports::ToolExecutionRequest,
        session: &zen_agent_domain::SessionRecord,
        tool_call_id: &str,
        web_binding: Option<&super::admission::WebApprovalBinding>,
        turn_context: Option<&crate::session::cancellation::TurnExecutionContext>,
        policy_revision: &str,
    ) -> anyhow::Result<zen_agent_ports::ToolExecutionResult>;
}

pub(super) fn safe_error(error: anyhow::Error) -> RetrievalError {
    error
        .downcast::<RetrievalError>()
        .unwrap_or_else(|_| RetrievalError::new("retrieval.backend_unavailable"))
}

fn web_cache_scope(session: &zen_agent_domain::SessionRecord) -> zen_agent_adapters::WebCacheScope {
    zen_agent_adapters::WebCacheScope {
        workspace_id: zen_agent_domain::WorkspaceId(session.workspace_id.clone()),
        owner_id: session.owner_id,
    }
}

#[async_trait::async_trait]
impl RetrievalToolRuntime for RetrievalRuntime {
    fn configure_web_tool(&self, tool: &mut zen_agent_domain::ToolSpec) {
        zen_agent_domain::apply_web_depth_policy(
            tool,
            self.web
                .as_ref()
                .is_some_and(|d| d.config.profile().allow_advanced),
        );
    }

    fn feedback_availability(&self) -> zen_agent_domain::ToolAvailability {
        if self
            .knowledge_feedback
            .as_ref()
            .is_some_and(|d| d.enabled())
        {
            zen_agent_domain::ToolAvailability::Available
        } else {
            zen_agent_domain::ToolAvailability::Disabled
        }
    }
    fn delivered_knowledge_result(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        name: &str,
        input: &str,
        provider_tool: &str,
        output: &str,
    ) {
        self.track_knowledge_delivery(session, task, name, input, provider_tool, output);
    }
    async fn history_availability(
        &self,
        turn: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> zen_agent_domain::ToolAvailability {
        match (&self.history, &self.sessions) {
            (Some(deps), Some(sessions)) => deps.availability(sessions.clone(), turn).await,
            _ => zen_agent_domain::ToolAvailability::Disabled,
        }
    }
    fn rollback_result(
        &self,
        context: &ToolExecutionContext,
        name: &str,
        input: &str,
        output: &str,
    ) {
        if name.starts_with("native.history.") {
            if let Some(deps) = &self.history {
                deps.rollback(context, output);
            }
            return;
        }
        let Ok(scope) = super::snapshots::RetrievalScope::from_context(context) else {
            return;
        };
        let Ok(output) = serde_json::from_str::<serde_json::Value>(output) else {
            return;
        };
        match super::contract::parse_retrieval_input(name, input) {
            Ok(super::contract::RetrievalToolInput::WebFetch(
                zen_agent_domain::WebFetchInput::Initial { .. },
            )) => {
                if let Some(id) = output["snapshot_id"].as_str() {
                    self.snapshots.revoke_issued(&scope, id);
                }
            }
            Ok(super::contract::RetrievalToolInput::KnowledgeSearch(_)) => {
                let ids = output["hits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h["reference_id"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>();
                self.references.revoke_issued(&scope, ids);
            }
            _ => {}
        }
    }
    async fn availability(
        &self,
        root: &std::path::Path,
        context: Option<&ToolExecutionContext>,
    ) -> (
        zen_agent_domain::ToolAvailability,
        zen_agent_domain::ToolAvailability,
    ) {
        use zen_agent_domain::{SandboxProfile, ToolAvailability};
        let mut probe = context
            .cloned()
            .unwrap_or_else(ToolExecutionContext::test_default);
        probe.sandbox_profile = SandboxProfile::web_retrieval();
        let input =
            super::contract::parse_retrieval_input("native.web.search", r#"{"query":"readiness"}"#)
                .unwrap();
        let web = match &self.web {
            Some(deps) => super::admission::WebAdmission::new(
                Some(deps.config.profile().clone()),
                deps.credentials.clone(),
            )
            .check(&probe, &input)
            .await
            .is_ok(),
            None => false,
        };
        let knowledge = self.knowledge.tool_available(root, context).await;
        (
            if web {
                ToolAvailability::Available
            } else {
                ToolAvailability::SetupNeeded
            },
            if knowledge {
                ToolAvailability::Available
            } else {
                ToolAvailability::SetupNeeded
            },
        )
    }
    async fn approval_binding(
        &self,
        context: &ToolExecutionContext,
        name: &str,
        input: &str,
    ) -> Result<super::admission::WebApprovalBinding, RetrievalError> {
        let input = super::contract::parse_retrieval_input(name, input)?;
        self.knowledge
            .tool_scope(context)
            .await
            .map_err(|_| RetrievalError::new("web.scope_denied"))?;
        let deps = self
            .web
            .as_ref()
            .ok_or_else(|| RetrievalError::new("web.setup_needed"))?;
        let admitted = super::admission::WebAdmission::new(
            Some(deps.config.profile().clone()),
            deps.credentials.clone(),
        )
        .check(context, &input)
        .await?;
        Ok(admitted.binding(OffsetDateTime::now_utc()))
    }
    async fn prepare_research_call(
        &self,
        context: &ToolExecutionContext,
        owner_id: &zen_agent_domain::UserId,
        name: &str,
        input: &str,
        turn: &crate::session::cancellation::TurnExecutionContext,
        tool_call_id: zen_agent_domain::ToolCallId,
        policy_revision: &str,
    ) -> Result<PreparedWebResearchCall, RetrievalError> {
        self.prepare_web_research_call(
            context,
            owner_id,
            name,
            input,
            turn,
            tool_call_id,
            policy_revision,
        )
        .await
    }
    async fn execute_research_call(
        &self,
        request: &zen_agent_ports::ToolExecutionRequest,
        prepared: &PreparedWebResearchCall,
        current_policy: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    ) -> WebResearchCallOutcome {
        self.run_web_research_call(request, prepared, current_policy)
            .await
    }
    fn delivered_research_result(&self, prepared: &PreparedWebResearchCall, output: &str) {
        self.register_research_result(prepared, output);
    }
    async fn execute_retrieval_tool(
        &self,
        request: zen_agent_ports::ToolExecutionRequest,
        session: &zen_agent_domain::SessionRecord,
        tool_call_id: &str,
        binding: Option<&super::admission::WebApprovalBinding>,
        turn: Option<&crate::session::cancellation::TurnExecutionContext>,
        policy_revision: &str,
    ) -> anyhow::Result<zen_agent_ports::ToolExecutionResult> {
        use super::contract::{parse_retrieval_input, RetrievalToolInput};
        use zen_agent_domain::*;
        use zen_agent_ports::ToolExecutionResult;
        if matches!(
            request.tool_name.as_str(),
            "knowledge.feedback" | "knowledge.usage_report"
        ) {
            return Ok(self.execute_feedback_tool(request, turn).await);
        }
        if matches!(
            request.tool_name.as_str(),
            "native.history.search" | "native.history.read"
        ) {
            return Ok(match (&self.history, &self.sessions) {
                (Some(deps), Some(sessions)) => {
                    deps.execute(sessions.clone(), self.prompt_guard.clone(), request, turn)
                        .await
                }
                _ => ToolExecutionResult::failed_with_evidence(
                    "history.disabled",
                    serde_json::json!({"state":"failed","reason_code":"history.disabled"})
                        .to_string(),
                ),
            });
        }
        let now = OffsetDateTime::now_utc();
        let cancel = turn.map(|t| t.cancellation_token()).unwrap_or_default();
        let deadline = now
            + time::Duration::seconds(
                self.web
                    .as_ref()
                    .map_or(30, |d| d.config.profile().request_timeout_secs) as i64,
            );
        let batch_charged = AtomicU32::new(0);
        let search_id = (request.tool_name == "knowledge.search"
            && self
                .knowledge_use_tracker
                .as_ref()
                .is_some_and(|t| t.enabled()))
        .then(|| uuid::Uuid::new_v4().to_string());
        let mut knowledge_dispatched = false;
        let work = async {
            super::guard::ensure_active(deadline, &cancel)?;
            let input = parse_retrieval_input(&request.tool_name, &request.input_json)?;
            // Web and knowledge both require the actual session binding, never a caller root.
            self.knowledge
                .tool_scope(&request.context)
                .await
                .map_err(|_| RetrievalError::new("retrieval.scope_denied"))?;
            match input {
                RetrievalToolInput::KnowledgeSearch(input) => {
                    if !request
                        .context
                        .sandbox_profile
                        .allows(SandboxCapability::FilesystemRead)
                    {
                        return Err(RetrievalError::new("knowledge.scope_denied"));
                    }
                    knowledge_dispatched = true;
                    self.search_projected_tracked(
                        &request.context,
                        input,
                        deadline,
                        &cancel,
                        now,
                        search_id.as_deref(),
                    )
                    .await
                }
                RetrievalToolInput::KnowledgeFetch(input) => {
                    if !request
                        .context
                        .sandbox_profile
                        .allows(SandboxCapability::FilesystemRead)
                    {
                        return Err(RetrievalError::new("knowledge.scope_denied"));
                    }
                    knowledge_dispatched = true;
                    self.fetch_guarded(&request.context, input, deadline, &cancel, now)
                        .await
                }
                RetrievalToolInput::KnowledgeFeedback(_)
                | RetrievalToolInput::KnowledgeUsage(_) => unreachable!("feedback routed above"),
                input => {
                    let deps = self
                        .web
                        .as_ref()
                        .ok_or_else(|| RetrievalError::new("web.setup_needed"))?;
                    let admission = super::admission::WebAdmission::new(
                        Some(deps.config.profile().clone()),
                        deps.credentials.clone(),
                    );
                    let admitted = admission.check(&request.context, &input).await?;
                    admitted.verify_binding(binding, OffsetDateTime::now_utc())?;
                    if let RetrievalToolInput::WebSearch(input) = admitted.input() {
                        return self
                            .search_batch(
                                deps,
                                &request.context,
                                session,
                                input,
                                deadline,
                                &cancel,
                                &batch_charged,
                            )
                            .await;
                    }
                    if let RetrievalToolInput::WebFetch(WebFetchInput::Continue {
                        cursor,
                        max_output_bytes,
                    }) = admitted.input()
                    {
                        return self
                            .web_continue(
                                &request.context,
                                cursor,
                                *max_output_bytes,
                                deadline,
                                &cancel,
                                now,
                            )
                            .await;
                    }
                    match admitted.input() {
                        RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                            extract,
                            max_output_bytes,
                        }) => {
                            self.extract_with_cache(
                                deps,
                                session,
                                &request.context,
                                extract,
                                *max_output_bytes,
                                deadline,
                                &cancel,
                                &batch_charged,
                            )
                            .await
                        }
                        _ => Err(invalid_argument()),
                    }
                }
            }
        };
        let remaining: std::time::Duration = (deadline - now).try_into().unwrap_or_default();
        let outcome = tokio::select! { biased; _=cancel.cancelled()=>Err(RetrievalError::new("retrieval.cancelled")), result=tokio::time::timeout(remaining, work)=>result.unwrap_or_else(|_|Err(RetrievalError::new("web.timeout"))) };
        let charged = batch_charged.load(Ordering::Relaxed);
        let dispatched = charged > 0;
        let knowledge_failure = outcome.as_ref().err().and_then(|e| e.knowledge_backend()).map(|(id, kind, request_id)|
            serde_json::json!({"backend_id":id,"adapter_kind":kind,"backend_request_id":request_id}));
        let mut result = match outcome {
            Ok(mut value) if value["state"] == "failed" => {
                let code = if value["guard_blocked_count"].as_u64().unwrap_or(0) > 0 {
                    "retrieval.content_blocked"
                } else if request.tool_name == "knowledge.search" {
                    let reason = value["diagnostics"]["backend_diagnostics"]
                        .as_array()
                        .and_then(|items| {
                            items.iter().find(|item| {
                                !matches!(item["state"].as_str(), Some("Ready" | "ZeroMatch"))
                            })
                        })
                        .and_then(|item| serde_json::from_value(item["reason_code"].clone()).ok())
                        .unwrap_or(zen_agent_domain::KnowledgeReasonCode::BackendFailed);
                    super::contract::knowledge_failure_reason(reason)
                } else if request.tool_name == "native.web.search" {
                    value["reason_code"]
                        .as_str()
                        .unwrap_or("web.provider_response_invalid")
                } else {
                    "web.extract_failed"
                }
                .to_owned();
                value["reason_code"] = serde_json::json!(&code);
                value["dispatched"] = serde_json::json!(dispatched);
                ToolExecutionResult::failed_with_evidence(code, value.to_string())
            }
            Ok(value) => ToolExecutionResult::succeeded(value.to_string()),
            Err(error) => {
                let evidence = serde_json::json!({
                    "state": "failed", "reason_code": error.reason_code(), "dispatched": dispatched,
                    "usage": {"budget_charged_credits": charged,
                        "provider_reported_credits": error.credit_evidence().map(|c| c.1),
                        "accounting": "conservative"},
                    "retryable": error.retryable(), "retry_after_secs": error.retry_after_secs(),
                    "knowledge_backend": knowledge_failure,
                });
                ToolExecutionResult::failed_with_evidence(
                    error.reason_code(),
                    super::projection::with_cursor_recovery_hint(evidence).to_string(),
                )
            }
        };
        if knowledge_dispatched {
            self.track_knowledge_outcome(
                &request.context,
                turn,
                tool_call_id,
                policy_revision,
                &request.tool_name,
                &request.input_json,
                search_id.as_deref(),
                &mut result,
            )
            .await;
        }
        Ok(result)
    }
}
