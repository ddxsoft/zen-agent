#[allow(unused_imports)]
use super::*;

#[allow(dead_code)]
impl RuntimeArchitecture {
    pub(crate) fn feedback_sessions(&self) -> Arc<dyn SessionStorePort> {
        self.handles.sessions.clone()
    }
    pub(crate) fn retrieval_state(&self) -> crate::retrieval::runtime::RetrievalState {
        self.options.retrieval_state.clone().unwrap_or_default()
    }
    pub(crate) fn retrieval_knowledge_service(&self) -> Arc<KnowledgeService> {
        self.services.knowledge.clone()
    }
    pub(crate) fn retrieval_prompt_guard(&self) -> Arc<dyn PromptGuardPort> {
        self.handles.prompt_guard.clone()
    }

    pub(crate) fn new(
        mut handles: RuntimeDependencyHandles,
        mut options: RuntimeOptions,
        skill_attachment_policy_source: SkillAttachmentPolicySource,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        options.retrieval_state = Some(options.retrieval_state.unwrap_or_default());
        if options.team_enforced || options.team_feishu.is_some() {
            if let Some(semantic) = &options.semantic_memory {
                semantic.enable_team_budget(handles.budget.clone());
            }
            handles.chat_model = Arc::new(crate::team_tokens::TeamBudgetChatModel::new(
                handles.chat_model.clone(), handles.budget.clone(),
                options.team_model_max_output_tokens.unwrap_or(crate::team_tokens::DEFAULT_TEAM_MAX_OUTPUT_TOKENS),
            ));
            if options.semantic_fold_runtime_config.enabled {
                options.semantic_renderer = Some(Arc::new(crate::ChatModelSemanticRenderer::new(handles.chat_model.clone())));
            }
        }
        let services = Arc::new(RuntimeServices::build(
            &handles,
            &options,
            skill_attachment_policy_source.clone(),
            workspace_root.clone(),
            session_tool_budget_limit.clone(),
        ));
        let coordinator = RuntimeCoordinator::new(services.clone());
        Self {
            composition_id: Uuid::new_v4(),
            topology_id: Uuid::new_v4(),
            handles,
            services,
            coordinator,
            options,
            skill_attachment_policy_source,
            workspace_root,
            session_tool_budget_limit,
            turn_cancellations: Arc::new(
                crate::session::cancellation::TurnCancellationRegistry::new(1_024),
            ),
        }
    }

    pub(crate) fn options(&self) -> &RuntimeOptions {
        let _ = &self.options.llm_compaction_breaker_policy;
        &self.options
    }

