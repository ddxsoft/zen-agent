use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{McpApprovalBindingDigest, PersonalBudgetLimit, PolicyDecisionOutcome};
use zen_agent_ports::{
    BudgetLedgerPort, LegacyApprovalHistoryReader, McpToolGrantStorePort, PolicyEvaluatorPort,
    SandboxProfileCatalogPort, SessionStorePort, TaskStorePort, ToolCallStorePort,
    ToolExecutorPort, ToolOutputCompactorPort, ToolRegistryPort,
};

use crate::{
    app::{
        constrained_process_descriptor::ConstrainedProcessDescriptor,
        contracts::{
            ApprovalCommands, McpCatalogRegistryReader, MemoryRecallToolRuntime,
            RuntimeEventJournal, RuntimeSideEffects, SkillDiscoveryToolRuntime,
            ToolDiagnosticsEvidenceReader, ToolRuntime,
        },
        core_types::{
            ApprovedToolContinuationInput, ExecuteToolCallInput, PromptExecutionMode,
            RegisteredToolExecutionResult, ToolCallExecutionOutcome,
        },
        sandbox_process_bridge::SandboxProcessBridge,
        scoped_approval_handoff::ScopedApprovalHandoff,
    },
    task::workflow::{tool_calls::ParsedToolPrompt, visible_tools::VisibleToolResolution},
};

mod admission_gate;
mod admission_helpers;
mod catalog_resolver;
mod container_dispatcher;
mod diagnostics_reader;
mod fixed_program_gate;
#[cfg(test)]
mod tests;

use self::admission_gate::{enrich_mcp_mutation_audit_context, McpMutationExecutionAuditContext};
use self::admission_helpers::McpMutationGrantResolution;
pub(crate) use self::catalog_resolver::merge_registry_tools_with_snapshot;
use self::catalog_resolver::SharedRegisteredToolRegistry;
pub(crate) use self::container_dispatcher::special_tools::{
    degraded_memory_recall_projection, degraded_skill_discovery_result,
    SkillReadReferenceToolArguments,
};

#[derive(Clone)]
pub(crate) struct ToolServiceDeps {
    pub remote_bindings: Option<Arc<dyn zen_agent_ports::mobile_access::BindingRegistryPort>>,
    pub retrieval: Arc<dyn crate::retrieval::runtime::RetrievalToolRuntime>,
    pub registry: Arc<dyn ToolRegistryPort>,
    pub executor: Arc<dyn ToolExecutorPort>,
    pub memory_recall: Arc<dyn MemoryRecallToolRuntime>,
    pub skill_discovery: Arc<dyn SkillDiscoveryToolRuntime>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub sessions: Arc<dyn SessionStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
    #[allow(dead_code)]
    pub output_compactor: Arc<dyn ToolOutputCompactorPort>,
    #[allow(dead_code)]
    pub approval_requests: Arc<dyn LegacyApprovalHistoryReader>,
    pub mcp_tool_grants: Option<Arc<dyn McpToolGrantStorePort>>,
    pub workspace_root: PathBuf,
    #[allow(dead_code)]
    pub local_approval_profile_id: String,
    pub session_tool_budget_limit: PersonalBudgetLimit,
    pub model_supports_tools: bool,
    pub journal: Arc<dyn RuntimeEventJournal>,
    pub approvals: Arc<dyn ApprovalCommands>,
    pub diagnostics_evidence: Arc<dyn ToolDiagnosticsEvidenceReader>,
    pub mcp_catalog_registry: Option<Arc<dyn McpCatalogRegistryReader>>,
    pub side_effects: Option<Arc<dyn RuntimeSideEffects>>,
    pub sandbox_process_bridge: Option<Arc<SandboxProcessBridge>>,
    pub scoped_approval_handoff: Option<Arc<ScopedApprovalHandoff>>,
    pub constrained_process_descriptor: Option<Arc<ConstrainedProcessDescriptor>>,
    pub program_registry: Option<Arc<dyn zen_agent_ports::ProgramRegistryPort>>,
    /// `v0.28.0` `trusted_session` grant resolver backing the G2 read gate.
    /// Defaults to [`zen_agent_ports::NoopProgramSessionTrustPort`] (no grant).
    pub program_session_trust: Arc<dyn zen_agent_ports::ProgramSessionTrustPort>,
    /// Runtime epoch this service instance binds into G2 trust decisions.
    pub trust_runtime_epoch: String,
    /// Trust-policy revision this service instance binds into G2 decisions.
    pub trust_policy_revision: String,
    pub program_run_store: Option<Arc<dyn zen_agent_ports::ProgramRunStorePort>>,
    /// Redacted large-output artifact store backing `native.program.output_read`.
    pub program_output_artifacts: Option<Arc<dyn zen_agent_ports::ProgramOutputArtifactPort>>,
    /// Local read-only shell execpolicy; `None`/disabled keeps every shell command once-only.
    pub execpolicy: Option<Arc<zen_agent_domain::ExecPolicy>>,
    pub program_write_locks: Arc<crate::app::program_run_recovery::ProgramWriteLockTable>,
    /// Task 10 subscribes progress/interrupt observers for managed writes.
    pub program_observer_hub: Arc<zen_agent_adapters::ProgramExecutionObserverHub>,
    /// Pool of promoted asynchronous managed-program handles (v0.30.2 §2).
    pub program_async_manager: Arc<crate::app::program_async_manager::ProgramAsyncRunManager>,
    /// Pool of promoted background shell handles (v0.31.2 §3.1), shared with
    /// `RuntimeArchitecture` and `SessionService` and consumed by the shell
    /// continuation dispatcher on the async promotion path.
    pub shell_async_manager: Arc<crate::app::shell_async_manager::ShellAsyncRunManager>,
    pub team_enforced: bool,
    pub tool_hooks: Arc<crate::app::tool_hooks::ToolHookChain>,
    pub plan_mode: Arc<crate::app::tool_hooks::PlanModeRegistry>,
    pub interactions: Arc<dyn zen_agent_ports::TurnInteractionStorePort>,
}

