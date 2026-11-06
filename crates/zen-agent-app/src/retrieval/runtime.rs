//! Session-scoped retrieval invoked after the original tool policy and audit gates.
use super::contract::KnowledgeToolSearchInput;
use crate::app::services::knowledge::{KnowledgeSearchResponse, KnowledgeService};
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::RetrievalError;
use zen_agent_ports::ToolExecutionContext;

pub(crate) struct RetrievalRuntime {
    web: Option<crate::RuntimeWebRetrievalDeps>,
    history: Option<crate::RuntimeHistoryDeps>,
    sessions: Option<Arc<dyn zen_agent_ports::SessionStorePort>>,
    credits: super::budget::WebCreditBudget,
    concurrency: super::budget::WebConcurrency,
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
}
impl Default for RetrievalState {
    fn default() -> Self {
        Self {
            credits: super::budget::WebCreditBudget::new(20, 200),
            concurrency: Default::default(),
            snapshots: Default::default(),
            references: Default::default(),
        }
    }
}
impl RetrievalState {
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
    async fn execute_retrieval_tool(
        &self,
        request: zen_agent_ports::ToolExecutionRequest,
        tool_call_id: &str,
        web_binding: Option<&super::admission::WebApprovalBinding>,
        turn_context: Option<&crate::session::cancellation::TurnExecutionContext>,
        policy_revision: &str,
    ) -> anyhow::Result<zen_agent_ports::ToolExecutionResult>;
}

fn safe_error(error: anyhow::Error) -> RetrievalError {
    error
        .downcast::<RetrievalError>()
        .unwrap_or_else(|_| RetrievalError::new("retrieval.backend_unavailable"))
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
    async fn execute_retrieval_tool(
        &self,
        request: zen_agent_ports::ToolExecutionRequest,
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
        let mut dispatched = false;
        let mut charged = 0;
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
                    let _slot = self
                        .concurrency
                        .acquire(&request.context.session_id, deadline, &cancel)
                        .await?;
                    let mut reservation = admitted
                        .reserve_credits(&self.credits)?
                        .ok_or_else(invalid_argument)?;
                    // ToolService has durably written ToolCallStarted before entering this port.
                    super::guard::ensure_active(deadline, &cancel)?;
                    charged = admitted.evidence().2;
                    reservation.mark_dispatched();
                    dispatched = true;
                    match admitted.input() {
                        RetrievalToolInput::WebSearch(input) => {
                            let result = reservation
                                .settle_search_result(
                                    deps.port
                                        .search(WebSearchRequest {
                                            input: input.clone(),
                                            deadline,
                                        })
                                        .await,
                                )
                                .map_err(safe_error)?;
                            self.web_search(
                                &request.context,
                                input.clone(),
                                result,
                                charged,
                                deadline,
                                &cancel,
                            )
                            .await
                        }
                        RetrievalToolInput::WebFetch(WebFetchInput::Initial {
                            extract,
                            max_output_bytes,
                        }) => {
                            let result = deps
                                .port
                                .extract(WebExtractRequest {
                                    input: extract.clone(),
                                    deadline,
                                })
                                .await
                                .map_err(safe_error)?;
                            reservation.settle_reported(result.usage.provider_reported_credits)?;
                            self.web_extract(
                                &request.context,
                                result,
                                *max_output_bytes,
                                charged,
                                deadline,
                                &cancel,
                                now,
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
        let knowledge_failure = outcome.as_ref().err().and_then(|e| e.knowledge_backend()).map(|(id, kind, request_id)|
            serde_json::json!({"backend_id":id,"adapter_kind":kind,"backend_request_id":request_id}));
        let mut result=match outcome {
            Ok(mut value) if value["state"] == "failed" => {
                let code = if value["guard_blocked_count"].as_u64().unwrap_or(0)>0 {
                    "retrieval.content_blocked"
                } else if request.tool_name == "knowledge.search" {
                    let reason = value["diagnostics"]["backend_diagnostics"].as_array()
                        .and_then(|items| items.iter().find(|item| !matches!(item["state"].as_str(),Some("Ready"|"ZeroMatch"))))
                        .and_then(|item|serde_json::from_value(item["reason_code"].clone()).ok())
                        .unwrap_or(zen_agent_domain::KnowledgeReasonCode::BackendFailed);
                    super::contract::knowledge_failure_reason(reason)
                } else { "web.extract_failed" };
                value["reason_code"] = serde_json::json!(code);
                value["dispatched"] = serde_json::json!(dispatched);
                ToolExecutionResult::failed_with_evidence(code.to_owned(), value.to_string())
            }
            Ok(value) => ToolExecutionResult::succeeded(value.to_string()),
            Err(error) => ToolExecutionResult::failed_with_evidence(error.reason_code().to_owned(), serde_json::json!({"state":"failed","reason_code":error.reason_code(),"dispatched":dispatched,"usage":{"budget_charged_credits":charged,"provider_reported_credits":error.credit_evidence().map(|c|c.1),"accounting":"conservative"},"retryable":error.retryable(),"retry_after_secs":error.retry_after_secs(),"knowledge_backend":knowledge_failure}).to_string()),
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
