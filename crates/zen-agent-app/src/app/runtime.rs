use zen_agent_domain::LlmCompactionPolicy;
use zen_agent_ports::ChatModelPort;

use crate::{
    app::composition::{RuntimeArchitecture, TaskGraphRuntimeStore},
    autonomy::service::AutonomyAppService,
    channel::service::ChannelAppService,
    extensions::service::ExtensionsAppService,
    learning::service::LearningAppService,
    mcp::authorization::McpAuthorizationAppService,
    memory::service::MemoryAppService,
    scheduler::{SchedulerRuntimeConfig, SchedulerTickSummary, SchedulerWorkerKind},
    session::service::{SessionAppService, SessionEventWatchRunner},
    stewardship::service::StewardshipAppService,
    task::service::{BackgroundSchedulerRunner, TaskAppService, TaskEventWatchRunner},
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ExecPolicyFamilySummary {
    pub family: String,
    pub executable: String,
    pub subcommand_prefixes: Vec<Vec<String>>,
    pub denied_flags: Vec<String>,
    pub version_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ExecPolicyInspectionSummary {
    pub enabled: bool,
    pub execpolicy_digest: String,
    pub argument_matching: String,
    pub families: Vec<ExecPolicyFamilySummary>,
    pub diagnostic: Option<String>,
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ZenAgentApp {
    architecture: std::sync::Arc<RuntimeArchitecture>,
}

struct WeakRuntimeAutoResumeHook {
    architecture: std::sync::Weak<RuntimeArchitecture>,
}

#[async_trait::async_trait]
impl crate::app::program_async_manager::ProgramAutoResumeHook for WeakRuntimeAutoResumeHook {
    async fn deliver(
        &self,
        request: crate::app::program_async_manager::ProgramAutoResumeRequest,
    ) -> anyhow::Result<()> {
        let architecture = self
            .architecture
            .upgrade()
            .ok_or_else(|| anyhow::anyhow!("program.wakeup_runtime_unavailable"))?;
        submit_auto_resume_wakeup(architecture, request).await
    }
}

async fn submit_auto_resume_wakeup(
    architecture: std::sync::Arc<RuntimeArchitecture>,
    request: crate::app::program_async_manager::ProgramAutoResumeRequest,
) -> anyhow::Result<()> {
    use crate::app::program_async_manager::render_wakeup_notices_context;
    let session_uuid = uuid::Uuid::parse_str(&request.session_id)?;
    let session_uuid = zen_agent_domain::SessionId(session_uuid);
    let session = architecture
        .feedback_sessions()
        .get_session(&session_uuid)
        .await?
        .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
    anyhow::ensure!(
        session.workspace_id == request.workspace_id,
        "session.scope_mismatch"
    );
    let restriction = architecture
        .feedback_sessions()
        .session_authority_restriction(&session_uuid)
        .await?;
    let ingress = crate::session::api::TrustedIngressContext::program_wakeup(restriction);
    let prompt_text = render_wakeup_notices_context(std::slice::from_ref(&request.notice))
        .ok_or_else(|| anyhow::anyhow!("program.wakeup_summary_unavailable"))?;
    let input = crate::session::api::SubmitPromptInput {
        session_id: request.session_id.clone(),
        turn_id: None,
        prompt_text,
        skill_names: Vec::new(),
    };
    let arch_ref: &RuntimeArchitecture = architecture.as_ref();
    let result = arch_ref
        .submit_prompt_from_ingress(arch_ref, input, ingress)
        .await?;
    tracing::info!(
        session_id = %request.session_id,
        run_id = %request.notice.run_id,
        task_id = %result.task_id,
        "program auto_resume wakeup submitted"
    );
    Ok(())
}

impl ZenAgentApp {
    pub fn subagent_config(&self) -> &zen_agent_core::SubagentProfileConfig {
        &self.architecture().options().subagents
    }

    async fn subagent_parent_scope(
        &self, owner: zen_agent_domain::UserId, session: zen_agent_domain::SessionId,
        task: zen_agent_domain::TaskId,
    ) -> anyhow::Result<zen_agent_ports::DelegationParent> {
        let record = self.architecture().task_store().get_task(&task).await?
            .filter(|record| record.session_id == session)
            .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
        Ok(zen_agent_ports::DelegationParent {
            task_id: task, session_id: session, owner_id: owner.0,
            turn_id: uuid::Uuid::parse_str(&record.turn_id)
                .map_err(|_| anyhow::anyhow!("subagent.not_found_or_forbidden"))?,
        })
    }

    pub async fn list_subagents(
        &self, owner: zen_agent_domain::UserId, session: zen_agent_domain::SessionId,
        task: zen_agent_domain::TaskId,
    ) -> anyhow::Result<zen_agent_ports::SubagentList> {
        let parent = self.subagent_parent_scope(owner, session, task).await?;
        let store = self.architecture().options().subagent_runs.as_ref()
            .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
        store.list_subagents(&parent).await
    }

    pub async fn cancel_subagent(
        &self, owner: zen_agent_domain::UserId, session: zen_agent_domain::SessionId,
        task: zen_agent_domain::TaskId, child: zen_agent_domain::TaskId,
    ) -> anyhow::Result<zen_agent_domain::SubagentState> {
        let parent = self.subagent_parent_scope(owner, session, task).await?;
        let store = self.architecture().options().subagent_runs.as_ref()
            .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
        store.cancel_subagent(&parent, &child, time::OffsetDateTime::now_utc()).await
    }
    pub async fn await_subagent_plan_receipt(
        &self,
        parent: &zen_agent_ports::DelegationParent,
        pending: zen_agent_ports::DelegatedPlanReceipt,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<zen_agent_ports::DelegatedPlanReceipt> {
        crate::task::subagent::coordinator::await_spawn_receipt(
            self.architecture().task_graph_store(), parent, pending, cancellation,
        ).await
    }

    pub async fn review_subagent_plan(
        &self,
        request: zen_agent_ports::ReviewDelegatedPlan,
    ) -> anyhow::Result<crate::DelegatedTaskPlanSnapshot> {
        let store = self.architecture().task_graph_store();
        let plan_id = request.plan_id.clone();
        let before = store.get_delegated_task_plan(&plan_id).await?
            .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
        if before.scope.preset == zen_agent_domain::SubagentPreset::WebResearch {
            anyhow::ensure!(self.subagent_config().enabled && self.subagent_config().research_enabled,
                "subagent.not_found_or_forbidden");
        }
        store.review_delegated_plan_atomically(request).await?;
        let plan = store.get_delegated_task_plan(&plan_id).await?
            .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
        Ok(crate::task::graph_service::delegated_plan_snapshot(&plan))
    }

    pub async fn execute_delegated_child(
        &self,
        store: &dyn zen_agent_ports::SubagentRunStorePort,
        lease: zen_agent_ports::ChildLease,
        config: &zen_agent_core::SubagentProfileConfig,
        stopping: tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<zen_agent_domain::SubagentState> {
        use crate::session::cancellation::TurnKey;
        use time::OffsetDateTime;
        use zen_agent_ports::ChildTerminal;

        let architecture = self.architecture();
        let turn = architecture.turn_cancellations.register(TurnKey {
            session_id: lease.session_id.0.to_string(), turn_id: lease.turn_id.to_string(),
        }, lease.child_id.0.to_string())?;
        let execution = async {
            let sessions = architecture.feedback_sessions();
            let task = architecture.task_store().get_task(&lease.child_id).await?
                .ok_or_else(|| anyhow::anyhow!("subagent.task_not_found"))?;
            let session = sessions.get_session(&lease.session_id).await?
                .ok_or_else(|| anyhow::anyhow!("subagent.session_not_found"))?;
            anyhow::ensure!(task.session_id == lease.session_id && task.turn_id == lease.turn_id.to_string()
                && session.owner_id.0 == lease.owner_id && task.workspace_id == session.workspace_id,
                "subagent.scope_mismatch");
            let actor = sessions.restore_execution_actor(&task.task_id).await?;
            turn.bind_delegated_actor(&session, actor)?;
            if let (Some(workspace), Some(actor)) = (&architecture.options().session_workspace, turn.actor()) {
                let parent = architecture.task_store().get_task(&lease.parent_id).await?
                    .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
                workspace.prepare_delegated_session(actor, &parent.session_id, &session).await?;
            }
            let route: serde_json::Value = serde_json::from_str(&lease.model_route_json)?;
            let run = crate::app::services::model_turn_loop::ModelTurnLoopService::execute_delegated_child(
                architecture, store, &lease, &turn, &session, &task,
            );
            match route.get("delegated_scope") {
                Some(scope) => zen_agent_ports::with_model_route_scope(
                    serde_json::from_value(scope.clone())?, run,
                ).await,
                None => run.await,
            }
        };
        let renew_until_stopped = async {
            let mut renewal = tokio::time::interval(std::time::Duration::from_secs(config.lease_renew_secs));
            renewal.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                renewal.tick().await;
                if !store.renew_child(&lease, OffsetDateTime::now_utc(), config.lease_secs.try_into()?).await? {
                    return Ok(ChildTerminal::Canceled);
                }
            }
        };
        let wall_clock = std::time::Duration::from_micros(
            (lease.deadline_us - (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1000) as i64)
                .max(0) as u64,
        );
        let outcome = tokio::select! {
            biased;
            _ = stopping.cancelled() => Ok(ChildTerminal::Canceled),
            _ = tokio::time::sleep(wall_clock) => Ok(ChildTerminal::Canceled),
            result = renew_until_stopped => result,
            result = execution => result,
        };
        architecture.turn_cancellations.abandon(&turn);
        if let (Some(workspace), Some(actor)) = (&architecture.options().session_workspace, turn.actor()) {
            if let Err(error) = workspace.stop_session_container(actor, &lease.session_id).await {
                tracing::warn!(child_id = %lease.child_id.0, %error, "delegated container stop pending");
            }
        }
        let terminal = outcome.unwrap_or_else(|error| {
            tracing::debug!(child_id = %lease.child_id.0, reason = %error, "delegated child failed");
            ChildTerminal::Failed
        });
        if matches!(terminal, ChildTerminal::Canceled) {
            store
                .reconcile_children(
                    OffsetDateTime::now_utc(),
                    !stopping.is_cancelled(),
                    config.enabled && config.research_enabled,
                    false,
                )
                .await?;
        }
        store.finish_child(&lease, terminal, OffsetDateTime::now_utc()).await
    }

    pub async fn execution_todo(
        &self,
        session: &zen_agent_domain::SessionId,
        owner: zen_agent_domain::UserId,
    ) -> anyhow::Result<Option<zen_agent_domain::ExecutionTodo>> {
        self.architecture.execution_todo(session, owner).await
    }

    pub async fn pending_turn_interaction(&self, session: &zen_agent_domain::SessionId, owner: zen_agent_domain::UserId) -> anyhow::Result<Option<zen_agent_domain::TurnInteraction>> {
        self.architecture.pending_turn_interaction(session, owner).await
    }

    pub async fn resolve_turn_interaction(&self, session: &zen_agent_domain::SessionId, owner: zen_agent_domain::UserId, id: &zen_agent_domain::InteractionId, revision: u64, decision: zen_agent_domain::InteractionDecision) -> anyhow::Result<()> {
        self.architecture.resolve_turn_interaction(session, owner, id, revision, decision).await
    }

    pub async fn resume_one_turn_interaction(&self) -> anyhow::Result<bool> {
        self.architecture.resume_one_turn_interaction().await
    }

    pub async fn resume_turn_interaction(
        &self,
        session: &zen_agent_domain::SessionId,
        id: &zen_agent_domain::InteractionId,
    ) -> anyhow::Result<bool> {
        self.architecture.resume_turn_interaction(session, id).await
    }
    pub fn team_policy_summary(&self) -> Option<zen_agent_domain::TeamPolicySummary> {
        self.architecture.team_policy_summary()
    }
    pub async fn maintain_approval_cards(&self, now: time::OffsetDateTime) -> anyhow::Result<()> {
        if let Some(cards) = &self.architecture.options().approval_cards {
            cards.maintain(now).await?;
        }
        Ok(())
    }
    pub async fn close_mcp_process_sessions(&self) -> anyhow::Result<()> {
        if let Some(bridge) = &self.architecture.options().sandbox_process_bridge {
            bridge.shutdown_mcp_sessions().await?;
        }
        Ok(())
    }
    pub(crate) fn from_architecture(architecture: RuntimeArchitecture) -> Self {
        let architecture = std::sync::Arc::new(architecture);
        if let Some(manager) = architecture.program_async_manager() {
            manager.set_auto_resume_hook_if_absent(std::sync::Arc::new(
                WeakRuntimeAutoResumeHook {
                    architecture: std::sync::Arc::downgrade(&architecture),
                },
            ));
        }
        Self { architecture }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_program_auto_resume_hook_for_test(
        &self,
        hook: std::sync::Arc<
            dyn Fn(crate::ProgramAutoResumeRequest) -> anyhow::Result<()> + Send + Sync,
        >,
    ) {
        if let Some(manager) = self.architecture.program_async_manager() {
            manager.set_auto_resume_hook(std::sync::Arc::new(
                crate::app::program_async_manager::ClosureProgramAutoResumeHook::new(hook),
            ));
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn drain_program_wakeups_for_test(
        &self,
        session_id: &str,
    ) -> anyhow::Result<Vec<crate::AsyncWakeupNotice>> {
        let session_uuid = uuid::Uuid::parse_str(session_id)?;
        let session = self
            .architecture
            .feedback_sessions()
            .get_session(&zen_agent_domain::SessionId(session_uuid))
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        let manager = self
            .architecture
            .program_async_manager()
            .ok_or_else(|| anyhow::anyhow!("program.async_manager_unavailable"))?;
        Ok(manager.drain_pending_wakeups(&session.workspace_id, session_id))
    }

    /// Whether this process may host background `native.shell.run` handles.
    ///
    /// `zen-team` stays synchronous, and only the native local backends can
    /// supervise detached shell process trees.
    pub async fn supports_shell_async(&self) -> bool {
        let options = self.architecture().options();
        if options.team_enforced || options.team_feishu.is_some() {
            return false;
        }
        let Some(bridge) = options.sandbox_process_bridge.as_ref() else {
            return false;
        };
        matches!(
            bridge.backend_health().await,
            zen_agent_domain::BackendHealth::Ready(attestation)
                if matches!(
                    attestation.backend(),
                    zen_agent_domain::BackendKind::LinuxNative
                        | zen_agent_domain::BackendKind::WindowsNative
                )
        )
    }

    /// Whether this personal process may execute stdio MCP write tools.
    ///
    /// Team editions stay read-only, and stdio write tools require a healthy
    /// Docker sandbox backend.
    pub async fn supports_mcp_write(&self) -> bool {
        let options = self.architecture().options();
        if options.team_enforced || options.team_feishu.is_some() {
            return false;
        }
        let Some(bridge) = options.sandbox_process_bridge.as_ref() else {
            return false;
        };
        matches!(
            bridge.backend_health().await,
            zen_agent_domain::BackendHealth::Ready(attestation)
                if attestation.backend() == zen_agent_domain::BackendKind::Docker
        )
    }

    /// Whether this personal process can execute remote HTTP/SSE MCP write tools
    /// (independent of Docker availability).
    pub fn supports_mcp_remote_write(&self) -> bool {
        let options = self.architecture().options();
        !(options.team_enforced || options.team_feishu.is_some()) && options.mcp_client.is_some()
    }

    /// Whether this personal process exposes controlled Workbench MCP check/revoke operations.
    pub fn supports_mcp_controls(&self) -> bool {
        let options = self.architecture().options();
        !(options.team_enforced || options.team_feishu.is_some())
    }

    fn ensure_shell_async_edition_allowed(&self) -> anyhow::Result<()> {
        let options = self.architecture().options();
        anyhow::ensure!(
            !(options.team_enforced || options.team_feishu.is_some()),
            "shell.team_edition_denied"
        );
        Ok(())
    }

    async fn shell_async_session_scope(
        &self,
        session_id: &str,
    ) -> anyhow::Result<(String, String)> {
        self.ensure_shell_async_edition_allowed()?;
        let uuid = uuid::Uuid::parse_str(session_id)
            .map_err(|_| anyhow::anyhow!("session.not_found"))?;
        let normalized = uuid.to_string();
        let session = self
            .architecture()
            .feedback_sessions()
            .get_session(&zen_agent_domain::SessionId(uuid))
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        Ok((session.workspace_id, normalized))
    }

    /// Lists live and recently completed background shell handles owned by one session.
    pub async fn list_session_shell_runs(
        &self,
        session_id: &str,
    ) -> anyhow::Result<Vec<crate::app::shell_async_manager::ShellHandleSummary>> {
        let (workspace_id, normalized) = self.shell_async_session_scope(session_id).await?;
        Ok(self
            .architecture()
            .shell_async_manager()
            .list_session_handles(&workspace_id, &normalized))
    }

    /// Gracefully cancels one background shell handle owned by the session.
    pub async fn cancel_session_shell_run(
        &self,
        session_id: &str,
        handle_id: &str,
        wait_secs: u64,
    ) -> anyhow::Result<crate::app::shell_async_manager::ShellCancelOutcome> {
        self.ensure_shell_async_edition_allowed()?;
        anyhow::ensure!(
            crate::app::shell_async_manager::ShellAsyncRunManager::is_valid_handle_id(handle_id),
            "shell.input_invalid"
        );
        anyhow::ensure!(
            wait_secs <= zen_agent_domain::MAX_SHELL_CANCEL_WAIT_SECS,
            "shell.input_invalid"
        );
        let (workspace_id, normalized) = self.shell_async_session_scope(session_id).await?;
        self.architecture()
            .shell_async_manager()
            .cancel_handle(&workspace_id, &normalized, handle_id, wait_secs)
            .await
    }

    /// Cancels and drains every live background shell handle (service shutdown).
    pub async fn shutdown_shell_async_runs(&self) -> anyhow::Result<()> {
        self.architecture().shell_async_manager().shutdown().await
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn drain_shell_wakeups_for_test(
        &self,
        session_id: &str,
    ) -> anyhow::Result<Vec<crate::app::shell_async_manager::ShellWakeupNotice>> {
        let session_uuid = uuid::Uuid::parse_str(session_id)?;
        let session = self
            .architecture
            .feedback_sessions()
            .get_session(&zen_agent_domain::SessionId(session_uuid))
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        Ok(self
            .architecture
            .shell_async_manager()
            .drain_pending_wakeups(&session.workspace_id, &session_uuid.to_string()))
    }

    /// Registers one background shell handle owned by `session_id` without
    /// spawning a real child process.
    ///
    /// `terminal = Some(..)` publishes a completed tombstone immediately;
    /// `terminal = None` keeps the handle live until its cancel token fires,
    /// then publishes an `"interrupted"` terminal projection with an
    /// `artifact_<handle_id>` artifact id.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn register_shell_handle_for_test(
        &self,
        session_id: &str,
        handle_id: &str,
        command_preview: &str,
        cwd_relative: &str,
        progress_tail: Vec<crate::ShellProgressLine>,
        terminal: Option<crate::ShellRunTerminal>,
    ) -> anyhow::Result<()> {
        let session_uuid = uuid::Uuid::parse_str(session_id)?;
        let normalized = session_uuid.to_string();
        let session = self
            .architecture
            .feedback_sessions()
            .get_session(&zen_agent_domain::SessionId(session_uuid))
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        let manager = self.architecture.shell_async_manager();
        let reservation = manager.try_reserve_slot(&session.workspace_id, &normalized)?;
        let runtime = manager.register_handle(
            reservation,
            crate::app::shell_async_manager::ShellRunSpec {
                workspace_id: session.workspace_id.clone(),
                session_id: normalized,
                handle_id: handle_id.to_owned(),
                command_preview: command_preview.to_owned(),
                cwd_relative: cwd_relative.to_owned(),
                started_at: std::time::Instant::now(),
                timeout: None,
            },
        )?;
        for line in progress_tail {
            runtime.record_progress(&line.stream, line.elapsed_ms, &line.line);
        }
        match terminal {
            Some(terminal) => runtime.complete(terminal),
            None => {
                tokio::spawn(async move {
                    let _abandon_guard = runtime.abandon_guard();
                    runtime.cancel_token().cancelled().await;
                    let handle_id = runtime.handle_id().to_owned();
                    runtime.complete(crate::app::shell_async_manager::ShellRunTerminal {
                        status: "interrupted".to_owned(),
                        exit_code: None,
                        elapsed_ms: 1,
                        stdout: String::new(),
                        stderr: String::new(),
                        artifact_id: Some(format!("artifact_{handle_id}")),
                        output_artifacts: None,
                        output_artifacts_unavailable: false,
                        execpolicy_family: None,
                        error: None,
                    });
                });
            }
        }
        Ok(())
    }

    pub(crate) fn architecture(&self) -> &RuntimeArchitecture {
        self.architecture.as_ref()
    }

    pub(crate) fn architecture_mut(&mut self) -> &mut RuntimeArchitecture {
        std::sync::Arc::make_mut(&mut self.architecture)
    }

    pub fn tool_execution_gate(
        &self,
    ) -> Option<std::sync::Arc<zen_agent_adapters::mobile_access::execution::ToolExecutionGate>>
    {
        self.architecture
            .options()
            .result_admission
            .as_ref()
            .map(|c| c.execution_gate.clone())
    }

    pub fn readonly_tools(&self) -> crate::mobile_access::dispatch::ReadonlyDispatcher {
        self.architecture.readonly_tools()
    }

    /// Enables or disables read-only Plan Mode for a specific session.
    pub async fn set_session_plan_mode(&self, session_id: &zen_agent_domain::SessionId, enabled: bool) -> anyhow::Result<()> {
        self.architecture.set_plan_mode(session_id, enabled).await
    }

    /// Returns whether read-only Plan Mode is currently active for a session.
    pub async fn is_session_plan_mode(&self, session_id: &zen_agent_domain::SessionId) -> anyhow::Result<bool> {
        self.architecture.plan_mode(session_id).await
    }

    pub fn plan_mode_registry(&self) -> std::sync::Arc<crate::app::tool_hooks::PlanModeRegistry> {
        self.architecture.options().plan_mode.clone()
    }

    pub fn session(&self) -> SessionAppService<'_, dyn ChatModelPort + '_> {
        SessionAppService::new(
            self.architecture(),
            self.architecture().session_service(),
            self.architecture(),
            self.architecture.skill_attachment_policy_source(),
            self.architecture.chat_model(),
        )
    }

    pub async fn admit_workbench_prompt_from_ingress(
        &self,
        input: crate::session::api::SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> anyhow::Result<crate::session::api::AdmittedPromptSubmission> {
        self.architecture()
            .admit_workbench_prompt_from_ingress(input, ingress)
            .await
    }

    pub async fn execute_admitted_workbench_prompt(
        &self,
        admitted: crate::session::api::AdmittedPromptSubmission,
    ) -> anyhow::Result<crate::session::api::SubmitPromptResult> {
        self.architecture()
            .execute_admitted_workbench_prompt(admitted)
            .await
    }

    pub fn active_turn_session_ids(&self) -> Vec<String> {
        self.architecture().active_turn_session_ids()
    }

    pub fn session_event_watch_runner(&self) -> SessionEventWatchRunner {
        self.architecture().session_event_watch_runner()
    }

    pub fn session_skill_maintenance_runner(&self) -> crate::SessionSkillMaintenanceRunner {
        self.architecture().session_skill_maintenance_runner()
    }

    pub fn session_skill_metrics_inspector(&self) -> crate::SessionSkillMetricsInspector {
        self.architecture().session_skill_metrics_inspector()
    }

    pub fn task_event_watch_runner(&self) -> TaskEventWatchRunner {
        self.architecture().task_event_watch_runner()
    }

    pub fn background_scheduler_runner(&self) -> BackgroundSchedulerRunner {
        self.architecture().background_scheduler_runner()
    }

    pub async fn run_scheduler_worker_once(
        &self,
        kind: SchedulerWorkerKind,
        runtime: &SchedulerRuntimeConfig,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<SchedulerTickSummary> {
        runtime.validate()?;
        if !runtime.enabled {
            return Ok(SchedulerTickSummary::default());
        }
        match kind {
            SchedulerWorkerKind::Maintenance => {
                self.run_maintenance_worker(runtime, now, None).await
            }
            SchedulerWorkerKind::BackgroundJob => {
                self.architecture()
                    .task_service()
                    .run_configured_background_jobs_once(
                        &format!("{}:background-job", runtime.holder_id),
                        &runtime.background_jobs,
                        &runtime.retry,
                        now,
                    )
                    .await
            }
            SchedulerWorkerKind::StewardshipTrigger => {
                if !runtime.stewardship_enabled || !runtime.stewardship_triggers.enabled {
                    return Ok(SchedulerTickSummary::default());
                }
                let tick = self
                    .architecture()
                    .stewardship_service()
                    .evaluate_follow_up_triggers(now, runtime.stewardship_triggers.batch_limit)
                    .await?;
                Ok(SchedulerTickSummary {
                    inspected_count: tick.fired_trigger_count + tick.skipped_trigger_count,
                    reserved_count: tick.ready_follow_up_count,
                    executed_count: tick.fired_trigger_count,
                    failed_count: tick.degraded_trigger_count,
                    ..Default::default()
                })
            }
            SchedulerWorkerKind::ScheduledAutomation => {
                if !runtime.stewardship_enabled || !runtime.scheduled_automations.enabled {
                    return Ok(SchedulerTickSummary::default());
                }
                let tick = self
                    .architecture()
                    .stewardship_service()
                    .execute_configured_scheduled_automation_runs(
                        self.architecture(),
                        None,
                        format!("{}:scheduled-automation", runtime.holder_id),
                        now,
                        runtime.scheduled_automations.clone(),
                        runtime.retry.clone(),
                    )
                    .await?;
                Ok(SchedulerTickSummary {
                    claimed_count: tick.claimed_count,
                    executed_count: tick.observed_count
                        + tick.draft_created_count
                        + tick.approval_created_count
                        + tick.delivery_queued_count
                        + tick.tool_executed_count
                        + tick.blocked_count
                        + tick.degraded_count,
                    failed_count: tick.dead_lettered_count + tick.recovery_required_count,
                    retry_scheduled_count: tick.retry_scheduled_count,
                    dead_lettered_count: tick.dead_lettered_count,
                    recovery_required_count: tick.recovery_required_count,
                    stale_fence_count: tick.stale_fence_count,
                    inspected_count: tick.inspected_count,
                    ..Default::default()
                })
            }
        }
    }

    pub fn task(&self) -> TaskAppService<'_, dyn TaskGraphRuntimeStore + '_> {
        TaskAppService::new(
            self.architecture(),
            self.architecture().task_service(),
            self.architecture().tool_service(),
            self.architecture().task_graph_store(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn memory(&self) -> MemoryAppService<'_> {
        MemoryAppService::new(self.architecture().memory_service())
    }

    pub fn learning(&self) -> LearningAppService<'_> {
        LearningAppService::new(self.architecture().learning_service())
    }

    pub fn channel(&self) -> ChannelAppService<'_> {
        ChannelAppService::new(
            self.architecture().channel_service(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn stewardship(&self) -> StewardshipAppService<'_> {
        StewardshipAppService::new(
            self.architecture().stewardship_service(),
            self.architecture(),
            self.architecture(),
            self.architecture(),
        )
    }

    pub fn autonomy(&self) -> AutonomyAppService<'_> {
        AutonomyAppService::new(self.architecture().autonomy_service())
    }

    pub fn extensions(&self) -> ExtensionsAppService<'_> {
        ExtensionsAppService::new(
            self.architecture().extensions_service(),
            self.architecture(),
        )
    }

    pub fn mcp_authorization(&self) -> McpAuthorizationAppService<'_> {
        McpAuthorizationAppService::new(self.architecture())
    }

    pub fn diagnostics(&self) -> DiagnosticsAppService<'_> {
        DiagnosticsAppService {
            runtime: self.architecture(),
        }
    }

    pub async fn list_knowledge_backends_for_operator(
        &self,
    ) -> Result<crate::KnowledgeListSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .list_for_operator()
            .await
    }

    pub async fn inspect_knowledge_backend_for_operator(
        &self,
        backend_id: impl Into<String>,
    ) -> Result<crate::KnowledgeBackendOperatorSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .inspect_for_operator(backend_id.into())
            .await
    }

    pub async fn check_knowledge_backend_for_operator(
        &self,
        backend_id: impl Into<String>,
    ) -> Result<crate::KnowledgeCheckSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .check_for_operator(backend_id.into())
            .await
    }

    pub async fn search_knowledge_for_operator(
        &self,
        request: crate::KnowledgeOperatorSearchRequest,
    ) -> Result<crate::KnowledgeSearchResponse, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .search_for_operator(request)
            .await
    }

    pub async fn knowledge_readiness_for_operator(
        &self,
        now: time::OffsetDateTime,
    ) -> Result<crate::KnowledgeReadinessSnapshot, crate::KnowledgeServiceError> {
        self.architecture()
            .knowledge_service()
            .readiness_for_operator(now)
            .await
    }

    pub fn runtime_options_for_test(&self) -> crate::RuntimeOptionsSnapshot {
        self.architecture().options().snapshot()
    }

    pub(crate) fn maintenance_available(&self) -> bool {
        self.architecture().options().maintenance.is_some()
    }

    pub(crate) async fn run_maintenance_worker(
        &self,
        runtime: &SchedulerRuntimeConfig,
        now: time::OffsetDateTime,
        stop: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> anyhow::Result<SchedulerTickSummary> {
        runtime.validate()?;
        if !runtime.enabled || !runtime.maintenance.enabled {
            return Ok(SchedulerTickSummary::default());
        }
        let service = self
            .architecture()
            .options()
            .maintenance
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("maintenance.backend_unavailable"))?;
        service.run_once(runtime, now, stop).await
    }

    pub async fn resolve_frontier_runtime_policy_for_workspace(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<zen_agent_domain::ResolvedFrontierRuntimePolicy> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        crate::app::frontier_rollout::resolve_frontier_runtime_policy(
            self.architecture().options(),
            self.architecture().frontier_runtime_policy_store(),
            workspace_id,
        )
        .await
    }

    pub async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::FrontierRuntimePolicyOverride,
        rollback_owner_note: String,
    ) -> anyhow::Result<zen_agent_ports::WorkspaceFrontierRuntimePolicyOverrideRecord> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        anyhow::ensure!(
            !rollback_owner_note.trim().is_empty(),
            "rollback owner note must not be empty"
        );
        self.architecture()
            .frontier_runtime_policy_store()
            .upsert_workspace_frontier_runtime_policy_override(
                workspace_id,
                override_policy,
                rollback_owner_note,
                time::OffsetDateTime::now_utc(),
            )
            .await
    }

    pub async fn get_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::WorkspaceFrontierRuntimePolicyEnvelope>> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        self.architecture()
            .frontier_runtime_policy_store()
            .get_workspace_frontier_runtime_policy_override(workspace_id)
            .await
    }

    pub async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !workspace_id.trim().is_empty(),
            "workspace id must not be empty"
        );
        self.architecture()
            .frontier_runtime_policy_store()
            .clear_workspace_frontier_runtime_policy_override(workspace_id)
            .await
    }

    pub fn assess_frontier_development_promotion(
        &self,
        input: zen_agent_domain::FrontierDevelopmentPromotionInput,
    ) -> zen_agent_domain::FrontierDevelopmentPromotionVerdict {
        input.assess()
    }

    pub fn runtime_service_names_for_test(&self) -> Vec<&'static str> {
        self.architecture().service_names()
    }

    pub fn runtime_architecture_snapshot_for_test(&self) -> crate::RuntimeArchitectureSnapshot {
        self.architecture().snapshot()
    }

    pub async fn get_session_skill_usage_for_test(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.architecture()
            .extensions_service()
            .get_session_skill_usage(request)
            .await
    }
    pub async fn prepare_skill_use_for_test(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        self.architecture().prepare_skill_use(request).await
    }
    pub async fn confirm_skill_use_for_test(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        self.architecture().confirm_skill_use(request).await
    }
    pub async fn preview_skill_for_session_for_test(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        self.architecture().preview_skill_for_session(request).await
    }

    pub async fn resolve_skill_attachment_proposal_for_test(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        self.architecture()
            .resolve_skill_attachment_proposal(request)
            .await
    }

    pub async fn attach_session_skill_direct_for_test(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        self.architecture()
            .attach_session_skill_direct(request)
            .await
    }

    pub async fn detach_session_skill_for_test(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        self.architecture().detach_session_skill(request).await
    }

    pub async fn get_session_skill_state_for_test(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> Result<crate::SessionSkillStateSnapshot, crate::SessionSkillAttachmentServiceError> {
        self.architecture()
            .extensions_service()
            .get_session_skill_state(request)
            .await
    }

    pub async fn recommend_skills_for_session_for_test(
        &self,
        session_id: String,
        query_text: String,
        limit: u32,
    ) -> anyhow::Result<crate::SkillRecommendationSnapshot> {
        self.architecture()
            .recommend_skills_for_session_for_test(crate::SessionSkillRecommendationRequest {
                session_id: zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_id)?),
                query_text,
                limit,
            })
            .await
    }

    pub async fn session_skill_state_for_test(
        &self,
        session_id: String,
    ) -> anyhow::Result<Option<zen_agent_domain::SessionSkillState>> {
        let session_id = zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_id)?);
        self.architecture()
            .session_skill_state_for_test(session_id)
            .await
    }

    pub fn with_llm_compaction_policy_for_test(mut self, policy: LlmCompactionPolicy) -> Self {
        self.architecture_mut()
            .update_options(|options| options.llm_compaction_policy = policy);
        self
    }

    pub async fn upsert_context_guard_state_for_test(
        &self,
        state: zen_agent_domain::ContextGuardState,
    ) -> anyhow::Result<zen_agent_domain::ContextGuardState> {
        self.architecture()
            .context_guard_store()
            .upsert_context_guard_state(state)
            .await
    }

    pub async fn get_context_guard_state_for_test(
        &self,
        session_id: zen_agent_domain::SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::ContextGuardState>> {
        self.architecture()
            .context_guard_store()
            .get_context_guard_state(&session_id)
            .await
    }

    pub async fn upsert_workspace_reduction_policy_override_for_test(
        &self,
        workspace_id: String,
        override_policy: zen_agent_domain::ContextReductionPolicyOverride,
    ) -> anyhow::Result<()> {
        self.architecture()
            .workspace_reduction_policy_store()
            .upsert_workspace_reduction_policy_override(
                workspace_id,
                override_policy,
                "test".to_owned(),
                time::OffsetDateTime::now_utc(),
            )
            .await?;
        Ok(())
    }

    pub async fn get_workspace_reduction_policy_override_for_test(
        &self,
        workspace_id: &str,
    ) -> anyhow::Result<Option<zen_agent_ports::WorkspaceReductionPolicyOverrideRecord>> {
        self.architecture()
            .workspace_reduction_policy_store()
            .get_workspace_reduction_policy_override(workspace_id)
            .await
    }

    pub async fn append_reduction_metric_sample_for_test(
        &self,
        sample: zen_agent_domain::ReductionInvocationMetricSample,
    ) -> anyhow::Result<()> {
        self.architecture()
            .reduction_metrics_store()
            .append_reduction_invocation_metric_sample(sample)
            .await
    }

    pub async fn list_session_workspace_files(
        &self,
        input: crate::app::workspace_readonly_browser::ListWorkspaceFilesInput,
    ) -> Result<
        crate::app::workspace_readonly_browser::WorkspaceFileList,
        crate::app::workspace_readonly_browser::WorkspaceBrowserError,
    > {
        use crate::app::workspace_readonly_browser::{
            list_workspace_files, WorkspaceBrowserError,
        };
        if self.architecture().options().team_enforced {
            return Err(WorkspaceBrowserError::Forbidden);
        }
        let session = self
            .session()
            .get_session(input.session_id)
            .await
            .map_err(|_| WorkspaceBrowserError::Unavailable)?
            .ok_or(WorkspaceBrowserError::NotFound)?;
        let authorization_root = session.authorization_root;
        let path = input.path;
        let depth = input.depth;
        let limit = input.limit;
        tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&authorization_root)
                .map_err(|_| WorkspaceBrowserError::NotFound)?;
            list_workspace_files(&root, &path, depth, limit)
        })
        .await
        .map_err(|_| WorkspaceBrowserError::Unavailable)?
    }

    pub async fn read_session_workspace_file(
        &self,
        input: crate::app::workspace_readonly_browser::ReadWorkspaceFileInput,
    ) -> Result<
        crate::app::workspace_readonly_browser::WorkspaceFileSlice,
        crate::app::workspace_readonly_browser::WorkspaceBrowserError,
    > {
        use crate::app::workspace_readonly_browser::{
            read_workspace_file_slice, WorkspaceBrowserError,
        };
        if self.architecture().options().team_enforced {
            return Err(WorkspaceBrowserError::Forbidden);
        }
        let session = self
            .session()
            .get_session(input.session_id)
            .await
            .map_err(|_| WorkspaceBrowserError::Unavailable)?
            .ok_or(WorkspaceBrowserError::NotFound)?;
        let authorization_root = session.authorization_root;
        let path = input.path;
        let offset_bytes = input.offset_bytes;
        let limit_bytes = input.limit_bytes;
        tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&authorization_root)
                .map_err(|_| WorkspaceBrowserError::NotFound)?;
            read_workspace_file_slice(&root, &path, offset_bytes, limit_bytes)
        })
        .await
        .map_err(|_| WorkspaceBrowserError::Unavailable)?
    }

    pub async fn search_session_workspace_files(
        &self,
        input: crate::app::workspace_readonly_browser::SearchWorkspaceFilesInput,
    ) -> Result<
        crate::app::workspace_readonly_browser::WorkspaceFileSearchResult,
        crate::app::workspace_readonly_browser::WorkspaceBrowserError,
    > {
        use crate::app::workspace_readonly_browser::{
            search_workspace_files, WorkspaceBrowserError,
        };
        if self.architecture().options().team_enforced {
            return Err(WorkspaceBrowserError::Forbidden);
        }
        let session = self
            .session()
            .get_session(input.session_id)
            .await
            .map_err(|_| WorkspaceBrowserError::Unavailable)?
            .ok_or(WorkspaceBrowserError::NotFound)?;
        let authorization_root = session.authorization_root;
        let query = input.query;
        let path = input.path;
        let case_sensitive = input.case_sensitive;
        let limit = input.limit;
        tokio::task::spawn_blocking(move || {
            let root = std::fs::canonicalize(&authorization_root)
                .map_err(|_| WorkspaceBrowserError::NotFound)?;
            search_workspace_files(&root, &query, &path, case_sensitive, limit)
        })
        .await
        .map_err(|_| WorkspaceBrowserError::Unavailable)?
    }

    fn workbench_memory_workspace(&self, requested: Option<&str>) -> anyhow::Result<String> {
        anyhow::ensure!(
            !self.architecture().options().team_enforced,
            "memory.team_edition_denied"
        );
        let bootstrap = crate::build_bootstrap_workspace().0;
        match requested {
            None => Ok(bootstrap),
            Some(workspace_id) if workspace_id == bootstrap => Ok(bootstrap),
            Some(_) => anyhow::bail!("memory.workspace_invalid"),
        }
    }

    pub async fn list_workbench_memories(
        &self,
        mut input: crate::memory::snapshot::ListWorkbenchMemoriesInput,
    ) -> anyhow::Result<crate::memory::snapshot::WorkbenchMemoryList> {
        let workspace = self.workbench_memory_workspace(input.workspace_id.as_deref())?;
        input.workspace_id = Some(workspace);
        self.memory().list_memories_for_workbench(input).await
    }

    pub async fn remember_workbench_memory(
        &self,
        mut input: crate::memory::snapshot::RememberWorkbenchMemoryInput,
    ) -> anyhow::Result<crate::memory::snapshot::WorkbenchMemorySnapshot> {
        let workspace = self.workbench_memory_workspace(input.workspace_id.as_deref())?;
        if input.scope == "USER" {
            input.workspace_id = None;
        } else {
            input.workspace_id = Some(workspace);
        }
        self.memory().remember_memory_with_metadata(input).await
    }

    pub async fn recall_workbench_memory(
        &self,
        mut input: crate::MemoryOnDemandRecallInput,
    ) -> anyhow::Result<crate::MemoryOnDemandRecallProjection> {
        let workspace = self.workbench_memory_workspace(Some(&input.workspace_id))?;
        if let Some(external_scope) = input.external_scope.as_deref() {
            zen_agent_domain::validate_external_scope(external_scope)?;
        }
        if let Some(session_id) = input.session_id.as_deref() {
            let session = self
                .session()
                .get_session(session_id.to_owned())
                .await
                .map_err(|_| anyhow::anyhow!("memory.session_id_invalid"))?
                .ok_or_else(|| anyhow::anyhow!("memory.session_not_found"))?;
            anyhow::ensure!(
                session.workspace_id == workspace,
                "memory.session_not_found"
            );
        }
        input.workspace_id = workspace;
        self.memory().recall_memory_on_demand(input).await
    }

    pub async fn delete_workbench_memory(&self, memory_id: String) -> anyhow::Result<bool> {
        let workspace = self.workbench_memory_workspace(None)?;
        self.memory()
            .delete_memory_for_workspace(&workspace, &memory_id)
            .await
    }

    pub async fn get_readiness(
        &self,
        request: crate::ReadinessRequest,
    ) -> anyhow::Result<crate::ReadinessSnapshot> {
        self.architecture().get_readiness(request).await
    }

    pub async fn list_registered_programs(
        &self,
    ) -> anyhow::Result<zen_agent_domain::ProgramRegistrySnapshot> {
        anyhow::ensure!(
            !self.architecture().options().team_enforced,
            "program.team_edition_denied"
        );
        if let Some(registry) = self.architecture().options().program_registry.as_ref() {
            return registry.snapshot().await;
        }
        Ok(zen_agent_domain::ProgramRegistrySnapshot {
            registry_digest: zen_agent_domain::SecurityDigest::parse(
                "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            )
            .expect("empty sha256"),
            programs: Default::default(),
            diagnostics: Vec::new(),
        })
    }

    pub async fn list_program_runs(
        &self,
        filter: zen_agent_ports::ProgramRunListFilter,
    ) -> anyhow::Result<Vec<zen_agent_domain::ProgramRunRecord>> {
        anyhow::ensure!(
            !self.architecture().options().team_enforced,
            "program.team_edition_denied"
        );
        let Some(store) = self.architecture().options().program_run_store.as_ref() else {
            return Ok(Vec::new());
        };
        store.list_runs(filter).await
    }

    /// Exports the read-only `zen.ops.metrics/v1` unit-economics report.
    pub async fn export_ops_metrics(
        &self,
        filter: zen_agent_domain::OpsMetricsFilter,
    ) -> anyhow::Result<zen_agent_domain::OpsMetricsReport> {
        self.architecture()
            .ops_metrics_service()
            .export_ops_metrics(filter)
            .await
    }

    pub async fn read_session_output_artifact_slice(
        &self,
        session_id: String,
        artifact_id: String,
        stream: zen_agent_domain::ProgramOutputStream,
        offset_bytes: u64,
        limit_bytes: u64,
        grep_pattern: Option<String>,
    ) -> anyhow::Result<zen_agent_domain::ProgramOutputSlice> {
        anyhow::ensure!(
            !self.architecture().options().team_enforced,
            "program.team_edition_denied"
        );
        let Some(suffix) = artifact_id
            .strip_prefix("run_")
            .or_else(|| artifact_id.strip_prefix("shell_"))
        else {
            anyhow::bail!("program.output_invalid_request");
        };
        anyhow::ensure!(
            !suffix.is_empty()
                && suffix.len() <= 96
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "program.output_invalid_request"
        );
        if let Some(pattern) = grep_pattern.as_deref() {
            anyhow::ensure!(
                !pattern.is_empty()
                    && pattern.len()
                        <= zen_agent_domain::MAX_PROGRAM_OUTPUT_GREP_PATTERN_BYTES,
                "program.output_invalid_request"
            );
        }
        let uuid = uuid::Uuid::parse_str(&session_id)
            .map_err(|_| anyhow::anyhow!("session.not_found"))?;
        let session_id = zen_agent_domain::SessionId(uuid);
        let session = self
            .architecture()
            .feedback_sessions()
            .get_session(&session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        let artifacts = self
            .architecture()
            .options()
            .program_output_artifacts
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("program.output_unavailable"))?;
        let limit_bytes = limit_bytes.clamp(1, 32 * 1024);
        artifacts
            .read_slice(zen_agent_ports::ReadProgramOutputSliceQuery {
                workspace_id: session.workspace_id,
                session_id: uuid.to_string(),
                run_id: artifact_id,
                stream,
                offset_bytes,
                limit_bytes,
                grep_pattern,
            })
            .await
    }

    pub fn execpolicy_inspection_summary(&self) -> ExecPolicyInspectionSummary {
        let options = self.architecture().options();
        let policy = options
            .execpolicy
            .as_deref()
            .cloned()
            .unwrap_or_else(zen_agent_domain::ExecPolicy::disabled);
        let digest = policy.digest();
        ExecPolicyInspectionSummary {
            enabled: policy.enabled,
            execpolicy_digest: digest.as_str().to_owned(),
            argument_matching: "exact".to_owned(),
            families: policy
                .rules
                .iter()
                .map(|rule| ExecPolicyFamilySummary {
                    family: rule.family.clone(),
                    executable: rule.executable.clone(),
                    subcommand_prefixes: rule.subcommand_prefixes.clone(),
                    denied_flags: rule.denied_flags.clone(),
                    version_only: rule.version_only,
                })
                .collect(),
            diagnostic: options.execpolicy_diagnostics.first().cloned(),
            diagnostics: options.execpolicy_diagnostics.clone(),
        }
    }

    #[doc(hidden)]
    pub fn hold_program_write_lock_for_test(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> anyhow::Result<Box<dyn std::any::Any + Send + Sync>> {
        let guard = self
            .architecture()
            .options()
            .program_write_locks
            .try_acquire(workspace_id, session_id, program_id)?;
        Ok(Box::new(guard))
    }

    pub async fn read_mcp_resource_for_test(
        &self,
        request: crate::ReadMcpResourceRequest,
    ) -> anyhow::Result<crate::McpResourceReadSnapshot> {
        self.architecture()
            .read_mcp_resource_for_test(request)
            .await
    }

    pub async fn list_registered_tools(
        &self,
        query: zen_agent_ports::ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.architecture()
            .tool_service()
            .list_registered_tools(query)
            .await
    }

    pub async fn list_visible_tools_for_model(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.architecture()
            .tool_service()
            .list_visible_tools_for_model()
            .await
    }

    pub async fn list_tool_registry_conflicts(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_ports::ToolRegistryConflict>> {
        self.architecture()
            .tool_service()
            .list_registry_conflicts()
            .await
    }

    pub async fn list_tool_output_projections_for_test(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolOutputContextProjectionRecord>> {
        let events = self
            .session()
            .list_runtime_events_after(session_id, 0)
            .await?;
        let mut projections = Vec::new();
        for event in events {
            if event.event_kind != "ToolCallCompleted" {
                continue;
            }
            let payload: zen_agent_domain::ToolCallCompletedPayload =
                serde_json::from_str(&event.payload_json)?;
            if let Some(projection) = self
                .architecture()
                .get_tool_output_projection(&payload.tool_call_id)
                .await?
            {
                projections.push(projection);
            }
        }
        Ok(projections)
    }

    pub async fn list_mcp_tool_grants_for_server(
        &self,
        server_id: &str,
    ) -> anyhow::Result<Vec<zen_agent_domain::McpToolGrant>> {
        self.extensions()
            .list_mcp_tool_grants_for_server(server_id.to_owned())
            .await
    }

    /// Atomically revokes all persisted MCP mutation tool grants for one server.
    /// Fails closed in team edition.
    pub async fn revoke_mcp_tool_grants_for_server(&self, server_id: &str) -> anyhow::Result<usize> {
        let options = self.architecture().options();
        anyhow::ensure!(
            !(options.team_enforced || options.team_feishu.is_some()),
            "mcp.mutation.personal_edition_required"
        );
        self.extensions()
            .revoke_mcp_tool_grants_for_server(server_id.to_owned())
            .await
    }

    /// Deletes one persisted MCP mutation tool grant by server and normalized tool name.
    /// Fails closed in team edition.
    pub async fn revoke_mcp_tool_grant(
        &self,
        server_id: &str,
        normalized_tool_name: &str,
    ) -> anyhow::Result<bool> {
        let options = self.architecture().options();
        anyhow::ensure!(
            !(options.team_enforced || options.team_feishu.is_some()),
            "mcp.mutation.personal_edition_required"
        );
        self.extensions()
            .revoke_mcp_tool_grant(server_id.to_owned(), normalized_tool_name.to_owned())
            .await
    }
}

pub struct DiagnosticsAppService<'a> {
    runtime: &'a RuntimeArchitecture,
}

impl DiagnosticsAppService<'_> {
    pub async fn inspect_tool_diagnostics(
        &self,
    ) -> anyhow::Result<crate::task::snapshot::ToolDiagnosticsSnapshot> {
        self.runtime.inspect_tool_diagnostics().await
    }

    pub async fn check_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<zen_agent_domain::McpServerCheckEvidence> {
        self.runtime.check_mcp_server_for_operator(server_id).await
    }

    pub async fn inspect_aggregated_diagnostics(
        &self,
        request: crate::AggregatedDiagnosticsRequest,
    ) -> anyhow::Result<crate::AggregatedDiagnosticsSnapshot> {
        self.runtime
            .inspect_aggregated_diagnostics(self.runtime, request)
            .await
    }

    pub async fn inspect_workspace_reduction_metrics(
        &self,
        workspace_id: String,
        start_unix_secs: i64,
        end_unix_secs: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::ReductionMetricsRollup>> {
        self.runtime
            .reduction_metrics_store()
            .list_reduction_metrics_rollups_for_workspace(
                workspace_id,
                zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs,
                    end_unix_secs,
                },
            )
            .await
    }

    pub async fn inspect_workspace_reduction_metrics_for_test(
        &self,
        workspace_id: String,
        start_unix_secs: i64,
        end_unix_secs: i64,
    ) -> anyhow::Result<Vec<zen_agent_domain::ReductionMetricsRollup>> {
        self.inspect_workspace_reduction_metrics(workspace_id, start_unix_secs, end_unix_secs)
            .await
    }

    pub async fn record_canary_promotion_assessment(
        &self,
        input: zen_agent_domain::CanaryPromotionAssessmentInput,
    ) -> anyhow::Result<zen_agent_domain::CanaryPromotionRecord> {
        validate_canary_promotion_assessment_input(&input)?;
        let baseline = self
            .runtime
            .reduction_metrics_store()
            .get_reduction_metrics_rollup(input.baseline_key.clone(), input.baseline_window)
            .await?;
        let canary = self
            .runtime
            .reduction_metrics_store()
            .get_reduction_metrics_rollup(input.canary_key.clone(), input.canary_window)
            .await?;
        let record = zen_agent_domain::CanaryPromotionRecord::assess(
            uuid::Uuid::new_v4().to_string(),
            baseline,
            canary,
            input.rollback_owner,
            input.operator_note,
            input.intent,
            time::OffsetDateTime::now_utc().unix_timestamp(),
        );
        self.runtime
            .canary_promotion_store()
            .append_canary_promotion_record(record.clone())
            .await?;
        Ok(record)
    }

    pub async fn get_canary_promotion_assessment(
        &self,
        record_id: String,
    ) -> anyhow::Result<Option<zen_agent_domain::CanaryPromotionRecord>> {
        self.runtime
            .canary_promotion_store()
            .get_canary_promotion_record(record_id)
            .await
    }

    pub async fn list_canary_promotion_assessments(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<zen_agent_domain::CanaryPromotionRecord>> {
        if workspace_id.trim().is_empty() {
            anyhow::bail!("workspace_id is required");
        }
        self.runtime
            .canary_promotion_store()
            .list_canary_promotion_records_for_workspace(workspace_id, limit)
            .await
    }
}

fn validate_canary_promotion_assessment_input(
    input: &zen_agent_domain::CanaryPromotionAssessmentInput,
) -> anyhow::Result<()> {
    if input.workspace_id.trim().is_empty() {
        anyhow::bail!("workspace_id is required");
    }
    if input.rollback_owner.trim().is_empty() {
        anyhow::bail!("rollback_owner is required");
    }
    if input
        .operator_note
        .as_ref()
        .is_some_and(|note| note.len() > 1_024)
    {
        anyhow::bail!("operator_note exceeds 1024 bytes");
    }
    for (name, window) in [
        ("baseline_window", &input.baseline_window),
        ("canary_window", &input.canary_window),
    ] {
        if window.start_unix_secs >= window.end_unix_secs {
            anyhow::bail!("{name} must have start before end");
        }
    }
    if input.baseline_key.workspace_id != input.workspace_id
        || input.canary_key.workspace_id != input.workspace_id
    {
        anyhow::bail!("rollup keys must match workspace_id");
    }
    Ok(())
}
