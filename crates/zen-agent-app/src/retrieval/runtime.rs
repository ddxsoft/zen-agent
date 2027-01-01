//! Session-scoped retrieval invoked after the original tool policy and audit gates.
use super::contract::KnowledgeToolSearchInput;
use super::research_dispatch::{PreparedWebResearchCall, WebResearchCallOutcome};
use super::research_run::ResearchRun;
use crate::app::services::knowledge::{KnowledgeSearchResponse, KnowledgeService};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};
use time::OffsetDateTime;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::{ResearchRunCall, ToolExecutionContext};

pub(crate) struct RetrievalRuntime {
    pub(super) web: Arc<crate::ReloadableWebRetrievalRuntime>,
    history: Option<crate::RuntimeHistoryDeps>,
    sessions: Option<Arc<dyn zen_agent_ports::SessionStorePort>>,
    pub(super) credits: super::budget::WebCreditBudget,
    pub(super) concurrency: super::budget::WebConcurrency,
    pub(super) research_store: Option<Arc<dyn zen_agent_ports::WebResearchGrantStorePort>>,
    pub(super) run_store: Option<Arc<dyn zen_agent_ports::ResearchRunStorePort>>,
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
    pub(crate) run_store: Option<Arc<dyn zen_agent_ports::ResearchRunStorePort>>,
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
            run_store: None,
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