    pub(crate) fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        self.handles.policy.team_policy_summary()
    }

    pub(crate) fn skill_attachment_policy_source(&self) -> &SkillAttachmentPolicySource {
        &self.skill_attachment_policy_source
    }

    pub(crate) async fn list_knowledge_backends_for_operator(
        &self,
    ) -> Result<crate::KnowledgeListSnapshot, crate::KnowledgeServiceError> {
        self.services.knowledge.list_for_operator().await
    }

    pub(crate) async fn inspect_knowledge_backend_for_operator(
        &self,
        backend_id: String,
    ) -> Result<crate::KnowledgeBackendOperatorSnapshot, crate::KnowledgeServiceError> {
        self.services
            .knowledge
            .inspect_for_operator(backend_id)
            .await
    }

    pub(crate) async fn check_knowledge_backend_for_operator(
        &self,
        backend_id: String,
    ) -> Result<crate::KnowledgeCheckSnapshot, crate::KnowledgeServiceError> {
        self.services.knowledge.check_for_operator(backend_id).await
    }

    pub(crate) async fn search_knowledge_for_operator(
        &self,
        request: crate::KnowledgeOperatorSearchRequest,
    ) -> Result<crate::KnowledgeSearchResponse, crate::KnowledgeServiceError> {
        self.services.knowledge.search_for_operator(request).await
    }

    pub(crate) async fn knowledge_readiness_for_operator(
        &self,
        now: time::OffsetDateTime,
    ) -> Result<crate::KnowledgeReadinessSnapshot, crate::KnowledgeServiceError> {
        self.services.knowledge.readiness_for_operator(now).await
    }

    pub(crate) fn task_store(&self) -> &dyn TaskStorePort {
        self.handles.tasks.as_ref()
    }
    pub(crate) fn task_store_handle(&self) -> Arc<dyn TaskStorePort> {
        self.handles.tasks.clone()
    }

    pub(crate) fn task_graph_store(&self) -> &dyn TaskGraphRuntimeStore {
        self.handles.task_graphs.as_ref()
    }

    pub(crate) fn context_guard_store(&self) -> &dyn ContextGuardStorePort {
        self.handles.context_guard.as_ref()
    }

    pub(crate) fn context_projection_store(&self) -> &dyn ContextProjectionStorePort {
        self.handles.context_projections.as_ref()
    }

    pub(crate) fn workspace_reduction_policy_store(
        &self,
    ) -> &dyn WorkspaceReductionPolicyStorePort {
        self.handles.workspace_reduction_policy.as_ref()
    }

    pub(crate) fn reduction_metrics_store(&self) -> &dyn ReductionMetricsStorePort {
        self.handles.reduction_metrics.as_ref()
    }

    pub(crate) fn canary_promotion_store(&self) -> &dyn CanaryPromotionStorePort {
        self.handles.canary_promotion.as_ref()
    }

    pub(crate) fn frontier_runtime_policy_store(
        &self,
    ) -> &dyn WorkspaceFrontierRuntimePolicyStorePort {
        self.handles.frontier_runtime_policy.as_ref()
    }

    pub(crate) async fn resolved_context_reduction_policy_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<zen_agent_domain::ResolvedContextReductionPolicy> {
        Ok(self
            .resolved_context_reduction_policy_with_digest_for_workspace(workspace_id)
            .await?
            .0)
    }

    pub(crate) async fn resolved_context_reduction_policy_with_digest_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<(zen_agent_domain::ResolvedContextReductionPolicy, String)> {
        let override_record = self
            .workspace_reduction_policy_store()
            .get_workspace_reduction_policy_override(workspace_id)
            .await?;
        let policy_digest = override_record
            .as_ref()
            .map(|record| record.policy_digest.clone())
            .unwrap_or_else(|| {
                digest_context_reduction_policy(&self.options.context_reduction_policy)
            });
        let mut release_default = self.options.context_reduction_policy.clone();
        release_default.global_context_planner_shadow_enabled |= self
            .options
            .context_budget_policy
            .global_context_planner_shadow_enabled;
        let resolved = zen_agent_domain::ContextReductionPolicy::resolve(
            zen_agent_domain::ContextReductionPolicyResolutionInput {
                release_default,
                workspace_override: override_record.map(|record| record.override_policy),
            },
        );
        Ok((resolved, policy_digest))
    }

    pub(crate) fn chat_model(&self) -> &dyn ChatModelPort {
        self.handles.chat_model.as_ref()
    }

    pub(crate) fn memory_service(&self) -> &MemoryService {
        self.services.memory.as_ref()
    }

    pub(crate) fn learning_service(&self) -> &LearningService {
        self.services.learning.as_ref()
    }

    pub(crate) fn autonomy_service(&self) -> &AutonomyService {
        self.services.autonomy.as_ref()
    }

    pub(crate) fn channel_service(&self) -> &ChannelService {
        self.services.channel.as_ref()
    }

    pub(crate) fn session_service(&self) -> &SessionService {
        self.services.session.as_ref()
    }

    pub(crate) fn session_event_watch_runner(
        &self,
    ) -> crate::session::service::SessionEventWatchRunner {
        crate::session::service::SessionEventWatchRunner::new(self.services.session.clone())
    }

    pub(crate) fn session_skill_maintenance_runner(&self) -> crate::SessionSkillMaintenanceRunner {
        self.services.session_skill_maintenance.clone()
    }

    pub(crate) fn session_skill_metrics_inspector(&self) -> crate::SessionSkillMetricsInspector {
        self.services.session_skill_metrics.clone()
    }

    pub(crate) fn task_event_watch_runner(&self) -> crate::task::service::TaskEventWatchRunner {
        crate::task::service::TaskEventWatchRunner::new(self.services.task.clone())
    }

    pub(crate) fn task_service(&self) -> &TaskService {
        self.services.task.as_ref()
    }

    pub(crate) fn background_scheduler_runner(
        &self,
    ) -> crate::task::service::BackgroundSchedulerRunner {
        crate::task::service::BackgroundSchedulerRunner::new(self.services.task.clone())
    }

    pub(crate) fn stewardship_service(&self) -> &StewardshipService {
        self.services.stewardship.as_ref()
    }

    pub(crate) fn service_names(&self) -> Vec<&'static str> {
        self.coordinator.service_names()
    }

    pub(crate) async fn start_session(&self) -> anyhow::Result<SessionRuntimeSnapshot> {
        self.coordinator.start_session().await
    }

    pub(crate) async fn start_session_with_input(
        &self,
        input: crate::session::api::StartSessionInput,
    ) -> anyhow::Result<SessionRuntimeSnapshot> {
        self.coordinator.start_session_with_input(input).await
    }

    pub(crate) async fn create_session_record(&self) -> anyhow::Result<SessionRecord> {
        self.services.session.create_record().await
    }

    pub(crate) async fn submit_prompt_and_capture_messages<F, M>(
        &self,
        submit: F,
        chat_model: &M,
        expected_user_prompt: Option<&str>,
    ) -> anyhow::Result<Vec<zen_agent_domain::ModelMessage>>
    where
        F: std::future::Future<Output = anyhow::Result<SubmitPromptResult>>,
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services
            .session
            .submit_prompt_and_capture_messages(submit, chat_model, expected_user_prompt)
            .await
    }

    pub(crate) fn captured_messages_for_test<M>(
        &self,
        chat_model: &M,
    ) -> Vec<zen_agent_domain::ModelMessage>
    where
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services.session.captured_messages_for_test(chat_model)
    }

    pub(crate) fn captured_requests_for_test<M>(
        &self,
        chat_model: &M,
    ) -> Vec<zen_agent_domain::ChatCompletionRequest>
    where
        M: crate::memory::workflow::retrieval::CapturedMessagesPort + ?Sized,
    {
        self.services.session.captured_requests_for_test(chat_model)
    }

    pub(crate) async fn get_session_record(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<SessionRecord>> {
        self.services.session.get_record(session_id).await
    }

    pub(crate) async fn get_session(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<SessionRuntimeSnapshot>> {
        self.services.session.get_session(session_id).await
    }

    pub(crate) fn snapshot(&self) -> RuntimeArchitectureSnapshot {
        RuntimeArchitectureSnapshot {
            service_count: self.services.service_names().len(),
            service_names: self
                .services
                .service_names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            dependency_counts: self.services.dependency_counts(),
            dependency_identity: self.composition_id.to_string(),
            topology_identity: self.topology_id.to_string(),
            coordinator_initialized: true,
            business_command_count: self.coordinator.business_command_count(),
        }
    }

    pub(crate) fn rebuild_with_options(&mut self, mut options: RuntimeOptions) {
        options.retrieval_state = self.options.retrieval_state.clone();
        let services = Arc::new(RuntimeServices::build(
            &self.handles,
            &options,
            self.skill_attachment_policy_source.clone(),
            self.workspace_root.clone(),
            self.session_tool_budget_limit.clone(),
        ));
        self.coordinator = RuntimeCoordinator::new(services.clone());
        self.services = services;
        self.options = options;
        self.topology_id = Uuid::new_v4();
    }

    pub(crate) fn update_options(&mut self, update: impl FnOnce(&mut RuntimeOptions)) {
        let mut options = self.options.clone();
        update(&mut options);
        self.rebuild_with_options(options);
    }
}