#[derive(Clone)]
pub(crate) struct ToolService {
    deps: ToolServiceDeps,
    session_mcp: Arc<tokio::sync::Mutex<container_dispatcher::session_mcp::SessionMcpPool>>,
    session_workspace: Option<Arc<crate::workspace::WorkspaceService>>,
}

impl ToolService {
    /// Test-only entry point over the production managed-program dispatch.
    ///
    /// The dispatch itself runs inside `execute_allowed_tool_request`, which needs
    /// `TurnExecutionContext`, `PolicyDecision`, and the full session/task/tool
    /// prompt. Task 10 coverage reuses the production admission
    /// (`admit_fixed_program`) plus the production continuation dispatch
    /// (`execute_scoped_process_continuation`) instead, so these hooks expose exactly
    /// the two facts a test must observe: whether the write scope is held, and
    /// whether the continuation can be resumed.
    #[cfg(test)]
    pub(crate) async fn execute_scoped_process_continuation_for_test(
        &self,
        tool_spec: &zen_agent_domain::ToolSpec,
        continuation: crate::app::scoped_approval_handoff::PreparedSandboxContinuation,
        turn_context: Option<&crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<(
        zen_agent_ports::ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        let session_id =
            zen_agent_domain::SessionId(uuid::Uuid::parse_str(continuation.plan().session_id())?);
        let mut next_sequence_no = 0i64;
        self.execute_scoped_process_continuation(
            tool_spec,
            continuation,
            turn_context,
            Some((&session_id, &mut next_sequence_no)),
        )
        .await
    }

    /// Test-only service clone whose `RuntimeEventJournal` is replaced, so the
    /// `trusted_session` audit fail-closed path can be exercised without
    /// disturbing the rest of the runtime wiring.
    #[cfg(test)]
    pub(crate) fn with_journal_for_test(&self, journal: Arc<dyn RuntimeEventJournal>) -> Self {
        Self {
            deps: ToolServiceDeps {
                journal,
                ..self.deps.clone()
            },
            session_mcp: self.session_mcp.clone(),
            session_workspace: self.session_workspace.clone(),
        }
    }

    async fn verify_approved_mcp_grant_replay(
        &self,
        tool_name: &str,
        input_json: &str,
        expected_grant_binding_digest: &str,
        expected_approval_binding_digest: Option<&str>,
        expected_mutation_scope: Option<&str>,
        expected_network_scope: Option<&str>,
        approval_scope: Option<zen_agent_domain::ApprovalScope>,
    ) -> Result<McpMutationGrantResolution> {
        let resolution = self
            .resolve_mcp_mutation_grant_resolution(tool_name, input_json)
            .await?;
        anyhow::ensure!(
            resolution.verified,
            "{}",
            resolution
                .reason
                .as_deref()
                .unwrap_or("mcp.tool.grant_stale")
        );
        anyhow::ensure!(
            resolution.mcp_grant_binding_digest.as_deref() == Some(expected_grant_binding_digest),
            "mcp.tool.grant_stale"
        );
        if let Some(expected_approval_binding_digest) = expected_approval_binding_digest {
            anyhow::ensure!(
                resolution.mcp_approval_binding_digest.as_deref()
                    == Some(expected_approval_binding_digest),
                "mcp.tool.grant_stale"
            );
        }
        if let Some(expected_mutation_scope) = expected_mutation_scope {
            anyhow::ensure!(
                resolution.mutation_scope.as_deref() == Some(expected_mutation_scope),
                "mcp.tool.grant_stale"
            );
        }
        if let Some(expected_network_scope) = expected_network_scope {
            anyhow::ensure!(
                resolution.network_scope.as_deref() == Some(expected_network_scope),
                "mcp.tool.grant_stale"
            );
        }
        anyhow::ensure!(
            match approval_scope {
                Some(zen_agent_domain::ApprovalScope::Once) => true,
                Some(zen_agent_domain::ApprovalScope::Session) => resolution.allows_session,
                _ => false,
            },
            "mcp.tool.grant_stale"
        );
        Ok(resolution)
    }

    #[cfg(test)]
    pub(crate) fn program_write_lock_held_for_test(
        &self,
        workspace_id: &str,
        session_id: &str,
        program_id: &str,
    ) -> bool {
        self.deps
            .program_write_locks
            .is_write_in_flight(workspace_id, session_id, program_id)
    }

    /// Test-only override of the edition flag, so the dispatch-time guards of
    /// tools that are hidden from the team catalog can still be exercised by
    /// name (P2-8).
    #[cfg(test)]
    pub(crate) fn with_team_enforced_for_test(mut self, enforced: bool) -> Self {
        self.deps.team_enforced = enforced;
        self
    }

    #[cfg(test)]
    pub(crate) fn shell_async_manager_for_test(
        &self,
    ) -> Arc<crate::app::shell_async_manager::ShellAsyncRunManager> {
        self.deps.shell_async_manager.clone()
    }

    /// Test-only entry point over the production `native.program.poll` dispatch.
    #[cfg(test)]
    pub(crate) async fn execute_program_poll_for_test(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<zen_agent_ports::ToolExecutionResult> {
        self.execute_program_poll(session, input_json).await
    }

    /// Test-only entry point over the production `native.program.cancel` dispatch.
    #[cfg(test)]
    pub(crate) async fn execute_program_cancel_for_test(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<zen_agent_ports::ToolExecutionResult> {
        self.execute_program_cancel(session, input_json).await
    }

    /// Test-only entry point over the production `native.shell.poll` dispatch.
    #[cfg(test)]
    pub(crate) async fn execute_shell_poll_for_test(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<zen_agent_ports::ToolExecutionResult> {
        self.execute_shell_poll(session, input_json).await
    }

    /// Test-only entry point over the production `native.shell.cancel` dispatch.
    #[cfg(test)]
    pub(crate) async fn execute_shell_cancel_for_test(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<zen_agent_ports::ToolExecutionResult> {
        self.execute_shell_cancel(session, input_json, None).await
    }

    #[cfg(test)]
    pub(crate) async fn resume_registered_for_test(
        &self,
        request_id: &str,
    ) -> Result<crate::app::scoped_approval_handoff::PreparedSandboxContinuation> {
        self.deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("approval.scoped_authority_unavailable"))?
            .resume_registered_for_test(request_id)
            .await
    }

    pub(crate) async fn session_plan_mode(
        &self,
        session: &zen_agent_domain::SessionId,
    ) -> Result<bool> {
        self.deps
            .interactions
            .plan_mode(session, self.deps.plan_mode.default_enabled())
            .await
    }

    pub(crate) fn new(deps: ToolServiceDeps) -> Self {
        let session_mcp: Arc<
            tokio::sync::Mutex<container_dispatcher::session_mcp::SessionMcpPool>,
        > = Arc::new(Default::default());
        container_dispatcher::session_mcp::spawn_periodic_eviction(&session_mcp);
        Self {
            deps,
            session_mcp,
            session_workspace: None,
        }
    }

    pub(crate) fn with_session_workspace(
        mut self,
        workspace: Option<Arc<crate::workspace::WorkspaceService>>,
    ) -> Self {
        self.session_workspace = workspace;
        self
    }

    pub(crate) fn readonly_tools(&self) -> crate::mobile_access::dispatch::ReadonlyDispatcher {
        crate::mobile_access::dispatch::ReadonlyDispatcher::new(
            Arc::new(SharedRegisteredToolRegistry(self.clone())),
            self.deps.policy.clone(),
            self.deps.executor.clone(),
            self.deps.workspace_root.clone(),
        )
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "tool"
    }
}

#[async_trait]
impl ToolRuntime for ToolService {
    async fn visible_tools(&self, mode: PromptExecutionMode) -> Result<VisibleToolResolution> {
        self.resolve_visible_tools(mode).await
    }

    async fn execute(&self, input: ExecuteToolCallInput) -> Result<ToolCallExecutionOutcome> {
        self.execute_model_requested_tool_call(input).await
    }

    async fn execute_approved(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolExecutionResult> {
        let mut audit = zen_agent_domain::TeamAuditEvent::new(
            input.turn_context.actor(),
            "tool.approved_execution",
        )?;
        audit.workspace_id = Some(input.session.workspace_id.clone());
        audit.session_id = Some(input.session.session_id.0.to_string());
        audit.task_id = Some(input.task.task_id.0.to_string());
        audit.tool_name = Some(input.tool_name.clone());
        audit.approval_request_id = input.approval_request_id.clone();
        let operation_id = audit.event_id.clone();
        audit.execution_status = Some("intent".into());
        audit.dedup_key = Some(format!("approved:{operation_id}:intent"));
        if let Some(workspace) = &self.session_workspace {
            workspace.append_audit_event(&audit).await?;
        }
        let started = std::time::Instant::now();
        let result = Box::pin(async {
            // MCP mutations were already consumed exactly once on the single scoped
            // authority before continuation. The legacy approval table is no longer a
            // second authorization source; only the sealed digest shape is verified.
            match (
                input.mcp_grant_binding_digest.as_deref(),
                input.mcp_approval_binding_digest.as_deref(),
            ) {
                (Some(_), None) | (None, Some(_)) => {
                    anyhow::bail!("mcp.tool.grant_stale")
                }
                _ => {}
            }
            if let Some(binding_digest) = input.mcp_approval_binding_digest.as_deref() {
                let _ = McpApprovalBindingDigest::parse(binding_digest.to_owned())?;
            }
            let expected_mcp_grant_digest = input.mcp_grant_binding_digest.clone();
            let expected_mcp_mutation_scope = input.mcp_mutation_scope.clone();
            let expected_mcp_network_scope = input.mcp_network_scope.clone();
            let mut resolved_mcp_grant = None;
            if let Some(expected_grant_digest) = expected_mcp_grant_digest.as_deref() {
                resolved_mcp_grant = Some(
                    self.verify_approved_mcp_grant_replay(
                        &input.tool_name,
                        &input.input_json,
                        expected_grant_digest,
                        input.mcp_approval_binding_digest.as_deref(),
                        expected_mcp_mutation_scope.as_deref(),
                        expected_mcp_network_scope.as_deref(),
                        input.approval_scope,
                    )
                    .await?,
                );
            }
            let mut policy_decision =
                input
                    .policy_decision
                    .unwrap_or_else(|| zen_agent_domain::PolicyDecision {
                        tool_name: input.tool_name.clone(),
                        outcome: PolicyDecisionOutcome::Allow,
                        reason: "approval granted".to_owned(),
                        sandbox_profile_name: input.sandbox_profile_name,
                        estimated_tool_units: input.estimated_tool_units,
                        risk_reason: None,
                        approval_pattern_key: None,
                        risk_class: None,
                        approval_mode: None,
                        policy_revision: None,
                    });
            policy_decision.outcome = PolicyDecisionOutcome::Allow;
            policy_decision.reason = "approval granted".to_owned();
            let mcp_mutation_audit = input
                .mcp_approval_binding_digest
                .as_ref()
                .map(|binding_digest| {
                    enrich_mcp_mutation_audit_context(
                        McpMutationExecutionAuditContext {
                            approval_request_id: input
                                .approval_request_id
                                .clone()
                                .expect("mcp mutation approval id"),
                            approval_binding_digest: binding_digest.clone(),
                            preview_summary_json: String::new(),
                            input_digest: String::new(),
                            rollback_hint: None,
                            mutation_scope: input.mcp_mutation_scope.clone(),
                            risk_class: resolved_mcp_grant
                                .as_ref()
                                .and_then(|resolution| resolution.risk_class)
                                .map(|risk| risk.as_str().to_owned())
                                .or_else(|| input.mcp_risk_class.clone()),
                            network_scope: resolved_mcp_grant
                                .as_ref()
                                .and_then(|resolution| resolution.network_scope.clone())
                                .or_else(|| input.mcp_network_scope.clone()),
                            config_digest: resolved_mcp_grant
                                .as_ref()
                                .and_then(|resolution| resolution.config_digest.clone()),
                            policy_revision: resolved_mcp_grant
                                .as_ref()
                                .and_then(|resolution| resolution.policy_revision.clone()),
                            approval_scope: input
                                .approval_scope
                                .map(|scope| scope.as_str().to_owned()),
                        },
                        &input.input_json,
                    )
                })
                .transpose()?;
            // Re-verify Plan Mode and PreToolUse hooks before executing approved continuations so
            // entering Plan Mode while an approval is pending cannot be bypassed.
            let resolved_perm = self
                .resolve_registered_tool(
                    &input.session,
                    &input.tool_name,
                    Some(&input.turn_context),
                )
                .await?
                .map(|tool| {
                    if matches!(
                        tool.risk_class,
                        Some(zen_agent_domain::ToolRiskClass::ExecuteProcess)
                    ) || tool.backend == zen_agent_domain::ToolBackend::McpStdio
                    {
                        zen_agent_domain::ToolPermissionLevel::Write
                    } else {
                        tool.permission_level
                    }
                })
                .unwrap_or(zen_agent_domain::ToolPermissionLevel::Write);
            let plan_mode_active = self.session_plan_mode(&input.session.session_id).await?;
            let mut effective_input_json = input.input_json;
            match self
                .deps
                .tool_hooks
                .run_pre_tool_use(crate::app::tool_hooks::PreToolUseHookInput {
                    session_id: input.session.session_id.0.to_string(),
                    task_id: input.task.task_id.0.to_string(),
                    tool_name: input.tool_name.clone(),
                    input_json: effective_input_json.clone(),
                    permission_level: resolved_perm,
                    plan_mode: plan_mode_active,
                })
                .await?
            {
                crate::app::tool_hooks::PreToolUseOutcome::Proceed { input_json, .. } => {
                    effective_input_json = input_json;
                }
                crate::app::tool_hooks::PreToolUseOutcome::Blocked {
                    reason_code,
                    message,
                    ..
                } => {
                    return Err(anyhow::anyhow!("{reason_code}: {message}"));
                }
            }
            if let Some(expected_grant_digest) = expected_mcp_grant_digest.as_deref() {
                self.verify_approved_mcp_grant_replay(
                    &input.tool_name,
                    &effective_input_json,
                    expected_grant_digest,
                    input.mcp_approval_binding_digest.as_deref(),
                    expected_mcp_mutation_scope.as_deref(),
                    expected_mcp_network_scope.as_deref(),
                    input.approval_scope,
                )
                .await?;
            }
            self.execute_allowed_tool_request(
                Some(input.turn_context),
                input.session,
                input.task,
                ParsedToolPrompt {
                    requested_tool_name: input.tool_name,
                    input_json: effective_input_json,
                    provider_tool_call_id: input.provider_tool_call_id,
                },
                policy_decision,
                input.sequence_start,
                mcp_mutation_audit,
                input.scoped_process_continuation,
                input.web_approval_binding,
                input.sealed_binding,
                None,
            )
            .await
        })
        .await;
        audit.event_id = uuid::Uuid::new_v4().to_string();
        audit.occurred_at =
            OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
        audit.execution_status = Some(
            match &result {
                Ok(RegisteredToolExecutionResult::Executed(_)) => "returned",
                Ok(RegisteredToolExecutionResult::WaitingApproval(_)) => "waiting_approval",
                _ => "failed",
            }
            .into(),
        );
        audit.duration_ms = Some(started.elapsed().as_millis().min(i64::MAX as u128) as i64);
        audit.dedup_key = Some(format!("approved:{operation_id}:outcome"));
        if let Some(workspace) = &self.session_workspace {
            workspace.append_audit_event(&audit).await?;
        }
        result
    }
}