    pub(crate) fn with_run_store(
        mut self,
        store: Arc<dyn zen_agent_ports::ResearchRunStorePort>,
    ) -> Self {
        self.run_store = Some(store);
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
        provider: zen_agent_domain::WebSearchProvider,
        deadline: OffsetDateTime,
        cancel: &tokio_util::sync::CancellationToken,
        charged: &AtomicU32,
        run: Option<(&ResearchRun, &str)>,
        delegated: Option<&super::research_run::DelegatedResearch>,
    ) -> Result<serde_json::Value, RetrievalError> {
        use zen_agent_domain::{SearchDepth, WebSearchProvider, WebSearchRequest};

        use super::cache::{
            cached_search, saved_search, search_children, search_key, search_ttl, CacheBatch,
        };

        let port: &dyn zen_agent_ports::WebRetrievalPort = match provider {
            WebSearchProvider::Tavily => &*deps.port,
            WebSearchProvider::Brave => {
                #[cfg(feature = "web-test-fixture")]
                {
                    deps.brave_search_fixture
                        .as_deref()
                        .ok_or_else(|| RetrievalError::new("web.provider_qualification_required"))?
                }
                #[cfg(not(feature = "web-test-fixture"))]
                return Err(RetrievalError::new("web.provider_qualification_required"));
            }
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
        let scope = web_cache_scope(session);
        let mut cache = match provider {
            WebSearchProvider::Tavily => {
                let keys = children
                    .iter()
                    .map(|child| search_key(deps, child))
                    .collect();
                CacheBatch::load(deps, scope, keys, search_ttl(deps, input)).await
            }
            WebSearchProvider::Brave => CacheBatch::without_storage(scope, children.len()),
        };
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
        if let Some((run, call_id)) = run {
            let estimates = cache
                .hits
                .iter()
                .map(|hit| if hit.is_none() { cost } else { 0 })
                .collect::<Vec<_>>();
            run.reserve(
                call_id,
                ResearchRunCall::Search {
                    query_count: queries.len(),
                },
                &estimates,
            )
            .await?;
        }
        let guard =
            super::guard::RetrievalContentGuard::new(self.prompt_guard.clone(), context.clone());
        let work = children
            .into_iter()
            .zip(cache.hits.iter_mut().map(Option::take))
            .enumerate()
            .map(|(index, (child_input, hit))| {
                let reservation = hit
                    .is_none()
                    .then(|| reservations.next().expect("reserved miss"));
                let guard = &guard;
                async move {
                    let mut child_charged = 0;
                    let result = async {
                        let mut result = if let Some(hit) = hit {
                            cached_search(hit)
                                .ok_or_else(|| RetrievalError::new("web.cache_unavailable"))?
                        } else {
                            let mut reservation = reservation.expect("reserved miss");
                            let _slot = self
                                .concurrency
                                .acquire(&context.session_id, deadline, cancel)
                                .await?;
                            super::guard::ensure_active(deadline, cancel)?;
                            let request = WebSearchRequest {
                                input: child_input,
                                deadline,
                            };
                            let result = if let Some(delegated) = delegated {
                                let (run, call_id) = run.ok_or_else(|| {
                                    RetrievalError::new("research.state_unavailable")
                                })?;
                                port.search_authorized(
                                    request,
                                    Box::pin(async {
                                        delegated.verify_web_configuration(deps).await?;
                                        reservation.ensure_dispatch_available()?;
                                        run.commit_part(call_id, index as u8, deadline, cancel)
                                            .await?;
                                        reservation.mark_dispatched();
                                        child_charged = cost;
                                        charged.fetch_add(cost, Ordering::Relaxed);
                                        Ok(())
                                    }),
                                )
                                .await
                            } else {
                                if let Some((run, call_id)) = run {
                                    reservation.ensure_dispatch_available()?;
                                    run.commit_part(call_id, index as u8, deadline, cancel)
                                        .await?;
                                    reservation.mark_dispatched();
                                } else {
                                    reservation.commit_dispatch()?;
                                }
                                child_charged = cost;
                                charged.fetch_add(cost, Ordering::Relaxed);
                                port.search(request).await
                            };
                            reservation
                                .settle_search_result(result)
                                .map_err(safe_error)?
                        };
                        if let Some(delegated) = delegated {
                            result.items.retain(|item| delegated.permits_url(&item.url));
                        }
                        guard
                            .web_search_for_provider(result, deadline, cancel, provider)
                            .await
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
            super::projection::project_web_search_batch_with_route(
                input,
                queries,
                outcomes,
                &cache.usage,
                provider,
            )
        } else {
            let (result, charged) = outcomes.pop().expect("single search");
            let guarded = result?;
            super::projection::project_web_search_with_route(
                input,
                &guarded.result,
                charged,
                guarded.blocked,
                &guarded.reasons,
                &cache.usage,
                provider,
                delegated.is_some(),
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
        run: Option<(&ResearchRun, &str)>,
        delegated: Option<&super::research_run::DelegatedResearch>,
    ) -> Result<serde_json::Value, RetrievalError> {
        use super::cache::CachedExtract;
        use zen_agent_domain::{WebExtractRequest, WebExtractResult};

        let mut cache = CachedExtract::load(deps, web_cache_scope(session), extract).await?;
        let cost = if cache.misses.urls.is_empty() {
            0
        } else {
            super::admission::extract_credits(&cache.misses)
        };
        if let Some((run, call_id)) = run {
            run.reserve(
                call_id,
                ResearchRunCall::Extract {
                    urls: extract.urls.clone(),
                },
                &[cost],
            )
            .await?;
        }
        let mut result = WebExtractResult {
            pages: Vec::new(),
            failures: Vec::new(),
            usage: Default::default(),
        };
        if !cache.misses.urls.is_empty() {
            let mut reservation =
                self.credits
                    .try_reserve(&context.workspace_id, &context.session_id, cost)?;
            let _slot = self
                .concurrency
                .acquire(&context.session_id, deadline, cancel)
                .await?;
            super::guard::ensure_active(deadline, cancel)?;
            let request = WebExtractRequest {
                input: cache.misses.clone(),
                deadline,
            };
            result = if let Some(delegated) = delegated {
                let (run, call_id) =
                    run.ok_or_else(|| RetrievalError::new("research.state_unavailable"))?;
                deps.port
                    .extract_authorized(
                        request,
                        Box::pin(async {
                            delegated.verify_web_configuration(deps).await?;
                            reservation.ensure_dispatch_available()?;
                            run.commit_part(call_id, 0, deadline, cancel).await?;
                            reservation.mark_dispatched();
                            charged.fetch_add(cost, Ordering::Relaxed);
                            Ok(())
                        }),
                    )
                    .await
            } else {
                if let Some((run, call_id)) = run {
                    reservation.ensure_dispatch_available()?;
                    run.commit_part(call_id, 0, deadline, cancel).await?;
                    reservation.mark_dispatched();
                } else {
                    reservation.commit_dispatch()?;
                }
                charged.fetch_add(cost, Ordering::Relaxed);
                deps.port.extract(request).await
            }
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
        // The adapter keys pages by the requested URL, so this is an identity check
        // against the cache-miss set: pages merged from cache must never become evidence.
        let paid_urls = if run.is_some() {
            result
                .pages
                .iter()
                .filter(|page| cache.misses.urls.contains(&page.url))
                .map(|page| page.url.clone())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let evidence_id = run
            .filter(|_| {
                result
                    .pages
                    .first()
                    .is_some_and(|page| paid_urls.contains(&page.url))
            })
            .map(|(_, call_id)| super::research_evidence::evidence_id(call_id));
        let projection = self.project_guarded_extract(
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
            evidence_id.as_deref(),
        )?;
        if let (Some((run, call_id)), Some(snapshot_id)) = (run, projection["snapshot_id"].as_str())
        {
            if let Err(error) = run
                .store
                .stage_research_extract_sources(&run.key, call_id, snapshot_id, &paid_urls)
                .await
            {
                let scope = super::snapshots::RetrievalScope::from_context(context)?;
                self.snapshots.revoke_issued(&scope, snapshot_id);
                return Err(super::research_run::store_error(error));
            }
        }
        Ok(projection)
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
            web: Arc::new(crate::ReloadableWebRetrievalRuntime::new(None)),
            history: None,
            sessions: None,
            credits: super::budget::WebCreditBudget::new(20, 200),
            concurrency: Default::default(),
            research_store: None,
            run_store: None,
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
    pub(crate) fn with_web_runtime(
        mut self,
        web: Option<Arc<crate::ReloadableWebRetrievalRuntime>>,
    ) -> Self {
        let runtime =
            web.unwrap_or_else(|| Arc::new(crate::ReloadableWebRetrievalRuntime::new(None)));
        if let Some(deps) = runtime.snapshot() {
            self.credits = self.credits.with_limits(
                deps.config.profile().session_credit_limit,
                deps.config.profile().runtime_credit_limit,
            );
        }
        self.web = runtime;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_web_deps(mut self, web: Option<crate::RuntimeWebRetrievalDeps>) -> Self {
        if let Some(deps) = &web {
            self.credits = self.credits.with_limits(
                deps.config.profile().session_credit_limit,
                deps.config.profile().runtime_credit_limit,
            );
        }
        self.web = Arc::new(crate::ReloadableWebRetrievalRuntime::new(web));
        self
    }
    pub(crate) fn with_state(mut self, state: RetrievalState) -> Self {
        self.credits = state.credits;
        self.concurrency = state.concurrency;
        self.snapshots = state.snapshots;
        self.references = state.references;
        self.research_store = state.research_store;
        self.run_store = state.run_store;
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
    async fn research_run(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        turn: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<Option<super::research_run::ResearchRun>, RetrievalError>;
    async fn delivered_research_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_name: &str,
        tool_call_id: &str,
        output: &str,
        turn: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> anyhow::Result<()>;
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
        task: &zen_agent_domain::TaskRecord,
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
    async fn research_run(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        turn: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<Option<super::research_run::ResearchRun>, RetrievalError> {
        super::research_run::ResearchRun::load(
            self.run_store.as_ref(),
            super::research_run::run_key_for_turn(session, task, turn),
        )
        .await
    }

    async fn delivered_research_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_name: &str,
        tool_call_id: &str,
        output: &str,
        turn: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> anyhow::Result<()> {
        if let Some(run) = self.research_run(session, task, turn).await? {
            let value: serde_json::Value = serde_json::from_str(output)?;
            match tool_name {
                "native.web.search" => {
                    let urls = value["results"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|result| result["url"].as_str())
                        .map(zen_agent_adapters::normalize_web_url)
                        .collect::<Result<Vec<_>, _>>()?;
                    run.store
                        .record_research_search_sources(&run.key, tool_call_id, &urls)
                        .await
                        .map_err(super::research_run::store_error)?;
                }
                "native.web.fetch" => {
                    if let Some(snapshot_id) = value["snapshot_id"].as_str() {
                        run.store
                            .record_research_extract_snapshot(&run.key, tool_call_id, snapshot_id)
                            .await
                            .map_err(super::research_run::store_error)?;
                        super::research_evidence::index_delivered(
                            &run,
                            tool_call_id,
                            snapshot_id,
                            &value,
                        )
                        .await?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn configure_web_tool(&self, tool: &mut zen_agent_domain::ToolSpec) {
        zen_agent_domain::apply_web_depth_policy(
            tool,
            self.web
                .snapshot()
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
        let web_snapshot = self.web.snapshot();
        let web = match web_snapshot.as_ref() {
            Some(deps) => super::search_routing::admit(deps, &probe, &input)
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
            .snapshot()
            .ok_or_else(|| RetrievalError::new("web.setup_needed"))?;
        let admitted = super::search_routing::admit(&deps, context, &input).await?;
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
        task: &zen_agent_domain::TaskRecord,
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
        let run = self.research_run(session, task, turn).await?;
        let run_call = run.as_ref().map(|run| (run, tool_call_id));
        let delegated = turn.and_then(|turn| turn.delegated_research());
        if delegated.is_some()
            && run
                .as_ref()
                .is_none_or(|run| run.key.child_authority.is_none())
        {
            return Err(RetrievalError::new("research.state_unavailable").into());
        }
        let cancel = turn.map(|t| t.cancellation_token()).unwrap_or_default();
        let web_snapshot = self.web.snapshot();
        let deadline = now
            + time::Duration::seconds(
                web_snapshot
                    .as_ref()
                    .map_or(30, |d| d.config.profile().request_timeout_secs) as i64,
            );
        let batch_charged = AtomicU32::new(0);
        let mut search_provider = WebSearchProvider::Tavily;
        let search_id = (request.tool_name == "knowledge.search"
            && self
                .knowledge_use_tracker
                .as_ref()
                .is_some_and(|t| t.enabled()))
        .then(|| uuid::Uuid::new_v4().to_string());
        let mut knowledge_dispatched = false;
        let work = async {
            super::guard::ensure_active(deadline, &cancel)?;
            let mut input = parse_retrieval_input(&request.tool_name, &request.input_json)?;
            if let Some(delegated) = delegated {
                delegated.constrain(&mut input)?;
            }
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
                mut input => {
                    let deps = web_snapshot
                        .as_ref()
                        .ok_or_else(|| RetrievalError::new("web.setup_needed"))?;
                    if let (RetrievalToolInput::WebSearch(ref mut search), Some(overrides)) =
                        (&mut input, deps.search_policy_overrides.as_ref())
                    {
                        let max_allowed = overrides.max_results.clamp(1, 20);
                        search.max_results = search.max_results.min(max_allowed);
                        if !overrides.allowed_domains.is_empty() {
                            if search.include_domains.is_empty() {
                                search.include_domains = overrides.allowed_domains.clone();
                            } else {
                                search.include_domains.retain(|domain| {
                                    overrides
                                        .allowed_domains
                                        .iter()
                                        .any(|allowed| domain == allowed)
                                });
                            }
                        }
                        for blocked in &overrides.blocked_domains {
                            if !search.exclude_domains.contains(blocked) {
                                search.exclude_domains.push(blocked.clone());
                            }
                        }
                    }
                    let admitted = if delegated.is_some() {
                        super::admission::WebAdmission::new(
                            Some(deps.config.profile().clone()),
                            deps.credentials.clone(),
                        )
                        .check_delegated(&request.context, &input)
                        .await
                    } else {
                        super::search_routing::admit(deps, &request.context, &input).await
                    }
                    .map_err(|error| {
                        if binding
                            .and_then(|binding| binding.search_route.as_ref())
                            .is_some()
                        {
                            RetrievalError::new("web.approval_changed")
                        } else {
                            error
                        }
                    })?;
                    if let Some(delegated) = delegated {
                        if binding.is_some()
                            || admitted.search_provider() != WebSearchProvider::Tavily
                            || admitted.evidence().0 != delegated.scope.web_config_digest
                        {
                            return Err(RetrievalError::new("web.approval_changed"));
                        }
                    } else {
                        admitted.verify_binding(binding, OffsetDateTime::now_utc())?;
                    }
                    if let RetrievalToolInput::WebSearch(input) = admitted.input() {
                        search_provider = admitted.search_provider();
                        return self
                            .search_batch(
                                deps,
                                &request.context,
                                session,
                                input,
                                search_provider,
                                deadline,
                                &cancel,
                                &batch_charged,
                                run_call,
                                delegated,
                            )
                            .await;
                    }
                    if let RetrievalToolInput::WebFetch(WebFetchInput::Continue {
                        cursor,
                        max_output_bytes,
                    }) = admitted.input()
                    {
                        return self
                            .web_continue_for_run(
                                &request.context,
                                cursor,
                                *max_output_bytes,
                                deadline,
                                &cancel,
                                now,
                                run_call,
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
                                run_call,
                                delegated,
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
        let outcome = if let Some((run, call_id)) = run_call {
            match run.store.release_research_run_call(&run.key, call_id).await {
                Ok(()) => outcome,
                Err(error) => Err(super::research_run::store_error(error)),
            }
        } else {
            outcome
        };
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
                let mut evidence = serde_json::json!({
                    "state": "failed", "reason_code": error.reason_code(), "dispatched": dispatched,
                    "usage": {"budget_charged_credits": charged,
                        "provider_reported_credits": error.credit_evidence().map(|c| c.1),
                        "accounting": "conservative"},
                    "retryable": error.retryable(), "retry_after_secs": error.retry_after_secs(),
                    "knowledge_backend": knowledge_failure,
                });
                if search_provider == WebSearchProvider::Brave {
                    super::projection::attach_candidate_usage(&mut evidence, charged);
                }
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
