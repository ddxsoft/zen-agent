#[allow(unused_imports)]
use super::*;

#[allow(dead_code)]
impl RuntimeArchitecture {
    pub(crate) fn feedback_sessions(&self) -> Arc<dyn SessionStorePort> {
        self.repos.core.sessions.clone()
    }
    pub(crate) fn program_async_manager(
        &self,
    ) -> Option<Arc<crate::app::program_async_manager::ProgramAsyncRunManager>> {
        self.options.program_async_manager.clone()
    }
    pub(crate) fn shell_async_manager(
        &self,
    ) -> Arc<crate::app::shell_async_manager::ShellAsyncRunManager> {
        self.options.shell_async_manager.clone()
    }
    pub(crate) fn ops_metrics_service(
        &self,
    ) -> Arc<crate::app::services::ops_metrics::OpsMetricsService> {
        self.services.ops_metrics.clone()
    }
    pub(crate) fn retrieval_state(&self) -> crate::retrieval::runtime::RetrievalState {
        self.options.retrieval_state.clone().unwrap_or_default()
    }
    pub(crate) fn retrieval_knowledge_service(&self) -> Arc<KnowledgeService> {
        self.services.knowledge.clone()
    }
    pub(crate) fn retrieval_prompt_guard(&self) -> Arc<dyn PromptGuardPort> {
        self.adapters.prompt_guard.clone()
    }

    pub(crate) fn new(
        repos: StorageRepos,
        mut adapters: RuntimeAdapters,
        service_ports: RuntimeServicePorts,
        mut options: RuntimeOptions,
        skill_attachment_policy_source: SkillAttachmentPolicySource,
        workspace_root: PathBuf,
        session_tool_budget_limit: PersonalBudgetLimit,
    ) -> Self {
        options.retrieval_state = Some(options.retrieval_state.unwrap_or_default());
        if options.program_async_manager.is_none() {
            options.program_async_manager = Some(Arc::new(
                crate::app::program_async_manager::ProgramAsyncRunManager::new(),
            ));
        }
        if options.team_enforced || options.team_feishu.is_some() {
            if let Some(semantic) = &options.semantic_memory {
                semantic.enable_team_budget(repos.core.budget.clone());
            }
            adapters.chat_model = Arc::new(crate::team_tokens::TeamBudgetChatModel::new(
                adapters.chat_model.clone(),
                repos.core.budget.clone(),
                options
                    .team_model_max_output_tokens
                    .unwrap_or(crate::team_tokens::DEFAULT_TEAM_MAX_OUTPUT_TOKENS),
            ));
            if options.semantic_fold_runtime_config.enabled {
                options.semantic_renderer = Some(Arc::new(crate::ChatModelSemanticRenderer::new(
                    adapters.chat_model.clone(),
                )));
            }
        }
        let services = Arc::new(RuntimeServices::build(
            &repos,
            &adapters,
            &service_ports,
            &options,
            skill_attachment_policy_source.clone(),
            workspace_root.clone(),
            session_tool_budget_limit.clone(),
        ));
        Self {
            composition_id: Uuid::new_v4(),
            topology_id: Uuid::new_v4(),
            repos,
            adapters,
            service_ports,
            services,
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
        self.adapters.policy.team_policy_summary()
    }

    pub(crate) fn skill_attachment_policy_source(&self) -> &SkillAttachmentPolicySource {
        &self.skill_attachment_policy_source
    }

    pub(crate) fn knowledge_service(&self) -> &KnowledgeService {
        self.services.knowledge.as_ref()
    }

    pub(crate) fn task_store(&self) -> &dyn TaskStorePort {
        self.repos.core.tasks.as_ref()
    }
    pub(crate) fn task_store_handle(&self) -> Arc<dyn TaskStorePort> {
        self.repos.core.tasks.clone()
    }

    pub(crate) fn task_graph_store(&self) -> &dyn TaskGraphRuntimeStore {
        self.repos.core.task_graphs.as_ref()
    }

    pub(crate) fn subagent_policy_revision(&self) -> &str {
        self.adapters.policy.policy_revision().unwrap_or("builtin")
    }

    pub(crate) async fn permits_subagent_tool(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        name: &str,
    ) -> anyhow::Result<bool> {
        let Some(spec) = self.adapters.tool_registry.get_tool(name).await? else {
            return Ok(false);
        };
        if spec.source != zen_agent_domain::ToolSource::StaticBuiltin
            || spec.backend != zen_agent_domain::ToolBackend::NativeBuiltin
            || spec.availability != zen_agent_domain::ToolAvailability::Available
        {
            return Ok(false);
        }
        let request = zen_agent_domain::ToolPolicyRequest::for_tool(
            session.workspace_id.clone(), session.session_id.0.to_string(),
            task.task_id.0.to_string(), name.to_owned(), 1,
        ).with_registered_tool(&spec);
        let decision = self.adapters.policy.evaluate_tool_request(request).await?;
        Ok(decision.outcome == zen_agent_domain::PolicyDecisionOutcome::Allow)
    }

    pub(crate) fn context_guard_store(&self) -> &dyn ContextGuardStorePort {
        self.repos.memory_and_context.context_guard.as_ref()
    }

    pub(crate) fn context_projection_store(&self) -> &dyn ContextProjectionStorePort {
        self.repos.memory_and_context.context_projections.as_ref()
    }

    pub(crate) fn workspace_reduction_policy_store(
        &self,
    ) -> &dyn WorkspaceReductionPolicyStorePort {
        self.repos
            .memory_and_context
            .workspace_reduction_policy
            .as_ref()
    }

    pub(crate) fn reduction_metrics_store(&self) -> &dyn ReductionMetricsStorePort {
        self.repos.memory_and_context.reduction_metrics.as_ref()
    }

    pub(crate) fn canary_promotion_store(&self) -> &dyn CanaryPromotionStorePort {
        self.repos.memory_and_context.canary_promotion.as_ref()
    }

    pub(crate) fn frontier_runtime_policy_store(
        &self,
    ) -> &dyn WorkspaceFrontierRuntimePolicyStorePort {
        self.service_ports.frontier_runtime_policy.as_ref()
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
        self.adapters.chat_model.as_ref()
    }

    pub(crate) fn memory_service(&self) -> &MemoryService {
        self.services.memory.as_ref()
    }

    pub(crate) fn learning_service(&self) -> &LearningService {
        self.services.learning.as_ref()
    }

    pub(crate) fn extensions_service(&self) -> &ExtensionService {
        self.services.extensions.as_ref()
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

    pub(crate) fn tool_service(&self) -> &ToolService {
        self.services.tool.as_ref()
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
        self.services.service_names()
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

    pub(crate) fn snapshot(&self) -> RuntimeArchitectureSnapshot {
        RuntimeArchitectureSnapshot {
            service_count: self.services.service_names().len(),
            service_names: self
                .services
                .service_names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            dependency_identity: self.composition_id.to_string(),
            topology_identity: self.topology_id.to_string(),
            coordinator_initialized: false,
            business_command_count: 0,
        }
    }

    pub(crate) fn rebuild_with_options(&mut self, mut options: RuntimeOptions) {
        options.retrieval_state = self.options.retrieval_state.clone();
        let services = Arc::new(RuntimeServices::build(
            &self.repos,
            &self.adapters,
            &self.service_ports,
            &options,
            self.skill_attachment_policy_source.clone(),
            self.workspace_root.clone(),
            self.session_tool_budget_limit.clone(),
        ));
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
