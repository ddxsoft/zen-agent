use std::{collections::BTreeSet, future::Future, path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::build_mcp_mutation_preview;
use zen_agent_domain::{
    suggested_exact_tool_names, ApprovalRequestId, BudgetChargeId, BudgetChargeRecord,
    BudgetChargedPayload, LocalEcosystemSnapshot, McpApprovalBinding, McpApprovalBindingDigest,
    McpApprovalBindingInput, McpApprovalConsumeOutcome, McpServerId, McpToolRiskClass,
    ModelMessage, ModelToolCall, PersonalBudgetLimit, PolicyDecisionOutcome,
    PolicyDecisionRecordedPayload, RuntimeEventKind, SandboxProfileSelectedPayload, TaskId,
    ToolBackend, ToolCallCompletedPayload, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
    ToolCallRequestedPayload, ToolCallStartedPayload, ToolPermissionLevel, ToolRuntimeContractKind,
    ToolRuntimeOutcome, ToolSource, ToolSpec, WorkspaceId, VISIBLE_TOOL_NAME_LIST_CAP,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, BudgetLedgerPort, BudgetUsageQuery, ExecutionCancellationSafety,
    McpToolGrantStorePort, PolicyEvaluatorPort, SandboxProfileCatalogPort, SessionStorePort,
    ToolCallStorePort, ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult,
    ToolExecutorPort, ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort,
    ToolSpecQuery, MCP_STDIO_SESSION_CONTEXT_REQUIRED,
};

use crate::{
    app::{
        constrained_process_descriptor::{
            ConstrainedProcessBuildContext, ConstrainedProcessDescriptor,
        },
        contracts::{
            ApprovalCommands, McpCatalogRegistryReader, MemoryRecallToolRuntime,
            ReadinessToolReader, RuntimeEventJournal, RuntimeSideEffects,
            SessionToolEcosystemDiagnosticsInput, SkillDiscoveryToolRuntime,
            ToolDiagnosticsEvidenceReader, ToolRuntime,
        },
        core_types::{
            ApprovedToolContinuationInput, ExecuteToolCallInput, PolicyToolApprovalOutcome,
            PolicyToolApprovalRequest, PromptExecutionMode, RegisteredToolCallAppOutcome,
            RegisteredToolExecutionOutcome, RegisteredToolExecutionResult,
            ScopedProcessApprovalRequest, TaskTransitionRecommendation, ToolCallExecutionOutcome,
            ToolCallFailureOutcome, ToolTaskTransitionIntent,
        },
        opaque_shell_admission::{
            opaque_shell_display_command, prepare_opaque_shell, shell_command_and_repeat_intent,
            OpaqueShellBuildContext,
        },
        sandbox_process_bridge::{McpProcessSessionContext, SandboxProcessBridge},
        scoped_approval_handoff::{
            PreparedSandboxContinuation, ScopedApprovalHandoff, ScopedOutputApprovalAdmission,
            ScopedOutputApprovalHandoffInput,
        },
    },
    autonomy::workflow::audit::{
        extract_mcp_mutation_scope_summary, mcp_mutation_risk_class,
        project_mcp_mutation_failure_output, project_mcp_mutation_success_output,
        McpMutationAuditInput,
    },
    ecosystem::{
        snapshot::{
            EcosystemSourceProjectionInput, EcosystemToolProjectionInput, LocalEcosystemBuildInput,
        },
        workflow::build_local_ecosystem_snapshot,
    },
    mcp::diagnostics::McpRuntimeDiagnosticsInput,
    memory::workflow::on_demand_recall::{
        MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
    },
    readiness::{
        snapshot::ReadinessCheckSnapshot,
        workflow::{
            build_ecosystem_readiness_check, build_policy_sandbox_budget_readiness_check,
            build_tool_readiness_check, EcosystemReadinessInput, PolicySandboxBudgetReadinessInput,
            ToolReadinessInput,
        },
    },
    session::{
        cancellation::{TurnExecutionContext, TurnPhase},
        snapshot::BudgetUsageAppSnapshot,
    },
    task::{
        diagnostics::build_tool_diagnostics_snapshot_with_runtime_evidence,
        snapshot::{ToolCallSnapshot, ToolDiagnosticsSnapshot},
        workflow::{
            tool_calls::{
                build_tool_call_snapshot, tool_event_output_projection,
                tool_execution_failure_message, tool_failed_output_json,
                tool_failed_output_json_with_evidence, tool_runtime_contract_output_json,
                ParsedToolPrompt,
            },
            visible_tools::{
                resolve_visible_tools, runtime_visible_tool_sandbox_capabilities,
                VisibleToolPromptMode, VisibleToolResolution, VisibleToolResolverContext,
            },
        },
    },
};

#[derive(Clone)]
pub(crate) struct ToolServiceDeps {
    pub remote_bindings: Option<Arc<dyn zen_agent_ports::mobile_access::BindingRegistryPort>>,
    pub retrieval: Arc<dyn crate::retrieval::runtime::RetrievalToolRuntime>,
    pub readonly_git_runtime: Option<Arc<crate::app::readonly_git_runtime::ReadonlyGitRuntime>>,
    pub registry: Arc<dyn ToolRegistryPort>,
    pub executor: Arc<dyn ToolExecutorPort>,
    pub memory_recall: Arc<dyn MemoryRecallToolRuntime>,
    pub skill_discovery: Arc<dyn SkillDiscoveryToolRuntime>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub sessions: Arc<dyn SessionStorePort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
    pub output_compactor: Arc<dyn ToolOutputCompactorPort>,
    pub approval_requests: Arc<dyn ApprovalRequestStorePort>,
    pub mcp_tool_grants: Option<Arc<dyn McpToolGrantStorePort>>,
    pub workspace_root: PathBuf,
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
}

#[derive(Clone)]
pub(crate) struct ToolService {
    deps: ToolServiceDeps,
}

impl ToolService {
    pub(crate) fn new(deps: ToolServiceDeps) -> Self {
        Self { deps }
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

    async fn retrieval_visible_capabilities(&self) -> Vec<String> {
        let mut capabilities = runtime_visible_tool_sandbox_capabilities();
        if self
            .deps
            .retrieval
            .availability(&self.deps.workspace_root, None)
            .await
            .0
            == zen_agent_domain::ToolAvailability::Available
        {
            capabilities.push("network".into());
        }
        capabilities
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.registry,
            &self.deps.executor,
            &self.deps.memory_recall,
            &self.deps.skill_discovery,
            &self.deps.tool_calls,
            &self.deps.sessions,
            &self.deps.policy,
            &self.deps.sandbox_profiles,
            &self.deps.budget,
            &self.deps.output_compactor,
            &self.deps.approval_requests,
            &self.deps.workspace_root,
            &self.deps.local_approval_profile_id,
            &self.deps.session_tool_budget_limit,
            &self.deps.model_supports_tools,
            &self.deps.journal,
            &self.deps.approvals,
            &self.deps.diagnostics_evidence,
            &self.deps.mcp_catalog_registry,
            &self.deps.side_effects,
            &self.deps.sandbox_process_bridge,
            &self.deps.scoped_approval_handoff,
            &self.deps.constrained_process_descriptor,
            &self.deps.readonly_git_runtime,
        );
        23
    }

    async fn execute_scoped_process_continuation_with_cleanup(
        &self,
        tool_spec: &ToolSpec,
        continuation: PreparedSandboxContinuation,
        turn_context: Option<&TurnExecutionContext>,
    ) -> Result<(
        ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        let prepared = continuation.readonly_git().cloned();
        let result = self
            .execute_scoped_process_continuation(tool_spec, continuation, turn_context)
            .await;
        if let Some(prepared) = prepared {
            prepared.cleanup()?;
        }
        result
    }

    async fn execute_scoped_process_continuation(
        &self,
        tool_spec: &ToolSpec,
        continuation: PreparedSandboxContinuation,
        turn_context: Option<&TurnExecutionContext>,
    ) -> Result<(
        ToolExecutionResult,
        Option<zen_agent_domain::BrokeredOutputCandidateEvidence>,
    )> {
        use zen_agent_domain::{ExecutionMode, LeaseNonce, LeaseOwnerToken, ProcessOperationKind};

        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?;
        let plan = continuation.plan();
        if plan.tool_name() != tool_spec.name
            || plan.backend() != zen_agent_domain::BackendKind::Docker
        {
            return Err(anyhow!("approval.execution_admission_denied"));
        }
        let reusable_coverage = continuation.reusable_coverage().cloned();
        if plan.process().operation == ProcessOperationKind::ReadonlyGitQuery {
            continuation
                .readonly_git()
                .ok_or_else(|| anyhow!("git.prepared_view.missing"))?
                .revalidate(
                    self.deps
                        .readonly_git_runtime
                        .as_ref()
                        .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?,
                    plan,
                    continuation.exec(),
                )?;
        }
        if plan.process().operation == ProcessOperationKind::ConstrainedSnapshotTest {
            self.deps
                .constrained_process_descriptor
                .as_ref()
                .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?
                .revalidate_plan(plan)?;
        }
        let stdio_config = if plan.process().operation == ProcessOperationKind::McpStdioServer {
            let context = trusted_mcp_process_session_context(
                plan.tool_name(),
                plan.workspace_id(),
                plan.session_id(),
            )?;
            let (config, trust) = self
                .stdio_config(plan.workspace_id(), &context.server_id)
                .await?;
            let session_id = zen_agent_domain::SessionId(Uuid::parse_str(plan.session_id())?);
            let session = self
                .deps
                .sessions
                .get_session(&session_id)
                .await?
                .ok_or_else(|| anyhow!("session.not_found"))?;
            if session.workspace_id != plan.workspace_id() {
                return Err(anyhow!("approval.execution_admission_denied"));
            }
            let current = crate::app::mcp_stdio_admission::descriptor(
                &config,
                &trust,
                &session.authorization_root,
            )?;
            if &current.digest != plan.tool_descriptor_digest() {
                return Err(anyhow!("mcp.stdio.binding_stale"));
            }
            Some(config)
        } else {
            None
        };
        let expected_breaker_epoch = handoff.current_breaker_epoch().await?;
        let request = crate::sandbox_execution::CoordinateExecutionRequest {
            authority: continuation.authority().clone(),
            plan: plan.as_ref().clone(),
            exec: continuation.exec().clone(),
            expected_grant_scope_digest: reusable_coverage
                .as_ref()
                .map(|coverage| coverage.presented_grant_scope_digest.clone()),
            reusable_coverage,
            lease_nonce: LeaseNonce::parse(Uuid::new_v4().simple().to_string())?,
            owner_token: LeaseOwnerToken::parse(Uuid::new_v4().simple().to_string())?,
            expected_breaker_epoch,
            ttl_policy: handoff.ttl_policy().clone(),
            cancellation: turn_context
                .map(TurnExecutionContext::cancellation_token)
                .unwrap_or_default(),
        };
        match (plan.process().operation, plan.process().mode) {
            (ProcessOperationKind::ReadonlyGitQuery, ExecutionMode::OneShot) => {
                let prepared = continuation
                    .readonly_git()
                    .ok_or_else(|| anyhow!("git.prepared_view.missing"))?;
                let coordinated = bridge
                    .execute_readonly_git_one_shot(request)
                    .await
                    .map_err(anyhow::Error::from)?;
                let raw = coordinated.output.stdout();
                if coordinated.output.exit_code() != 0
                    || coordinated.output.truncated()
                    || !coordinated.output.stderr().is_empty()
                    || raw.len() > prepared.query.max_output_bytes as usize
                {
                    return Err(anyhow!("git.worker.invalid_reply"));
                }
                let reply: zen_agent_domain::ReadonlyGitQueryOutput =
                    serde_json::from_slice(raw).map_err(|_| anyhow!("git.worker.invalid_reply"))?;
                if reply.summary.query_kind != prepared.query.query_kind
                    || reply.summary.workspace_root != "/workspace"
                    || reply.summary.repo_root.as_deref() != Some("/workspace")
                    || reply.summary.ref_name != prepared.query.ref_name
                    || reply.summary.pathspecs != prepared.query.pathspecs
                    || reply.summary.output_bytes != reply.output_text.len() as u64
                {
                    return Err(anyhow!("git.worker.invalid_reply"));
                }
                Ok((
                    ToolExecutionResult::succeeded(
                        String::from_utf8(raw.to_vec())
                            .map_err(|_| anyhow!("git.worker.invalid_reply"))?,
                    ),
                    None,
                ))
            }
            (ProcessOperationKind::OpaqueShell, ExecutionMode::OneShot) => bridge
                .execute_shell_one_shot(request)
                .await
                .map(|output| (output, None))
                .map_err(anyhow::Error::from),
            (
                ProcessOperationKind::LocalSkillExecutable
                | ProcessOperationKind::LocalPluginExecutable,
                ExecutionMode::OneShot,
            ) => {
                let coordinated = bridge
                    .execute_extension_one_shot(request)
                    .await
                    .map_err(anyhow::Error::from)?;
                Ok((
                    ToolExecutionResult::succeeded(
                        serde_json::json!({
                            "contract_kind": "sandboxed_local_executable_output",
                            "exit_code": coordinated.output.exit_code(),
                            "stdout": String::from_utf8_lossy(coordinated.output.stdout()),
                            "stderr": String::from_utf8_lossy(coordinated.output.stderr()),
                            "truncated": coordinated.output.truncated(),
                        })
                        .to_string(),
                    ),
                    None,
                ))
            }
            (ProcessOperationKind::ConstrainedSnapshotTest, ExecutionMode::OneShot) => {
                let coordinated = bridge
                    .execute_constrained_one_shot(request)
                    .await
                    .map_err(anyhow::Error::from)?;
                Ok((
                    ToolExecutionResult::succeeded(
                        serde_json::json!({
                            "contract_kind": "constrained_snapshot_test_output",
                            "exit_code": coordinated.output.exit_code(),
                            "stdout": String::from_utf8_lossy(coordinated.output.stdout()),
                            "stderr": String::from_utf8_lossy(coordinated.output.stderr()),
                            "truncated": coordinated.output.truncated(),
                        })
                        .to_string(),
                    ),
                    coordinated.output_candidate,
                ))
            }
            (ProcessOperationKind::McpStdioServer, ExecutionMode::ProcessSession) => {
                let context = trusted_mcp_process_session_context(
                    plan.tool_name(),
                    plan.workspace_id(),
                    plan.session_id(),
                )?;
                let binding = bridge
                    .start_mcp_stdio_session(context.clone(), request)
                    .await
                    .map_err(anyhow::Error::from)?;
                bridge
                    .initialize_mcp_stdio_session(
                        &context,
                        &binding,
                        stdio_config.as_ref().unwrap(),
                    )
                    .await?;
                Ok((
                    ToolExecutionResult::succeeded(
                        serde_json::json!({
                            "contract_kind": "mcp_stdio_connection_ready",
                            "lease_expires_at": binding.lease_expires_at
                                .format(&time::format_description::well_known::Rfc3339)
                                .ok(),
                        })
                        .to_string(),
                    ),
                    None,
                ))
            }
            _ => Err(anyhow!("approval.execution_admission_denied")),
        }
    }

    async fn stdio_config(
        &self,
        workspace: &str,
        server_id: &str,
    ) -> Result<(crate::mcp::operator::McpOperatorConfigInput, String)> {
        self.deps
            .mcp_catalog_registry
            .as_ref()
            .ok_or_else(|| anyhow!(MCP_STDIO_SESSION_CONTEXT_REQUIRED))?
            .trusted_stdio_configs(&WorkspaceId(workspace.into()))
            .await?
            .into_iter()
            .find(|(config, _)| config.server_id == server_id)
            .ok_or_else(|| anyhow!("mcp.stdio.binding_stale"))
    }

    async fn admit_stdio_connection(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_prompt: &ParsedToolPrompt,
        completion_mode: &str,
        sandbox_profile_name: &str,
        estimated_tool_units: u32,
    ) -> Result<crate::app::scoped_approval_handoff::ScopedApprovalAdmission> {
        let context = trusted_mcp_process_session_context(
            &tool_prompt.requested_tool_name,
            &session.workspace_id,
            &session.session_id.0.to_string(),
        )?;
        anyhow::ensure!(
            serde_json::from_str::<serde_json::Value>(&tool_prompt.input_json)?
                == serde_json::json!({}),
            "mcp.stdio.connect_input_invalid"
        );
        let (config, trust) = self
            .stdio_config(&session.workspace_id, &context.server_id)
            .await?;
        let descriptor = crate::app::mcp_stdio_admission::descriptor(
            &config,
            &trust,
            &session.authorization_root,
        )?;
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let attestation = match bridge.backend_health().await {
            zen_agent_domain::BackendHealth::Ready(attestation) => attestation,
            _ => return Err(anyhow!("sandbox.backend_unavailable")),
        };
        let ingress = crate::session::api::TrustedIngressContext::from_session_restriction(
            self.deps
                .sessions
                .session_authority_restriction(&session.session_id)
                .await?,
        );
        let (plan, exec) = crate::app::mcp_stdio_admission::prepare(
            &config,
            descriptor,
            session.workspace_id.clone(),
            session.session_id.0.to_string(),
            task.task_id.0.to_string(),
            ingress
                .origin()
                .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?,
            attestation,
        )?;
        handoff
            .admit(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoffInput {
                    ingress,
                    plan,
                    exec,
                    staging: None,
                    readonly_git: None,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.into(),
                    sandbox_profile_name: sandbox_profile_name.into(),
                    estimated_tool_units,
                    reusable_candidate: None,
                    reusable_coverage: None,
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    async fn admit_constrained_process(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_prompt: &ParsedToolPrompt,
        completion_mode: &str,
        sandbox_profile_name: &str,
        estimated_tool_units: u32,
    ) -> Result<crate::app::scoped_approval_handoff::ScopedApprovalAdmission> {
        let descriptor = self
            .deps
            .constrained_process_descriptor
            .as_ref()
            .ok_or_else(|| anyhow!("approval.execution_admission_denied"))?;
        if tool_prompt.requested_tool_name != descriptor.tool_name() {
            return Err(anyhow!("approval.execution_admission_denied"));
        }
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let attestation = match bridge.backend_health().await {
            zen_agent_domain::BackendHealth::Ready(attestation) => attestation,
            zen_agent_domain::BackendHealth::Unavailable(_) => {
                return Err(anyhow!("sandbox.backend_unavailable"))
            }
        };
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&session.session_id)
            .await?;
        let ingress =
            crate::session::api::TrustedIngressContext::from_session_restriction(restriction);
        let origin = ingress
            .origin()
            .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
        let prepared = descriptor.build(
            &tool_prompt.input_json,
            ConstrainedProcessBuildContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                origin,
                attestation,
                ttl_policy: handoff.ttl_policy().clone(),
                now: OffsetDateTime::now_utc(),
            },
        )?;
        let (reusable_candidate, reusable_coverage) = if ingress.allows_reusable() {
            (
                Some(prepared.reusable_candidate),
                Some(prepared.reusable_coverage),
            )
        } else {
            (None, None)
        };
        handoff
            .admit(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoffInput {
                    ingress,
                    plan: prepared.plan,
                    exec: prepared.exec,
                    staging: None,
                    readonly_git: None,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.to_owned(),
                    sandbox_profile_name: sandbox_profile_name.to_owned(),
                    estimated_tool_units,
                    reusable_candidate,
                    reusable_coverage,
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    async fn admit_readonly_git(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_prompt: &ParsedToolPrompt,
        completion_mode: &str,
        sandbox_profile_name: &str,
        estimated_tool_units: u32,
    ) -> Result<crate::app::scoped_approval_handoff::ScopedApprovalAdmission> {
        use crate::app::readonly_git_admission::{prepare_readonly_git, ReadonlyGitBuildContext};
        let runtime = self
            .deps
            .readonly_git_runtime
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let attestation = match runtime.bridge.backend_health().await {
            zen_agent_domain::BackendHealth::Ready(attestation) => attestation,
            _ => return Err(anyhow!("sandbox.backend_unavailable")),
        };
        let ingress = crate::session::api::TrustedIngressContext::from_session_restriction(
            self.deps
                .sessions
                .session_authority_restriction(&session.session_id)
                .await?,
        );
        let origin = ingress
            .origin()
            .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
        let query = zen_agent_adapters::parse_native_git_input(
            &tool_prompt.requested_tool_name,
            &tool_prompt.input_json,
        )?;
        let prepared = prepare_readonly_git(
            &zen_agent_ports::ReadonlyGitRequest {
                workspace_root: session.authorization_root.to_string_lossy().into_owned(),
                working_directory: session.working_directory.to_string_lossy().into_owned(),
                query_kind: query.query_kind,
                ref_name: query.ref_name,
                pathspecs: query.pathspecs,
                include_branch: query.include_branch,
                max_count: query.max_count,
                scope: query.scope,
                max_output_bytes: query.max_output_bytes,
            },
            runtime,
            ReadonlyGitBuildContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                working_directory: session.working_directory.clone(),
                origin,
                attestation,
                ttl_policy: handoff.ttl_policy().clone(),
                now: OffsetDateTime::now_utc(),
            },
        )?;
        let reusable = ingress.allows_reusable();
        handoff
            .admit(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoffInput {
                    ingress,
                    plan: prepared.plan.clone(),
                    exec: prepared.exec.clone(),
                    staging: None,
                    readonly_git: Some(prepared.clone()),
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.into(),
                    sandbox_profile_name: sandbox_profile_name.into(),
                    estimated_tool_units,
                    reusable_candidate: reusable.then(|| prepared.reusable_candidate.clone()),
                    reusable_coverage: reusable.then(|| prepared.reusable_coverage.clone()),
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    async fn admit_opaque_shell(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_prompt: &ParsedToolPrompt,
        completion_mode: &str,
        sandbox_profile_name: &str,
        estimated_tool_units: u32,
    ) -> Result<crate::app::scoped_approval_handoff::ScopedApprovalAdmission> {
        if tool_prompt.requested_tool_name != "native.shell.run" {
            return Err(anyhow!("approval.execution_admission_denied"));
        }
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let attestation = match bridge.backend_health().await {
            zen_agent_domain::BackendHealth::Ready(attestation) => attestation,
            zen_agent_domain::BackendHealth::Unavailable(_) => {
                return Err(anyhow!("sandbox.backend_unavailable"))
            }
        };
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&session.session_id)
            .await?;
        let ingress =
            crate::session::api::TrustedIngressContext::from_session_restriction(restriction);
        let origin = ingress
            .origin()
            .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
        let prepared = prepare_opaque_shell(
            &tool_prompt.input_json,
            OpaqueShellBuildContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                origin,
                attestation,
            },
        )?;
        handoff
            .admit(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoffInput {
                    ingress,
                    plan: prepared.plan,
                    exec: prepared.exec,
                    staging: Some(prepared.staging),
                    readonly_git: None,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.to_owned(),
                    sandbox_profile_name: sandbox_profile_name.to_owned(),
                    estimated_tool_units,
                    reusable_candidate: None,
                    reusable_coverage: None,
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    async fn admit_brokered_output(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        process_tool_call_id: &str,
        provider_tool_call_id: Option<&str>,
        completion_mode: &str,
        candidate: zen_agent_domain::BrokeredOutputCandidateEvidence,
        turn_context: Option<&TurnExecutionContext>,
    ) -> Result<ScopedOutputApprovalAdmission> {
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
        let handoff = self
            .deps
            .scoped_approval_handoff
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&session.session_id)
            .await?;
        let ingress =
            crate::session::api::TrustedIngressContext::from_session_restriction(restriction);
        let origin = ingress
            .origin()
            .ok_or_else(|| anyhow!("approval.ingress.unclassified"))?;
        let now = OffsetDateTime::now_utc();
        let expected_breaker_epoch = handoff.current_breaker_epoch().await?;
        let prepared = bridge
            .prepare_brokered_output_approval(
                candidate,
                crate::sandbox_execution::BrokeredOutputApprovalContext {
                    workspace_id: session.workspace_id.clone(),
                    workspace_root: session.authorization_root.clone(),
                    session_id: session.session_id.0.to_string(),
                    task_id: task.task_id.0.to_string(),
                    origin,
                    ttl_policy: handoff.ttl_policy().clone(),
                    expected_breaker_epoch,
                    cancellation: turn_context
                        .map(TurnExecutionContext::cancellation_token)
                        .unwrap_or_default(),
                    now,
                },
            )
            .await
            .map_err(anyhow::Error::from)?;
        handoff
            .admit_brokered_output(ScopedOutputApprovalHandoffInput {
                ingress,
                prepared,
                turn_id: task.turn_id.clone(),
                tool_call_id: process_tool_call_id.to_owned(),
                provider_tool_call_id: provider_tool_call_id.map(str::to_owned),
                completion_mode: completion_mode.to_owned(),
                now,
            })
            .await
    }

    async fn list_registry_tools_merged(&self) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(self.merged_registry_tools_and_conflicts().await?.0)
    }

    async fn list_registry_conflicts_merged(&self) -> Result<Vec<ToolRegistryConflict>> {
        Ok(self.merged_registry_tools_and_conflicts().await?.1)
    }

    async fn shell_execution_ready(&self) -> bool {
        match (
            &self.deps.sandbox_process_bridge,
            &self.deps.scoped_approval_handoff,
        ) {
            (Some(bridge), Some(handoff)) => {
                bridge.is_ready() && handoff.effect_gate_ready().await.unwrap_or(false)
            }
            _ => false,
        }
    }

    async fn merged_registry_tools_and_conflicts(
        &self,
    ) -> Result<(Vec<ToolSpec>, Vec<ToolRegistryConflict>)> {
        let mut registry_tools = self.deps.registry.list_tools(ToolSpecQuery::all()).await?;
        let (web, knowledge) = self
            .deps
            .retrieval
            .availability(&self.deps.workspace_root, None)
            .await;
        let history = self.deps.retrieval.history_availability(None).await;
        let shell_ready = self.shell_execution_ready().await;
        for tool in &mut registry_tools {
            match tool.name.as_str() {
                "native.shell.run"
                    if !shell_ready
                        && tool.availability == zen_agent_domain::ToolAvailability::Available =>
                {
                    tool.availability = zen_agent_domain::ToolAvailability::SetupNeeded;
                }
                "native.web.search" | "native.web.fetch" => {
                    tool.availability = web.clone();
                    self.deps.retrieval.configure_web_tool(tool);
                }
                "knowledge.search" | "knowledge.fetch" => tool.availability = knowledge.clone(),
                "knowledge.feedback" | "knowledge.usage_report" => {
                    tool.availability = self.deps.retrieval.feedback_availability()
                }
                "native.history.search" | "native.history.read" => {
                    tool.availability = history.clone()
                }
                _ => {}
            }
        }
        let git_ready = if let (Some(runtime), Some(handoff)) = (
            &self.deps.readonly_git_runtime,
            &self.deps.scoped_approval_handoff,
        ) {
            runtime.ready().await && handoff.effect_gate_ready().await.unwrap_or(false)
        } else {
            false
        };
        for tool in registry_tools
            .iter_mut()
            .filter(|tool| crate::app::readonly_git_admission::is_git_tool(&tool.name))
        {
            tool.availability = if git_ready {
                zen_agent_domain::ToolAvailability::Available
            } else {
                zen_agent_domain::ToolAvailability::SetupNeeded
            };
            tool.requires_approval_hint = true;
        }
        let conflicts = self.deps.registry.list_conflicts().await?;
        let Some(reader) = self.deps.mcp_catalog_registry.as_ref() else {
            return Ok((registry_tools, conflicts));
        };
        if !reader.mcp_catalog_projection_enabled() {
            return Ok((registry_tools, conflicts));
        }
        let mut registry_tools = registry_tools;
        registry_tools.retain(|tool| tool.source != ToolSource::Mcp);
        let projection = reader.project_current_mcp_registry_tools().await?;
        Ok(merge_registry_tools_with_snapshot(
            registry_tools,
            conflicts,
            projection,
        ))
    }

    async fn is_mobile_session(&self, session: &zen_agent_domain::SessionRecord) -> Result<bool> {
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&session.session_id)
            .await?;
        Ok(matches!(
            restriction,
            zen_agent_domain::SessionAuthorityRestriction::Restricted(
                zen_agent_domain::ExecutionOrigin::RemoteHttp
                    | zen_agent_domain::ExecutionOrigin::RemoteSse
            )
        ))
    }
    fn mobile_tool_allowed(&self, tool: &ToolSpec) -> Result<bool> {
        let bindings = match &self.deps.remote_bindings {
            Some(b) => b.list()?,
            None => return Ok(false),
        };
        Ok(tool.source == ToolSource::Mcp
            && tool.permission_level == ToolPermissionLevel::Read
            && tool
                .required_sandbox_capabilities
                .iter()
                .any(|c| c == "mcp_http")
            && bindings
                .iter()
                .any(|b| b.normalized_tool_name() == tool.name))
    }

    async fn registered_tools_for_session(
        &self,
        session: &zen_agent_domain::SessionRecord,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<Vec<ToolSpec>> {
        let mut tools = self.list_registry_tools_merged().await?;
        if self.is_mobile_session(session).await? {
            let mut allowed = Vec::new();
            for tool in tools {
                if self.mobile_tool_allowed(&tool)? {
                    allowed.push(tool);
                }
            }
            return Ok(allowed);
        }
        let context = ToolExecutionContext {
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: "readiness".into(),
            authorization_root: session.authorization_root.clone(),
            working_directory: session.working_directory.clone(),
            sandbox_profile: zen_agent_domain::SandboxProfile::knowledge_configured(),
        };
        let (web, knowledge) = self
            .deps
            .retrieval
            .availability(&session.authorization_root, Some(&context))
            .await;
        let history = self.deps.retrieval.history_availability(turn).await;
        for tool in &mut tools {
            match tool.name.as_str() {
                "native.web.search" | "native.web.fetch" => {
                    tool.availability = web.clone();
                    self.deps.retrieval.configure_web_tool(tool);
                }
                "knowledge.search" | "knowledge.fetch" => tool.availability = knowledge.clone(),
                "knowledge.feedback" | "knowledge.usage_report" => {
                    tool.availability = self.deps.retrieval.feedback_availability()
                }
                "native.history.search" | "native.history.read" => {
                    tool.availability = history.clone()
                }
                _ => {}
            }
        }
        if let Some(reader) = &self.deps.mcp_catalog_registry {
            let configs = reader
                .trusted_stdio_configs(&WorkspaceId(session.workspace_id.clone()))
                .await?;
            if let Some(bridge) = &self.deps.sandbox_process_bridge {
                bridge
                    .retain_application_mcp_servers(
                        &session.session_id.0.to_string(),
                        &configs
                            .iter()
                            .map(|(config, _)| config.server_id.clone())
                            .collect::<Vec<_>>(),
                    )
                    .await?;
            }
            for (config, trust) in configs {
                tools.push(crate::app::mcp_stdio_admission::connection_tool(
                    &config, false,
                ));
                tools.push(crate::app::mcp_stdio_admission::connection_tool(
                    &config, true,
                ));
                if let Some(bridge) = &self.deps.sandbox_process_bridge {
                    let context = McpProcessSessionContext::new(
                        &config.server_id,
                        &session.workspace_id,
                        session.session_id.0.to_string(),
                    )?;
                    if let Ok(descriptor) = crate::app::mcp_stdio_admission::descriptor(
                        &config,
                        &trust,
                        &session.authorization_root,
                    ) {
                        tools.extend(
                            bridge
                                .ready_mcp_stdio_tools(&context, &descriptor.digest)
                                .await?,
                        );
                    } else {
                        bridge.close_mcp_server(&context).await?;
                    }
                }
            }
        }
        Ok(tools)
    }

    async fn resolve_registered_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        tool_name: &str,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<Option<ToolSpec>> {
        Ok(self
            .registered_tools_for_session(session, turn)
            .await?
            .into_iter()
            .find(|tool| tool.name == tool_name))
    }

    pub(crate) async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        let tools = self.list_registry_tools_merged().await?;
        Ok(filter_tools_by_query(tools, query))
    }

    pub(crate) async fn list_visible_tools_for_model(
        &self,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        Ok(self
            .resolve_visible_tools(PromptExecutionMode::Normal)
            .await?
            .visible_tools)
    }

    pub(crate) async fn resolve_visible_tools(
        &self,
        mode: PromptExecutionMode,
    ) -> Result<VisibleToolResolution> {
        let registered_tools = self.list_registry_tools_merged().await?;
        Ok(resolve_visible_tools(
            registered_tools,
            VisibleToolResolverContext {
                prompt_mode: match mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools: self.deps.model_supports_tools,
                sandbox_capabilities: self.retrieval_visible_capabilities().await,
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn resolve_visible_tools_for_session(
        &self,
        session: &zen_agent_domain::SessionRecord,
        mode: PromptExecutionMode,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<VisibleToolResolution> {
        Ok(resolve_visible_tools(
            self.registered_tools_for_session(session, turn).await?,
            VisibleToolResolverContext {
                prompt_mode: match mode {
                    PromptExecutionMode::Normal => VisibleToolPromptMode::Normal,
                    PromptExecutionMode::DraftOnlyNoTools => {
                        VisibleToolPromptMode::DraftOnlyNoTools
                    }
                },
                model_supports_tools: self.deps.model_supports_tools,
                sandbox_capabilities: self.retrieval_visible_capabilities().await,
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn list_registry_conflicts(&self) -> Result<Vec<ToolRegistryConflict>> {
        self.list_registry_conflicts_merged().await
    }

    pub(crate) async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot> {
        self.inspect_tool_diagnostics_with_mcp_evidence(McpRuntimeDiagnosticsInput::default())
            .await
    }

    pub(crate) async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<ToolDiagnosticsSnapshot> {
        let registered_tools = self.list_registered_tools(ToolSpecQuery::all()).await?;
        let visible_resolution = self
            .resolve_visible_tools(PromptExecutionMode::Normal)
            .await?;
        let conflicts = self.list_registry_conflicts().await?;
        let (mcp_evidence, executable_sources, executable_lifecycle_evidence) = self
            .deps
            .diagnostics_evidence
            .inspect_tool_diagnostics_evidence(mcp_evidence)
            .await?;

        Ok(build_tool_diagnostics_snapshot_with_runtime_evidence(
            registered_tools,
            visible_resolution,
            conflicts,
            mcp_evidence,
            executable_sources,
            executable_lifecycle_evidence,
        ))
    }

    pub(crate) async fn list_task_tool_calls(
        &self,
        task_id: String,
    ) -> Result<Vec<ToolCallSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        Ok(self
            .deps
            .tool_calls
            .list_task_tool_calls(&task_id)
            .await?
            .into_iter()
            .map(build_tool_call_snapshot)
            .collect())
    }

    pub(crate) fn inspect_tool_readiness_checks(
        &self,
        tool_diagnostics: &ToolDiagnosticsSnapshot,
        requested_tool_name: Option<String>,
    ) -> Vec<ReadinessCheckSnapshot> {
        let requested_tool_visible = requested_tool_name.as_ref().is_some_and(|name| {
            tool_diagnostics
                .tools
                .iter()
                .any(|tool| tool.name == *name && tool.model_visible)
        });
        let requested_tool_conflicted = requested_tool_name.as_ref().is_some_and(|name| {
            tool_diagnostics
                .conflicts
                .iter()
                .any(|conflict| conflict.tool_name == *name)
        });
        let hidden_reason_codes = tool_diagnostics
            .tools
            .iter()
            .filter(|tool| !tool.model_visible)
            .map(|tool| tool.visibility_reason_code.clone())
            .collect::<Vec<_>>();
        let ecosystem_snapshot = build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
            sources: Vec::new(),
            tools: tool_diagnostics
                .tools
                .iter()
                .map(|tool| EcosystemToolProjectionInput {
                    tool_name: tool.name.clone(),
                    source_id: tool.source.clone(),
                    model_visible: tool.model_visible,
                    reason_code: tool.visibility_reason_code.clone(),
                    requires_approval: tool.requires_approval_hint,
                    required_sandbox_capabilities: tool.required_sandbox_capabilities.clone(),
                })
                .collect(),
        });
        vec![
            build_tool_readiness_check(ToolReadinessInput {
                registered_tool_count: tool_diagnostics.registered_tool_count,
                visible_tool_count: tool_diagnostics.visible_tool_count,
                conflict_count: tool_diagnostics.conflict_count,
                toolsets: tool_diagnostics.toolsets.clone(),
                requested_tool_name,
                requested_tool_visible,
                requested_tool_conflicted,
                hidden_reason_codes,
            }),
            build_ecosystem_readiness_check(EcosystemReadinessInput {
                snapshot: ecosystem_snapshot,
            }),
        ]
    }

    pub(crate) async fn inspect_policy_sandbox_budget_readiness_check(
        &self,
        session_id: Option<&str>,
        requested_tool_name: Option<String>,
        tool_diagnostics: &ToolDiagnosticsSnapshot,
    ) -> Result<ReadinessCheckSnapshot> {
        let requested_tool = requested_tool_name.as_ref().and_then(|name| {
            tool_diagnostics
                .tools
                .iter()
                .find(|tool| tool.name == *name)
        });
        let requested_tool_requires_approval = requested_tool
            .map(|tool| tool.requires_approval_hint)
            .unwrap_or(false);
        let requested_tool_missing_sandbox_capabilities = requested_tool
            .filter(|tool| !tool.model_visible && tool.visibility_reason_code == "FILTERED_SANDBOX")
            .map(|tool| tool.required_sandbox_capabilities.clone())
            .unwrap_or_default();
        let approval_required_tool_names = tool_diagnostics
            .tools
            .iter()
            .filter(|tool| tool.model_visible && tool.requires_approval_hint)
            .map(|tool| tool.name.clone())
            .collect::<Vec<_>>();
        let budget = if let Some(session_id) = session_id {
            let usage = self
                .deps
                .budget
                .get_budget_usage(BudgetUsageQuery::session(session_id))
                .await?;
            (
                Some(usage.consumed_tool_units),
                self.deps
                    .session_tool_budget_limit
                    .enforced_max_tool_units(),
            )
        } else {
            (None, None)
        };

        Ok(build_policy_sandbox_budget_readiness_check(
            PolicySandboxBudgetReadinessInput {
                session_id: session_id.map(str::to_owned),
                requested_tool_name: requested_tool_name.clone(),
                requested_tool_requires_approval,
                requested_tool_missing_sandbox_capabilities,
                approval_required_tool_names,
                consumed_tool_units: budget.0,
                max_tool_units: budget.1,
                estimated_tool_units: requested_tool.map(|_| 1).unwrap_or(0),
            },
        ))
    }

    async fn execute_model_requested_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<ToolCallExecutionOutcome> {
        input.turn_context.checkpoint()?;
        if self.is_mobile_session(&input.session).await? {
            let registered = self
                .resolve_registered_tool(
                    &input.session,
                    &input.tool_call.tool_name,
                    Some(&input.turn_context),
                )
                .await?;
            if !registered
                .as_ref()
                .map(|t| self.mobile_tool_allowed(t))
                .transpose()?
                .unwrap_or(false)
            {
                return Err(anyhow::anyhow!("remote.tool.not_allowed"));
            }
        }
        if input.tool_call.tool_name.trim().is_empty() {
            let transitions = self
                .persist_invalid_model_tool_call(
                    input,
                    "model requested invalid tool call: missing tool name",
                )
                .await?;
            return Ok(ToolCallExecutionOutcome::Failed(self.tool_failure_outcome(
                "model requested invalid tool call: missing tool name",
                transitions,
            )));
        }

        if let Some(visible_tool_names) = input.visible_tool_names.as_ref() {
            if !visible_tool_names
                .iter()
                .any(|name| name == &input.tool_call.tool_name)
            {
                let provider_callable_tool_names = input
                    .provider_callable_tool_names
                    .as_deref()
                    .unwrap_or(visible_tool_names);
                let outcome = self
                    .persist_unknown_or_invisible_tool_reject(
                        input.turn_context.clone(),
                        input.session.clone(),
                        input.task.clone(),
                        input.tool_call.clone(),
                        input.sequence_start,
                        visible_tool_names,
                        provider_callable_tool_names,
                    )
                    .await?;
                return Ok(ToolCallExecutionOutcome::Completed(
                    RegisteredToolCallAppOutcome::Executed(outcome),
                ));
            }
        }

        self.execute_registered_tool_request(
            Some(input.turn_context),
            input.session,
            input.task,
            ParsedToolPrompt {
                requested_tool_name: input.tool_call.tool_name,
                input_json: input.tool_call.arguments_json,
                provider_tool_call_id: Some(input.tool_call.tool_call_id),
            },
            input.sequence_start,
            input.completion_mode,
            input.approval_source,
        )
        .await
    }

    async fn execute_registered_tool_request(
        &self,
        turn_context: Option<TurnExecutionContext>,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
        completion_mode: String,
        approval_source: zen_agent_domain::ApprovalSource,
    ) -> Result<ToolCallExecutionOutcome> {
        let registered_tool = self
            .resolve_registered_tool(
                &session,
                &tool_prompt.requested_tool_name,
                turn_context.as_ref(),
            )
            .await?;
        if self.is_mobile_session(&session).await?
            && !registered_tool
                .as_ref()
                .map(|tool| self.mobile_tool_allowed(tool))
                .transpose()?
                .unwrap_or(false)
        {
            return Err(anyhow::anyhow!("remote.tool.not_allowed"));
        }
        if tool_prompt.requested_tool_name == "native.shell.run"
            && !self.shell_execution_ready().await
        {
            // Approval cannot make an absent typed process runtime executable.
            // Reject before creating a legacy approval or starting a tool.
            let mut next_sequence_no = sequence_start;
            self.append_non_executed_tool_outcome(
                &session.session_id,
                &mut next_sequence_no,
                &executing_task.task_id,
                &executing_task.turn_id,
                tool_prompt.requested_tool_name,
                ToolRuntimeOutcome::Rejected,
                ToolRuntimeContractKind::ToolFailed,
                "sandbox.backend_unavailable",
                "Command execution is unavailable; configure a verified execution backend or use the configured web tools.",
                "sandbox.backend_unavailable",
            )
            .await?;
            let transition = self.mark_tool_failed(
                &session.session_id,
                executing_task,
                "sandbox.backend_unavailable".to_owned(),
                &mut next_sequence_no,
            );
            return Ok(ToolCallExecutionOutcome::Failed(self.tool_failure_outcome(
                "sandbox.backend_unavailable",
                vec![transition],
            )));
        }
        if tool_prompt.requested_tool_name == "native.shell.run" {
            if let Ok((_, false)) = shell_command_and_repeat_intent(&tool_prompt.input_json) {
                let previous_calls = self
                    .deps
                    .tool_calls
                    .list_task_tool_calls(&executing_task.task_id)
                    .await?;
                if let Some(previous) =
                    find_successful_shell_duplicate(&previous_calls, &tool_prompt.input_json)
                {
                    return self
                        .skip_duplicate_shell_request(
                            session,
                            executing_task,
                            tool_prompt,
                            sequence_start,
                            previous,
                        )
                        .await;
                }
            }
        }
        let tool_metadata = tool_metadata_for_event(registered_tool.as_ref());
        let mut policy_request = zen_agent_domain::ToolPolicyRequest::for_tool(
            session.workspace_id.clone(),
            session.session_id.0.to_string(),
            executing_task.task_id.0.to_string(),
            tool_prompt.requested_tool_name.clone(),
            1,
        );
        if let Some(tool) = registered_tool
            .as_ref()
            .filter(|tool| tool.source == ToolSource::Mcp)
        {
            policy_request.mcp_risk_class = Some(
                if tool.permission_level == ToolPermissionLevel::Read {
                    "read_only"
                } else {
                    "write_workspace"
                }
                .to_owned(),
            );
            if tool.permission_level != ToolPermissionLevel::Read {
                let (verified, reason) = self
                    .resolve_mcp_mutation_grant(
                        &tool_prompt.requested_tool_name,
                        &tool_prompt.input_json,
                    )
                    .await?;
                policy_request.mcp_grant_verified = verified;
                policy_request.mcp_grant_reason = reason;
            }
        } else if tool_prompt.requested_tool_name.starts_with("mcp.") {
            // Stdio MCP stays out of the catalog projection. Still classify the
            // stored grant so expiry is distinct, and keep a verified grant from
            // becoming execution authority without a contextful process session.
            let (verified, reason) = self
                .resolve_mcp_mutation_grant(
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                )
                .await?;
            policy_request.mcp_risk_class = Some("write_workspace".to_owned());
            policy_request.mcp_grant_verified = false;
            policy_request.mcp_grant_reason = if verified {
                Some(MCP_STDIO_SESSION_CONTEXT_REQUIRED.to_owned())
            } else {
                reason
            };
        }
        let policy_decision = if let Some(tool) = registered_tool.as_ref().filter(|t| {
            t.source == ToolSource::Mcp && t.permission_level == ToolPermissionLevel::Read
        }) {
            crate::mobile_access::dispatch::readonly_policy_decision(
                self.deps.policy.as_ref(),
                tool,
                policy_request,
            )
            .await?
        } else {
            self.deps
                .policy
                .evaluate_tool_request(policy_request)
                .await?
        };
        let mut next_sequence_no = sequence_start;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::PolicyDecisionRecorded,
                serde_json::to_string(&PolicyDecisionRecordedPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    outcome: match policy_decision.outcome {
                        PolicyDecisionOutcome::Allow => "ALLOW".to_owned(),
                        PolicyDecisionOutcome::RequireApproval => "REQUIRE_APPROVAL".to_owned(),
                        PolicyDecisionOutcome::Deny => "DENY".to_owned(),
                    },
                    reason: policy_decision.reason.clone(),
                    tool_category: tool_metadata.category.clone(),
                    tool_scope: tool_metadata.scope.clone(),
                    tool_permission_level: tool_metadata.permission_level.clone(),
                    tool_toolset: tool_metadata.toolset.clone(),
                    tool_source: tool_metadata.source.clone(),
                    tool_availability: tool_metadata.availability.clone(),
                    requires_approval_hint: tool_metadata.requires_approval_hint,
                })?,
            )
            .await?;

        if matches!(policy_decision.outcome, PolicyDecisionOutcome::Deny) {
            self.append_non_executed_tool_outcome(
                &session.session_id,
                &mut next_sequence_no,
                &executing_task.task_id,
                &executing_task.turn_id,
                tool_prompt.requested_tool_name.clone(),
                ToolRuntimeOutcome::Rejected,
                ToolRuntimeContractKind::PolicyRejected,
                "policy rejected",
                format!("policy rejected tool: {}", tool_prompt.requested_tool_name),
                policy_decision.reason.clone(),
            )
            .await?;
            let transition = self.mark_tool_failed(
                &session.session_id,
                executing_task,
                "policy rejected tool".to_owned(),
                &mut next_sequence_no,
            );
            return if tool_prompt.requested_tool_name == "echo" {
                Ok(ToolCallExecutionOutcome::Failed(self.tool_failure_outcome(
                    policy_decision.reason,
                    vec![transition],
                )))
            } else {
                Ok(ToolCallExecutionOutcome::Failed(self.tool_failure_outcome(
                    format!("policy rejected tool: {}", tool_prompt.requested_tool_name),
                    vec![transition],
                )))
            };
        }

        let Some(_tool_spec) = registered_tool.as_ref() else {
            let transition = self.mark_task_failed(
                executing_task,
                "policy allowed missing tool registration".to_owned(),
            );
            return Ok(ToolCallExecutionOutcome::Failed(self.tool_failure_outcome(
                format!(
                    "registered policy allowed unsupported tool: {}",
                    tool_prompt.requested_tool_name
                ),
                vec![transition],
            )));
        };

        if tool_prompt.requested_tool_name.ends_with(".__connect")
            && registered_tool
                .as_ref()
                .is_some_and(|tool| tool.backend == ToolBackend::McpStdio)
        {
            let admission = self
                .admit_stdio_connection(
                    &session,
                    &executing_task,
                    &tool_prompt,
                    &completion_mode,
                    &policy_decision.sandbox_profile_name,
                    policy_decision.estimated_tool_units,
                )
                .await?;
            return match admission {
                crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Waiting(snapshot) => {
                    let outcome = self
                        .deps
                        .approvals
                        .request_scoped_process_approval(ScopedProcessApprovalRequest {
                            session,
                            task: executing_task,
                            request_id: snapshot.request_id,
                            tool_call_id: snapshot.tool_call_id,
                            tool_name: tool_prompt.requested_tool_name,
                            command: None,
                            sequence_start: next_sequence_no,
                        })
                        .await?;
                    match outcome {
                        PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                            Ok(ToolCallExecutionOutcome::Completed(
                                RegisteredToolCallAppOutcome::WaitingApproval(approval),
                            ))
                        }
                        _ => Err(anyhow!("approval.scoped_remembered_authority_forbidden")),
                    }
                }
                _ => Err(anyhow!("approval.mcp_connection_reuse_forbidden")),
            };
        }

        if (crate::app::readonly_git_admission::is_git_tool(&tool_prompt.requested_tool_name)
            && self.deps.readonly_git_runtime.is_some())
            || self
                .deps
                .constrained_process_descriptor
                .as_ref()
                .is_some_and(|descriptor| descriptor.tool_name() == tool_prompt.requested_tool_name)
        {
            let admission = if crate::app::readonly_git_admission::is_git_tool(
                &tool_prompt.requested_tool_name,
            ) {
                self.admit_readonly_git(
                    &session,
                    &executing_task,
                    &tool_prompt,
                    &completion_mode,
                    &policy_decision.sandbox_profile_name,
                    policy_decision.estimated_tool_units,
                )
                .await?
            } else {
                self.admit_constrained_process(
                    &session,
                    &executing_task,
                    &tool_prompt,
                    &completion_mode,
                    &policy_decision.sandbox_profile_name,
                    policy_decision.estimated_tool_units,
                )
                .await?
            };
            return match admission {
                crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Reusable(
                    continuation,
                ) => {
                    let outcome = self
                        .execute_allowed_tool_request(
                            turn_context,
                            session,
                            executing_task,
                            tool_prompt,
                            zen_agent_domain::PolicyDecision {
                                outcome: PolicyDecisionOutcome::Allow,
                                ..policy_decision
                            },
                            next_sequence_no,
                            None,
                            Some(continuation),
                            None,
                        )
                        .await?;
                    Ok(self.tool_execution_result_to_call_outcome(outcome))
                }
                crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Waiting(snapshot) => {
                    let outcome = self
                        .deps
                        .approvals
                        .request_scoped_process_approval(ScopedProcessApprovalRequest {
                            session,
                            task: executing_task,
                            request_id: snapshot.request_id,
                            tool_call_id: snapshot.tool_call_id,
                            tool_name: tool_prompt.requested_tool_name,
                            command: None,
                            sequence_start: next_sequence_no,
                        })
                        .await?;
                    match outcome {
                        PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                            Ok(ToolCallExecutionOutcome::Completed(
                                RegisteredToolCallAppOutcome::WaitingApproval(approval),
                            ))
                        }
                        PolicyToolApprovalOutcome::RememberedApproved { .. } => {
                            Err(anyhow!("approval.scoped_remembered_authority_forbidden"))
                        }
                    }
                }
            };
        }

        if tool_prompt.requested_tool_name == "native.shell.run"
            && matches!(
                policy_decision.outcome,
                PolicyDecisionOutcome::RequireApproval
            )
            && self.deps.scoped_approval_handoff.is_some()
        {
            let admission = self
                .admit_opaque_shell(
                    &session,
                    &executing_task,
                    &tool_prompt,
                    &completion_mode,
                    &policy_decision.sandbox_profile_name,
                    policy_decision.estimated_tool_units,
                )
                .await?;
            return match admission {
                crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Reusable(_) => {
                    Err(anyhow!("approval.opaque_shell_reuse_forbidden"))
                }
                crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Waiting(snapshot) => {
                    let outcome = self
                        .deps
                        .approvals
                        .request_scoped_process_approval(ScopedProcessApprovalRequest {
                            session,
                            task: executing_task,
                            request_id: snapshot.request_id,
                            tool_call_id: snapshot.tool_call_id,
                            tool_name: tool_prompt.requested_tool_name,
                            command: opaque_shell_display_command(&tool_prompt.input_json),
                            sequence_start: next_sequence_no,
                        })
                        .await?;
                    match outcome {
                        PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                            Ok(ToolCallExecutionOutcome::Completed(
                                RegisteredToolCallAppOutcome::WaitingApproval(approval),
                            ))
                        }
                        PolicyToolApprovalOutcome::RememberedApproved { .. } => {
                            Err(anyhow!("approval.scoped_remembered_authority_forbidden"))
                        }
                    }
                }
            };
        }

        if matches!(
            policy_decision.outcome,
            PolicyDecisionOutcome::RequireApproval
        ) {
            let mut approval_input_json = tool_prompt.input_json.clone();
            let mut mcp_approval_binding_digest = None;
            let mut mcp_preview_summary_json = None;
            let mut mcp_input_digest = None;
            let mut mcp_approval_expires_at = None;
            if registered_tool.as_ref().is_some_and(is_mcp_mutation_tool) {
                let metadata = build_mcp_mutation_approval_metadata(
                    &session.workspace_id,
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                )?;
                approval_input_json = metadata.input_json;
                mcp_approval_binding_digest = Some(metadata.binding_digest);
                mcp_preview_summary_json = Some(metadata.preview_summary_json);
                mcp_input_digest = Some(metadata.input_digest);
                mcp_approval_expires_at = Some(metadata.expires_at);
            }
            let web_approval_binding = if matches!(
                tool_prompt.requested_tool_name.as_str(),
                "native.web.search" | "native.web.fetch"
            ) {
                let context = ToolExecutionContext {
                    workspace_id: session.workspace_id.clone(),
                    session_id: session.session_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    authorization_root: session.authorization_root.clone(),
                    working_directory: session.working_directory.clone(),
                    sandbox_profile: zen_agent_domain::SandboxProfile::web_retrieval(),
                };
                match self
                    .deps
                    .retrieval
                    .approval_binding(
                        &context,
                        &tool_prompt.requested_tool_name,
                        &approval_input_json,
                    )
                    .await
                {
                    Ok(binding) => Some(binding),
                    Err(_) => {
                        // Preserve a typed failure and the original lifecycle. A missing
                        // approval binding cannot dispatch, even if readiness changes here.
                        let outcome = self
                            .execute_allowed_tool_request(
                                turn_context,
                                session,
                                executing_task,
                                tool_prompt,
                                policy_decision,
                                next_sequence_no,
                                None,
                                None,
                                None,
                            )
                            .await?;
                        return Ok(self.tool_execution_result_to_call_outcome(outcome));
                    }
                }
            } else {
                None
            };
            return match self
                .deps
                .approvals
                .request_policy_tool_approval(PolicyToolApprovalRequest {
                    web_approval_binding,
                    session: session.clone(),
                    task: executing_task.clone(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    input_json: approval_input_json,
                    provider_tool_call_id: tool_prompt.provider_tool_call_id.clone(),
                    policy_decision: policy_decision.clone(),
                    sequence_start: next_sequence_no,
                    completion_mode,
                    approval_source,
                    mcp_approval_binding_digest,
                    mcp_preview_summary_json,
                    mcp_input_digest,
                    mcp_approval_expires_at,
                })
                .await?
            {
                PolicyToolApprovalOutcome::RememberedApproved {
                    pattern_key: _,
                    next_sequence_no,
                } => {
                    let outcome = self
                        .execute_allowed_tool_request(
                            turn_context,
                            session,
                            executing_task,
                            tool_prompt,
                            zen_agent_domain::PolicyDecision {
                                outcome: PolicyDecisionOutcome::Allow,
                                ..policy_decision
                            },
                            next_sequence_no,
                            None,
                            None,
                            None,
                        )
                        .await?;
                    Ok(self.tool_execution_result_to_call_outcome(outcome))
                }
                PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                    Ok(ToolCallExecutionOutcome::Completed(
                        RegisteredToolCallAppOutcome::WaitingApproval(approval),
                    ))
                }
            };
        }

        let outcome = self
            .execute_allowed_tool_request(
                turn_context,
                session,
                executing_task,
                tool_prompt,
                policy_decision,
                next_sequence_no,
                None,
                None,
                None,
            )
            .await?;
        Ok(self.tool_execution_result_to_call_outcome(outcome))
    }

    async fn skip_duplicate_shell_request(
        &self,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
        previous: &ToolCallRecord,
    ) -> Result<ToolCallExecutionOutcome> {
        let provider_tool_call_id = tool_prompt.provider_tool_call_id.clone();
        let now = OffsetDateTime::now_utc();
        let mut stored = self
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id: registered_tool_call_id(provider_tool_call_id.as_deref()),
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: tool_prompt.requested_tool_name,
                input_json: tool_prompt.input_json,
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let mut next_sequence_no = sequence_start;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: stored.tool_call_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    tool_name: stored.tool_name.clone(),
                })?,
            )
            .await?;

        let previous_result = previous
            .output_json
            .as_deref()
            .and_then(|output| serde_json::from_str::<serde_json::Value>(output).ok());
        let output_json = serde_json::json!({
            "status": "not_executed",
            "reason_code": "shell.duplicate_successful_command",
            "previous_tool_call_id": previous.tool_call_id.0.to_string(),
            "previous_result": previous_result,
            "next_step": "Use the previous result to answer. If a fresh run is required, call native.shell.run with a nonempty repeat_reason; it will require approval again."
        })
        .to_string();
        stored.lifecycle_state = ToolCallLifecycleState::Denied;
        stored.output_json = Some(output_json.clone());
        stored.updated_at = OffsetDateTime::now_utc();
        let stored = self.deps.tool_calls.update_tool_call(stored).await?;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: stored.tool_call_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    tool_name: stored.tool_name.clone(),
                    outcome: ToolRuntimeOutcome::Rejected.as_str().to_owned(),
                    output_projection_json: Some(tool_event_output_projection(&output_json)),
                    output_json: output_json.clone(),
                })?,
            )
            .await?;
        Ok(ToolCallExecutionOutcome::Completed(
            RegisteredToolCallAppOutcome::Executed(RegisteredToolExecutionOutcome {
                task: executing_task.clone(),
                tool_result_message: ModelMessage::tool(
                    provider_tool_call_id.unwrap_or_else(|| stored.tool_call_id.0.to_string()),
                    Some(stored.tool_name),
                    output_json,
                ),
                next_sequence_no,
                pending_task_transitions: vec![
                    self.mark_tool_requested_without_runtime_event(executing_task)
                ],
                recommended_task_transition: Some(
                    TaskTransitionRecommendation::tool_execution_finished(),
                ),
                is_unknown_or_invisible_reject: false,
            }),
        ))
    }

    async fn resolve_mcp_mutation_grant(
        &self,
        normalized_tool_name: &str,
        input_json: &str,
    ) -> Result<(bool, Option<String>)> {
        let Some(store) = self.deps.mcp_tool_grants.as_deref() else {
            return Ok((false, Some("mcp.tool.grant_missing".to_owned())));
        };
        let (server_id, _) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
        let server_id = McpServerId::new(server_id)?;
        let Some(grant) = store
            .get_mcp_tool_grant(&server_id, normalized_tool_name)
            .await?
        else {
            return Ok((false, Some("mcp.tool.grant_missing".to_owned())));
        };
        if !matches!(
            grant.risk_class(),
            McpToolRiskClass::WriteWorkspace | McpToolRiskClass::VcsMutation
        ) || grant.approval_mode() != Some("single_use")
            || grant.policy_revision().is_none()
            || grant.sandbox_profile().is_none()
            || grant.workspace_scope().is_none()
            || grant.network_scope().is_none()
        {
            return Ok((false, Some("mcp.tool.grant_invalid".to_owned())));
        }
        if grant
            .max_input_bytes()
            .is_some_and(|limit| input_json.len() > limit)
        {
            return Ok((false, Some("mcp.tool.input_too_large".to_owned())));
        }
        if let Some(expires_at) = grant.expires_at() {
            let expires_at =
                OffsetDateTime::parse(expires_at, &time::format_description::well_known::Rfc3339)?;
            if expires_at <= OffsetDateTime::now_utc() {
                return Ok((false, Some("mcp.tool.grant_expired".to_owned())));
            }
        }
        Ok((true, None))
    }

    async fn execute_allowed_tool_request(
        &self,
        turn_context: Option<TurnExecutionContext>,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        policy_decision: zen_agent_domain::PolicyDecision,
        sequence_start: i64,
        mcp_mutation_audit: Option<McpMutationExecutionAuditContext>,
        scoped_process_continuation: Option<PreparedSandboxContinuation>,
        web_approval_binding: Option<crate::retrieval::admission::WebApprovalBinding>,
    ) -> Result<RegisteredToolExecutionResult> {
        let _tool_phase = match &turn_context {
            Some(context) => Some(context.enter_phase(TurnPhase::Tool)?),
            None => None,
        };
        let mut next_sequence_no = sequence_start;
        let mut pending_task_transitions = Vec::new();
        let consumed_before = self
            .deps
            .budget
            .get_budget_usage(BudgetUsageQuery::session(&session.session_id.0.to_string()))
            .await?
            .consumed_tool_units;
        if !self
            .deps
            .session_tool_budget_limit
            .allows(consumed_before, policy_decision.estimated_tool_units)
        {
            let transition = self.mark_tool_failed(
                &session.session_id,
                executing_task,
                "tool budget exceeded".to_owned(),
                &mut next_sequence_no,
            );
            return Ok(RegisteredToolExecutionResult::Failed(
                self.tool_failure_outcome("budget exceeded for session", vec![transition]),
            ));
        }

        let Some(tool_spec) = self
            .resolve_registered_tool(
                &session,
                &tool_prompt.requested_tool_name,
                turn_context.as_ref(),
            )
            .await?
        else {
            let transition = self.mark_tool_failed(
                &session.session_id,
                executing_task,
                "policy allowed missing tool registration".to_owned(),
                &mut next_sequence_no,
            );
            return Ok(RegisteredToolExecutionResult::Failed(
                self.tool_failure_outcome(
                    format!(
                        "registered policy allowed unsupported tool: {}",
                        tool_prompt.requested_tool_name
                    ),
                    vec![transition],
                ),
            ));
        };
        let tool_metadata = tool_metadata_for_event(Some(&tool_spec));

        let sandbox_profile = self
            .deps
            .sandbox_profiles
            .get_sandbox_profile(&policy_decision.sandbox_profile_name)
            .await?;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::SandboxProfileSelected,
                serde_json::to_string(&SandboxProfileSelectedPayload {
                    task_id: executing_task.task_id.0.to_string(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    sandbox_profile_name: sandbox_profile.name.clone(),
                    required_sandbox_capabilities: tool_metadata
                        .required_sandbox_capabilities
                        .clone(),
                    tool_permission_level: tool_metadata.permission_level.clone(),
                    tool_toolset: tool_metadata.toolset.clone(),
                })?,
            )
            .await?;

        let tool_call_id = registered_tool_call_id(tool_prompt.provider_tool_call_id.as_deref());
        let now = OffsetDateTime::now_utc();
        let mut tool_call = self
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id,
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: tool_prompt.requested_tool_name,
                input_json: tool_prompt.input_json,
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let waiting_task = executing_task.clone();
        pending_task_transitions.push(self.mark_tool_requested(
            &session.session_id,
            executing_task,
            &mut next_sequence_no,
        ));
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_pre_tool_use().await;
        }
        if let Some(context) = &turn_context {
            context.checkpoint()?;
        }
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    turn_id: waiting_task.turn_id.clone(),
                    tool_name: tool_call.tool_name.clone(),
                })?,
            )
            .await?;

        tool_call.lifecycle_state = ToolCallLifecycleState::Running;
        tool_call.updated_at = OffsetDateTime::now_utc();
        tool_call = self.deps.tool_calls.update_tool_call(tool_call).await?;
        let start_recorded = self
            .deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallStarted,
                crate::retrieval::audit::event_payload(
                    &tool_call,
                    serde_json::to_string(&ToolCallStartedPayload {
                        tool_call_id: tool_call.tool_call_id.0.to_string(),
                        task_id: waiting_task.task_id.0.to_string(),
                        turn_id: waiting_task.turn_id.clone(),
                        tool_name: tool_call.tool_name.clone(),
                    })?,
                    None,
                )?,
            )
            .await;
        if let Err(error) = start_recorded {
            if !crate::retrieval::audit::is_retrieval(&tool_call.tool_name) {
                return Err(error);
            }
            self.complete_failed_tool_call(
                &session.session_id,
                &waiting_task,
                tool_call,
                crate::retrieval::audit::audit_failure(None),
                &mut next_sequence_no,
            )
            .await?;
            pending_task_transitions.push(self.mark_tool_failed(
                &session.session_id,
                waiting_task,
                "retrieval.audit_unavailable".into(),
                &mut next_sequence_no,
            ));
            return Ok(RegisteredToolExecutionResult::Failed(
                self.tool_failure_outcome("retrieval.audit_unavailable", pending_task_transitions),
            ));
        }

        let mcp_mutation_audit_base = if is_mcp_mutation_tool(&tool_spec) {
            mcp_mutation_audit
                .as_ref()
                .map(|audit| {
                    build_mcp_mutation_audit_input(&tool_spec, &tool_call.tool_name, audit)
                })
                .transpose()?
        } else {
            None
        };

        let binding_validation =
            validate_session_tool_binding(&session.authorization_root, &session.working_directory);
        let output_completion_mode = scoped_process_continuation
            .as_ref()
            .map(|continuation| continuation.completion_mode().to_owned());
        let mut scoped_output_candidate = None;
        let (execution_result, discovery_evidence) = if let Err(error) = binding_validation {
            (Err(error), Vec::new())
        } else if tool_call.tool_name == "memory.recall_on_demand" {
            (
                Ok(self
                    .execute_memory_recall_tool(
                        &session.workspace_id,
                        &session.session_id.0.to_string(),
                        &tool_call.input_json,
                    )
                    .await),
                Vec::new(),
            )
        } else if tool_call.tool_name == "skill.recommend" {
            let (result, evidence) = self
                .execute_skill_recommend_tool(&session.session_id, &tool_call.input_json)
                .await;
            (Ok(result), evidence)
        } else if tool_call.tool_name == "skill.preview" {
            let (result, evidence) = self
                .execute_skill_preview_tool(&session.session_id, &tool_call.input_json)
                .await;
            (Ok(result), evidence)
        } else if let Some(continuation) = scoped_process_continuation {
            (
                self.execute_scoped_process_continuation_with_cleanup(
                    &tool_spec,
                    continuation,
                    turn_context.as_ref(),
                )
                .await
                .map(|(result, candidate)| {
                    scoped_output_candidate = candidate;
                    result
                }),
                Vec::new(),
            )
        } else if tool_call.tool_name == "native.shell.run" {
            // M5 accepts shell execution only through SandboxProcessBridge with a
            // typed M3 authority. The public ToolRuntime handoff arrives in M6.
            (
                Err(anyhow!("approval.execution_admission_denied")),
                Vec::new(),
            )
        } else if tool_spec.backend == ToolBackend::McpStdio {
            let result = async {
                let context = trusted_mcp_process_session_context(
                    &tool_call.tool_name,
                    &session.workspace_id,
                    &session.session_id.0.to_string(),
                )?;
                let bridge = self
                    .deps
                    .sandbox_process_bridge
                    .as_ref()
                    .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
                if tool_call.tool_name.ends_with(".__disconnect") {
                    bridge.close_mcp_server(&context).await?;
                    return Ok(ToolExecutionResult::succeeded("{\"state\":\"closed\"}"));
                }
                let (config, trust) = self
                    .stdio_config(&session.workspace_id, &context.server_id)
                    .await?;
                let descriptor = crate::app::mcp_stdio_admission::descriptor(
                    &config,
                    &trust,
                    &session.authorization_root,
                )?;
                let raw_name = tool_call
                    .tool_name
                    .strip_prefix(&format!("mcp.{}.", context.server_id))
                    .unwrap();
                bridge
                    .invoke_mcp_stdio_tool(
                        &context,
                        &descriptor.digest,
                        raw_name,
                        &tool_call.input_json,
                        &config,
                    )
                    .await
            };
            let result = if let Some(turn) = &turn_context {
                let cancellation = turn.cancellation_token();
                tokio::select! { result = result => result, _ = cancellation.cancelled() => {
                    if let Some(bridge) = &self.deps.sandbox_process_bridge { bridge.close_application_mcp_sessions(&session.session_id.0.to_string()).await?; }
                    Err(anyhow!("turn.cancelled"))
                } }
            } else {
                result.await
            };
            (result, Vec::new())
        } else if process_backend_requires_v0200_authority(&tool_spec.backend) {
            (
                Err(anyhow!("approval.execution_admission_denied")),
                Vec::new(),
            )
        } else {
            let request = ToolExecutionRequest {
                tool_name: tool_call.tool_name.clone(),
                input_json: tool_call.input_json.clone(),
                context: ToolExecutionContext {
                    workspace_id: session.workspace_id.clone(),
                    session_id: session.session_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    authorization_root: session.authorization_root.clone(),
                    working_directory: session.working_directory.clone(),
                    sandbox_profile,
                },
                backend: Some(tool_spec.backend.clone()),
            };
            if matches!(
                request.tool_name.as_str(),
                "native.web.search"
                    | "native.web.fetch"
                    | "knowledge.search"
                    | "knowledge.fetch"
                    | "knowledge.feedback"
                    | "knowledge.usage_report"
                    | "native.history.search"
                    | "native.history.read"
            ) {
                (
                    self.deps
                        .retrieval
                        .execute_retrieval_tool(
                            request,
                            &tool_call.tool_call_id.0.to_string(),
                            web_approval_binding.as_ref(),
                            turn_context.as_ref(),
                            &format!(
                                "{:x}",
                                Sha256::digest(serde_json::to_vec(&policy_decision)?)
                            ),
                        )
                        .await,
                    Vec::new(),
                )
            } else {
                let safety = self.deps.executor.cancellation_safety(&request);
                match &turn_context {
                    Some(context) => (
                        await_tool_execution(
                            context,
                            safety,
                            self.deps.executor.execute_tool(request),
                        )
                        .await,
                        Vec::new(),
                    ),
                    None => (self.deps.executor.execute_tool(request).await, Vec::new()),
                }
            }
        };
        if turn_context
            .as_ref()
            .is_some_and(TurnExecutionContext::is_cancelled)
        {
            let reason = execution_result
                .as_ref()
                .err()
                .map(ToString::to_string)
                .unwrap_or_else(|| "turn.cancelled".to_owned());
            if let Ok(result) = &execution_result {
                self.rollback_retrieval_result(&session, &tool_call, &result.output_json);
            }
            self.complete_cancelled_tool_call(
                &session.session_id,
                &waiting_task,
                tool_call,
                &reason,
                execution_result
                    .as_ref()
                    .ok()
                    .map(|r| r.output_json.as_str()),
                &mut next_sequence_no,
            )
            .await?;
            return Err(anyhow!("turn.cancelled"));
        }
        for record in discovery_evidence {
            self.deps
                .journal
                .append(
                    &session.session_id,
                    &mut next_sequence_no,
                    record.event_kind,
                    record.payload_json,
                )
                .await?;
        }
        let mut output_waiting_approval = None;
        let execution_result = match (execution_result, scoped_output_candidate) {
            (Ok(result), Some(candidate))
                if tool_execution_failure_message(&tool_call.tool_name, &result).is_none() =>
            {
                match self
                    .admit_brokered_output(
                        &session,
                        &waiting_task,
                        &tool_call.tool_call_id.0.to_string(),
                        tool_prompt.provider_tool_call_id.as_deref(),
                        output_completion_mode
                            .as_deref()
                            .ok_or_else(|| anyhow!("approval.output.continuation_missing"))?,
                        candidate,
                        turn_context.as_ref(),
                    )
                    .await
                {
                    Ok(ScopedOutputApprovalAdmission::Waiting(snapshot)) => {
                        output_waiting_approval = Some(snapshot);
                        Ok(result)
                    }
                    Ok(ScopedOutputApprovalAdmission::Authorized(request)) => {
                        let bridge = self
                            .deps
                            .sandbox_process_bridge
                            .as_ref()
                            .ok_or_else(|| anyhow!("sandbox.backend_unavailable"))?;
                        bridge
                            .apply_brokered_output(request)
                            .await
                            .map(|_| result)
                            .map_err(anyhow::Error::from)
                    }
                    Err(error) => Err(error),
                }
            }
            (result, _) => result,
        };
        let mut execution = match execution_result {
            Ok(execution) => execution,
            Err(error) => {
                let error_text = error.to_string();
                let output_json = match &mcp_mutation_audit_base {
                    Some(base) => project_mcp_mutation_failure_output(
                        base.clone(),
                        mcp_mutation_reason_code(&error_text),
                        &error_text,
                    )?,
                    None => tool_failed_output_json(error_text.clone()),
                };
                self.complete_failed_tool_call(
                    &session.session_id,
                    &waiting_task,
                    tool_call,
                    output_json,
                    &mut next_sequence_no,
                )
                .await?;
                let mut transitions = pending_task_transitions;
                transitions.push(self.mark_tool_failed(
                    &session.session_id,
                    waiting_task,
                    "tool execution failed".to_owned(),
                    &mut next_sequence_no,
                ));
                return Ok(RegisteredToolExecutionResult::Failed(
                    self.tool_failure_outcome(error_text, transitions),
                ));
            }
        };

        if let Some(base) = &mcp_mutation_audit_base {
            execution.output_json =
                project_mcp_mutation_success_output(&execution.output_json, base.clone())?;
        }

        if let Some(mut error_message) =
            tool_execution_failure_message(&tool_call.tool_name, &execution)
        {
            let failure_output = match &mcp_mutation_audit_base {
                Some(base) => project_mcp_mutation_failure_output(
                    base.clone(),
                    mcp_mutation_reason_code(&error_message),
                    &error_message,
                )?,
                None => tool_failed_output_json_with_evidence(
                    error_message.clone(),
                    &execution.output_json,
                ),
            };
            let failed_receipt = self
                .complete_failed_tool_call(
                    &session.session_id,
                    &waiting_task,
                    tool_call.clone(),
                    failure_output,
                    &mut next_sequence_no,
                )
                .await;
            let failure_reason = if let Err(error) = failed_receipt {
                if !crate::retrieval::audit::is_retrieval(&tool_call.tool_name) {
                    return Err(error);
                }
                self.rollback_retrieval_result(&session, &tool_call, &execution.output_json);
                let mut failed = tool_call;
                failed.lifecycle_state = ToolCallLifecycleState::Failed;
                error_message = "retrieval.audit_unavailable".into();
                failed.output_json = Some(tool_failed_output_json_with_evidence(
                    error_message.clone(),
                    &crate::retrieval::audit::audit_failure(Some(&execution.output_json)),
                ));
                failed.updated_at = OffsetDateTime::now_utc();
                self.deps.tool_calls.update_tool_call(failed).await?;
                error_message.clone()
            } else {
                "tool execution failed".to_owned()
            };
            pending_task_transitions.push(self.mark_tool_failed(
                &session.session_id,
                waiting_task,
                failure_reason,
                &mut next_sequence_no,
            ));
            return Ok(RegisteredToolExecutionResult::Failed(
                self.tool_failure_outcome(error_message, pending_task_transitions),
            ));
        }

        if let Some(snapshot) = output_waiting_approval {
            let process_tool_name = tool_call.tool_name.clone();
            persist_pending_output_tool_call(
                self.deps.tool_calls.as_ref(),
                tool_call,
                execution.output_json,
            )
            .await?;
            if let Some(side_effects) = &self.deps.side_effects {
                side_effects.on_post_tool_use().await;
            }
            let charge = BudgetChargeRecord {
                budget_charge_id: BudgetChargeId(Uuid::new_v4()),
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: waiting_task.task_id.0.to_string(),
                tool_name: process_tool_name.clone(),
                tool_units: policy_decision.estimated_tool_units,
                created_at: OffsetDateTime::now_utc(),
            };
            self.deps.budget.record_budget_charge(charge).await?;
            self.deps
                .journal
                .append(
                    &session.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::BudgetCharged,
                    serde_json::to_string(&BudgetChargedPayload {
                        task_id: waiting_task.task_id.0.to_string(),
                        tool_name: process_tool_name,
                        tool_units: policy_decision.estimated_tool_units,
                        consumed_tool_units: consumed_before + policy_decision.estimated_tool_units,
                        tool_toolset: tool_metadata.toolset.clone(),
                        tool_source: tool_metadata.source.clone(),
                        default_compaction_rule: tool_metadata.default_compaction_rule.clone(),
                    })?,
                )
                .await?;
            let outcome = self
                .deps
                .approvals
                .request_scoped_process_approval(ScopedProcessApprovalRequest {
                    session,
                    task: waiting_task,
                    request_id: snapshot.request_id,
                    tool_call_id: snapshot.tool_call_id,
                    tool_name: crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME.to_owned(),
                    command: None,
                    sequence_start: next_sequence_no,
                })
                .await?;
            return match outcome {
                PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                    Ok(RegisteredToolExecutionResult::WaitingApproval(approval))
                }
                PolicyToolApprovalOutcome::RememberedApproved { .. } => {
                    Err(anyhow!("approval.scoped_remembered_authority_forbidden"))
                }
            };
        }

        tool_call.lifecycle_state = ToolCallLifecycleState::Succeeded;
        tool_call.output_json = Some(execution.output_json.clone());
        tool_call.updated_at = OffsetDateTime::now_utc();
        let tool_call = match self
            .deps
            .tool_calls
            .update_tool_call(tool_call.clone())
            .await
        {
            Ok(stored) => stored,
            Err(error) if crate::retrieval::audit::is_retrieval(&tool_call.tool_name) => {
                self.rollback_retrieval_result(&session, &tool_call, &execution.output_json);
                tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
                tool_call.output_json = Some(tool_failed_output_json_with_evidence(
                    "retrieval.persistence_unavailable",
                    &execution.output_json,
                ));
                self.deps.tool_calls.update_tool_call(tool_call).await?;
                pending_task_transitions.push(self.mark_tool_failed(
                    &session.session_id,
                    waiting_task,
                    "retrieval.persistence_unavailable".into(),
                    &mut next_sequence_no,
                ));
                let _ = error;
                return Ok(RegisteredToolExecutionResult::Failed(
                    self.tool_failure_outcome(
                        "retrieval.persistence_unavailable",
                        pending_task_transitions,
                    ),
                ));
            }
            Err(error) => return Err(error),
        };
        let output_json = execution.output_json.clone();
        let completed_recorded = self
            .deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                crate::retrieval::audit::event_payload(
                    &tool_call,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: tool_call.tool_call_id.0.to_string(),
                        task_id: waiting_task.task_id.0.to_string(),
                        turn_id: waiting_task.turn_id.clone(),
                        tool_name: tool_call.tool_name.clone(),
                        outcome: tool_call.lifecycle_state.as_str().to_owned(),
                        output_projection_json: Some(tool_event_output_projection(&output_json)),
                        output_json,
                    })?,
                    Some(&execution.output_json),
                )?,
            )
            .await;
        if let Err(error) = completed_recorded {
            if !crate::retrieval::audit::is_retrieval(&tool_call.tool_name) {
                return Err(error);
            }
            self.rollback_retrieval_result(&session, &tool_call, &execution.output_json);
            let mut failed = tool_call;
            failed.lifecycle_state = ToolCallLifecycleState::Failed;
            failed.output_json = Some(crate::retrieval::audit::audit_failure(Some(
                &execution.output_json,
            )));
            failed.updated_at = OffsetDateTime::now_utc();
            self.deps.tool_calls.update_tool_call(failed).await?;
            pending_task_transitions.push(self.mark_tool_failed(
                &session.session_id,
                waiting_task,
                "retrieval.audit_unavailable".into(),
                &mut next_sequence_no,
            ));
            return Ok(RegisteredToolExecutionResult::Failed(
                self.tool_failure_outcome("retrieval.audit_unavailable", pending_task_transitions),
            ));
        }
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }

        let charge = BudgetChargeRecord {
            budget_charge_id: BudgetChargeId(Uuid::new_v4()),
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: waiting_task.task_id.0.to_string(),
            tool_name: tool_call.tool_name.clone(),
            tool_units: policy_decision.estimated_tool_units,
            created_at: OffsetDateTime::now_utc(),
        };
        self.deps.budget.record_budget_charge(charge).await?;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::BudgetCharged,
                serde_json::to_string(&BudgetChargedPayload {
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: tool_call.tool_name.clone(),
                    tool_units: policy_decision.estimated_tool_units,
                    consumed_tool_units: consumed_before + policy_decision.estimated_tool_units,
                    tool_toolset: tool_metadata.toolset.clone(),
                    tool_source: tool_metadata.source.clone(),
                    default_compaction_rule: tool_metadata.default_compaction_rule.clone(),
                })?,
            )
            .await?;

        self.deps.retrieval.delivered_knowledge_result(
            &session,
            &waiting_task,
            &tool_call.tool_name,
            &tool_call.input_json,
            tool_prompt
                .provider_tool_call_id
                .as_deref()
                .unwrap_or(&tool_call.tool_call_id.0.to_string()),
            &execution.output_json,
        );
        Ok(RegisteredToolExecutionResult::Executed(
            RegisteredToolExecutionOutcome {
                task: waiting_task,
                tool_result_message: ModelMessage::tool(
                    tool_prompt
                        .provider_tool_call_id
                        .unwrap_or_else(|| tool_call.tool_call_id.0.to_string()),
                    Some(tool_call.tool_name.clone()),
                    execution.output_json,
                ),
                next_sequence_no,
                pending_task_transitions,
                recommended_task_transition: Some(
                    TaskTransitionRecommendation::tool_execution_finished(),
                ),
                is_unknown_or_invisible_reject: false,
            },
        ))
    }

    async fn execute_memory_recall_tool(
        &self,
        workspace_id: &str,
        session_id: &str,
        input_json: &str,
    ) -> ToolExecutionResult {
        let projection = match serde_json::from_str::<MemoryRecallToolArguments>(input_json) {
            Ok(arguments) => self
                .deps
                .memory_recall
                .recall_memory_on_demand(MemoryOnDemandRecallInput {
                    workspace_id: workspace_id.to_owned(),
                    session_id: Some(session_id.to_owned()),
                    query_text: arguments.query_text,
                    scopes: arguments.scopes,
                    limit: arguments.limit,
                    min_score: arguments.min_score,
                    char_budget: arguments.char_budget,
                })
                .await
                .unwrap_or_else(|_| degraded_memory_recall_projection("service_unavailable")),
            Err(_) => degraded_memory_recall_projection("validation_failed"),
        };
        ToolExecutionResult::succeeded(
            serde_json::to_string(&projection).unwrap_or_else(|_| {
                r#"{"state":"degraded","reason":"serialization_failed","summary":null,"citations":[],"rendered_chars":0}"#.to_owned()
            }),
        )
    }

    async fn execute_skill_recommend_tool(
        &self,
        session_id: &zen_agent_domain::SessionId,
        input_json: &str,
    ) -> (
        ToolExecutionResult,
        Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) {
        let arguments = match serde_json::from_str::<SkillRecommendToolArguments>(input_json) {
            Ok(arguments) => arguments,
            Err(_) => {
                return (
                    degraded_skill_discovery_result(
                        "skill.recommend",
                        "skill.discovery.validation_failed",
                    ),
                    Vec::new(),
                )
            }
        };
        match self
            .deps
            .skill_discovery
            .recommend_skills_for_session(crate::SessionSkillRecommendationRequest {
                session_id: session_id.clone(),
                query_text: arguments.query_text,
                limit: arguments.limit,
            })
            .await
        {
            Ok(execution) => {
                let mut value = serde_json::to_value(&execution.snapshot)
                    .unwrap_or_else(|_| serde_json::json!({}));
                if let Some(object) = value.as_object_mut() {
                    object.insert(
                        "contract_kind".to_owned(),
                        serde_json::Value::String("skill_recommendation".to_owned()),
                    );
                }
                let output = serde_json::to_string(&value).unwrap_or_default();
                if output.len() > crate::MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES {
                    return (
                        degraded_skill_discovery_result(
                            "skill.recommend",
                            "skill.discovery.output_too_large",
                        ),
                        Vec::new(),
                    );
                }
                (ToolExecutionResult::succeeded(output), execution.evidence)
            }
            Err(_) => (
                degraded_skill_discovery_result(
                    "skill.recommend",
                    "skill.discovery.service_unavailable",
                ),
                Vec::new(),
            ),
        }
    }

    async fn execute_skill_preview_tool(
        &self,
        session_id: &zen_agent_domain::SessionId,
        input_json: &str,
    ) -> (
        ToolExecutionResult,
        Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) {
        let arguments = match serde_json::from_str::<SkillPreviewToolArguments>(input_json) {
            Ok(arguments) => arguments,
            Err(_) => {
                return (
                    degraded_skill_discovery_result(
                        "skill.preview",
                        "skill.discovery.validation_failed",
                    ),
                    Vec::new(),
                )
            }
        };
        match self
            .deps
            .skill_discovery
            .preview_skill_for_session(crate::PreviewSkillForSessionRequest {
                session_id: session_id.0.to_string(),
                skill_name: arguments.skill_name,
                intent_summary: arguments.intent_summary,
            })
            .await
        {
            Ok(execution) => match crate::project_skill_preview_tool_json(&execution.snapshot) {
                Ok(output) => (ToolExecutionResult::succeeded(output), execution.evidence),
                Err(_) => (
                    degraded_skill_discovery_result(
                        "skill.preview",
                        "skill.discovery.unsafe_projection",
                    ),
                    Vec::new(),
                ),
            },
            Err(error) => (
                degraded_skill_discovery_result("skill.preview", error.reason_code()),
                Vec::new(),
            ),
        }
    }

    async fn persist_invalid_model_tool_call(
        &self,
        input: ExecuteToolCallInput,
        error_message: &str,
    ) -> Result<Vec<ToolTaskTransitionIntent>> {
        let mut pending_task_transitions = Vec::new();
        let now = OffsetDateTime::now_utc();
        let mut stored_tool_call = self
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: input.task.task_id.clone(),
                session_id: input.session.session_id.clone(),
                tool_name: input.tool_call.tool_name,
                input_json: input.tool_call.arguments_json,
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let waiting_task = input.task.clone();
        pending_task_transitions.push(self.mark_tool_requested_without_runtime_event(input.task));
        let mut next_sequence_no = input.sequence_start;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: stored_tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    turn_id: waiting_task.turn_id.clone(),
                    tool_name: stored_tool_call.tool_name.clone(),
                })?,
            )
            .await?;

        stored_tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
        stored_tool_call.output_json =
            Some(serde_json::json!({ "error": error_message }).to_string());
        stored_tool_call.updated_at = OffsetDateTime::now_utc();
        let failed_tool_call = self
            .deps
            .tool_calls
            .update_tool_call(stored_tool_call)
            .await?;
        let output_json = failed_tool_call.output_json.clone().unwrap_or_default();
        let output_projection_json = Some(tool_event_output_projection(&output_json));
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                crate::retrieval::audit::event_payload(
                    &failed_tool_call,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                        task_id: waiting_task.task_id.0.to_string(),
                        turn_id: waiting_task.turn_id.clone(),
                        tool_name: failed_tool_call.tool_name.clone(),
                        outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                        output_json: output_json.clone(),
                        output_projection_json,
                    })?,
                    Some(&output_json),
                )?,
            )
            .await?;
        pending_task_transitions.push(self.mark_tool_failed(
            &input.session.session_id,
            waiting_task,
            error_message.to_owned(),
            &mut next_sequence_no,
        ));
        Ok(pending_task_transitions)
    }

    async fn persist_unknown_or_invisible_tool_reject(
        &self,
        turn_context: crate::session::cancellation::TurnExecutionContext,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        model_tool_call: ModelToolCall,
        sequence_start: i64,
        visible_tool_names: &[String],
        provider_callable_tool_names: &[String],
    ) -> Result<RegisteredToolExecutionOutcome> {
        turn_context.checkpoint()?;
        let provider_tool_call_id = model_tool_call.tool_call_id.clone();
        let tool_call_id = registered_tool_call_id(Some(provider_tool_call_id.as_str()));
        let now = OffsetDateTime::now_utc();
        let mut stored_tool_call = self
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id,
                task_id: executing_task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: model_tool_call.tool_name.clone(),
                input_json: model_tool_call.arguments_json.clone(),
                lifecycle_state: ToolCallLifecycleState::Requested,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let mut next_sequence_no = sequence_start;
        let pending_task_transitions =
            vec![self.mark_tool_requested_without_runtime_event(executing_task.clone())];
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: stored_tool_call.tool_call_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    tool_name: stored_tool_call.tool_name.clone(),
                })?,
            )
            .await?;

        let output_json = build_unknown_or_invisible_tool_result_json(
            &model_tool_call.tool_name,
            visible_tool_names,
            provider_callable_tool_names,
        );
        let message = format!(
            "`{}` is not a visible tool for this turn",
            model_tool_call.tool_name
        );
        let contract_output = tool_runtime_contract_output_json(
            ToolRuntimeContractKind::UnknownOrInvisibleTool,
            "unknown_or_invisible_tool",
            message.clone(),
            "not a visible tool",
            true,
        );
        // Prefer model-facing payload with visible names; keep contract_kind markers.
        let mut merged: serde_json::Value =
            serde_json::from_str(&contract_output).unwrap_or_else(|_| serde_json::json!({}));
        if let Ok(extra) = serde_json::from_str::<serde_json::Value>(&output_json) {
            if let (Some(base), Some(more)) = (merged.as_object_mut(), extra.as_object()) {
                for (key, value) in more {
                    base.insert(key.clone(), value.clone());
                }
            }
        }
        let output_json = merged.to_string();
        stored_tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
        stored_tool_call.output_json = Some(output_json.clone());
        stored_tool_call.updated_at = OffsetDateTime::now_utc();
        let failed_tool_call = self
            .deps
            .tool_calls
            .update_tool_call(stored_tool_call)
            .await?;
        let output_projection_json = Some(tool_event_output_projection(&output_json));
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    turn_id: executing_task.turn_id.clone(),
                    tool_name: failed_tool_call.tool_name.clone(),
                    outcome: ToolRuntimeOutcome::Rejected.as_str().to_owned(),
                    output_json: output_json.clone(),
                    output_projection_json,
                })?,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }
        Ok(RegisteredToolExecutionOutcome {
            task: executing_task,
            tool_result_message: ModelMessage::tool(
                provider_tool_call_id,
                Some(model_tool_call.tool_name),
                output_json,
            ),
            next_sequence_no,
            pending_task_transitions,
            recommended_task_transition: Some(
                TaskTransitionRecommendation::tool_execution_finished(),
            ),
            is_unknown_or_invisible_reject: true,
        })
    }

    async fn append_non_executed_tool_outcome(
        &self,
        session_id: &zen_agent_domain::SessionId,
        next_sequence_no: &mut i64,
        task_id: &zen_agent_domain::TaskId,
        turn_id: &str,
        tool_name: String,
        outcome: ToolRuntimeOutcome,
        contract_kind: ToolRuntimeContractKind,
        error: impl Into<String>,
        message: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<()> {
        let output_json =
            tool_runtime_contract_output_json(contract_kind, error, message, reason, true);
        let output_projection_json = Some(tool_event_output_projection(&output_json));
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: format!("{}-{}", contract_kind.as_str(), Uuid::new_v4()),
                    task_id: task_id.0.to_string(),
                    turn_id: turn_id.to_owned(),
                    tool_name,
                    outcome: outcome.as_str().to_owned(),
                    output_json,
                    output_projection_json,
                })?,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }
        Ok(())
    }

    fn rollback_retrieval_result(
        &self,
        session: &zen_agent_domain::SessionRecord,
        tool_call: &ToolCallRecord,
        output: &str,
    ) {
        self.deps.retrieval.rollback_result(
            &ToolExecutionContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: tool_call.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                working_directory: session.working_directory.clone(),
                sandbox_profile: zen_agent_domain::SandboxProfile::web_retrieval(),
            },
            &tool_call.tool_name,
            &tool_call.input_json,
            output,
        );
    }

    async fn complete_failed_tool_call(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: &zen_agent_domain::TaskRecord,
        mut tool_call: ToolCallRecord,
        output_json: String,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
        tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
        tool_call.output_json = Some(output_json);
        tool_call.updated_at = OffsetDateTime::now_utc();
        let failed_tool_call = self.deps.tool_calls.update_tool_call(tool_call).await?;
        let output_json = failed_tool_call.output_json.clone().unwrap_or_default();
        let output_projection_json = Some(tool_event_output_projection(&output_json));
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                crate::retrieval::audit::event_payload(
                    &failed_tool_call,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                        task_id: task.task_id.0.to_string(),
                        turn_id: task.turn_id.clone(),
                        tool_name: failed_tool_call.tool_name.clone(),
                        outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                        output_json: output_json.clone(),
                        output_projection_json,
                    })?,
                    Some(&output_json),
                )?,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }
        Ok(())
    }

    async fn complete_cancelled_tool_call(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: &zen_agent_domain::TaskRecord,
        mut tool_call: ToolCallRecord,
        reason: &str,
        evidence_output: Option<&str>,
        next_sequence_no: &mut i64,
    ) -> Result<()> {
        tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
        tool_call.output_json = Some(evidence_output.map_or_else(
            || tool_failed_output_json(reason.to_owned()),
            |output| tool_failed_output_json_with_evidence(reason.to_owned(), output),
        ));
        tool_call.updated_at = OffsetDateTime::now_utc();
        let failed_tool_call = self.deps.tool_calls.update_tool_call(tool_call).await?;
        let output_json = failed_tool_call.output_json.clone().unwrap_or_default();
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::ToolCallFailed,
                crate::retrieval::audit::event_payload(
                    &failed_tool_call,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                        task_id: task.task_id.0.to_string(),
                        turn_id: task.turn_id.clone(),
                        tool_name: failed_tool_call.tool_name.clone(),
                        outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                        output_json: output_json.clone(),
                        output_projection_json: None,
                    })?,
                    Some(&output_json),
                )?,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }
        Ok(())
    }

    fn mark_task_failed(
        &self,
        task: zen_agent_domain::TaskRecord,
        reason: String,
    ) -> ToolTaskTransitionIntent {
        ToolTaskTransitionIntent::MarkTaskFailed { task, reason }
    }

    fn mark_tool_requested_without_runtime_event(
        &self,
        task: zen_agent_domain::TaskRecord,
    ) -> ToolTaskTransitionIntent {
        ToolTaskTransitionIntent::MarkToolRequestedWithoutRuntimeEvent { task }
    }

    fn mark_tool_requested(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: zen_agent_domain::TaskRecord,
        next_sequence_no: &mut i64,
    ) -> ToolTaskTransitionIntent {
        let reserved_sequence_no = *next_sequence_no;
        *next_sequence_no += 1;
        ToolTaskTransitionIntent::MarkToolRequested {
            session_id: session_id.clone(),
            task,
            next_sequence_no: reserved_sequence_no,
        }
    }

    fn mark_tool_failed(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: zen_agent_domain::TaskRecord,
        reason: String,
        next_sequence_no: &mut i64,
    ) -> ToolTaskTransitionIntent {
        let reserved_sequence_no = *next_sequence_no;
        *next_sequence_no += 1;
        ToolTaskTransitionIntent::MarkToolFailed {
            session_id: session_id.clone(),
            task,
            reason,
            next_sequence_no: reserved_sequence_no,
        }
    }

    fn tool_failure_outcome(
        &self,
        message: impl Into<String>,
        transitions: Vec<ToolTaskTransitionIntent>,
    ) -> ToolCallFailureOutcome {
        ToolCallFailureOutcome::new(message, transitions)
    }

    fn tool_execution_result_to_call_outcome(
        &self,
        result: RegisteredToolExecutionResult,
    ) -> ToolCallExecutionOutcome {
        match result {
            RegisteredToolExecutionResult::Executed(outcome) => {
                ToolCallExecutionOutcome::Completed(RegisteredToolCallAppOutcome::Executed(outcome))
            }
            RegisteredToolExecutionResult::WaitingApproval(approval) => {
                ToolCallExecutionOutcome::Completed(RegisteredToolCallAppOutcome::WaitingApproval(
                    approval,
                ))
            }
            RegisteredToolExecutionResult::Failed(failure) => {
                ToolCallExecutionOutcome::Failed(failure)
            }
        }
    }

    fn build_session_local_ecosystem_snapshot(
        tool_diagnostics: &ToolDiagnosticsSnapshot,
    ) -> LocalEcosystemSnapshot {
        build_local_ecosystem_snapshot(LocalEcosystemBuildInput {
            sources: tool_diagnostics
                .executable_sources
                .iter()
                .map(|source| EcosystemSourceProjectionInput {
                    source_id: source.source_id.clone(),
                    display_name: source.display_name.clone(),
                    source_kind: source.source_kind.clone(),
                    state: source
                        .lifecycle_state
                        .clone()
                        .unwrap_or_else(|| source.state.clone()),
                    reason_code: source
                        .latest_lifecycle_reason_code
                        .clone()
                        .unwrap_or_else(|| source.reason_code.clone()),
                    trust_state: source.trust_policy_ref.clone(),
                    credential_refs: source.required_env_names.clone(),
                    lifecycle_state: source.lifecycle_state.clone(),
                    recoverable: source.recoverable,
                    rollback_posture: Some(source.rollback_posture.clone()),
                    latest_evidence: source.latest_lifecycle_reason_code.clone(),
                    next_action: source.next_action.clone(),
                })
                .collect(),
            tools: tool_diagnostics
                .tools
                .iter()
                .map(|tool| EcosystemToolProjectionInput {
                    tool_name: tool.name.clone(),
                    source_id: tool.source.clone(),
                    model_visible: tool.model_visible,
                    reason_code: tool.visibility_reason_code.clone(),
                    requires_approval: tool.requires_approval_hint,
                    required_sandbox_capabilities: tool.required_sandbox_capabilities.clone(),
                })
                .collect(),
        })
    }
}

fn process_backend_requires_v0200_authority(backend: &ToolBackend) -> bool {
    matches!(
        backend,
        ToolBackend::LocalSkillExecutable
            | ToolBackend::LocalPluginExecutable
            | ToolBackend::McpStdio
    )
}

fn trusted_mcp_process_session_context(
    normalized_tool_name: &str,
    workspace_id: &str,
    application_session_id: &str,
) -> Result<McpProcessSessionContext> {
    let (server_id, _) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
    McpProcessSessionContext::new(server_id, workspace_id, application_session_id)
        .map_err(|error| anyhow!(error.reason_code().to_owned()))
}

struct McpMutationApprovalMetadata {
    input_json: String,
    binding_digest: String,
    preview_summary_json: String,
    input_digest: String,
    expires_at: String,
}

#[derive(Debug, Clone)]
struct McpMutationExecutionAuditContext {
    approval_request_id: String,
    approval_binding_digest: String,
    preview_summary_json: String,
    input_digest: String,
    rollback_hint: Option<String>,
}

fn registered_tool_call_id(provider_tool_call_id: Option<&str>) -> ToolCallId {
    ToolCallId(
        provider_tool_call_id
            .and_then(|value| Uuid::parse_str(value).ok())
            .unwrap_or_else(Uuid::new_v4),
    )
}

async fn persist_pending_output_tool_call(
    store: &dyn ToolCallStorePort,
    mut tool_call: ToolCallRecord,
    output_json: String,
) -> Result<ToolCallRecord> {
    anyhow::ensure!(
        tool_call.lifecycle_state == ToolCallLifecycleState::Running
            && tool_call.output_json.is_none(),
        "approval.output.process_call_not_running"
    );
    tool_call.output_json = Some(output_json);
    tool_call.updated_at = OffsetDateTime::now_utc();
    store.update_tool_call(tool_call).await
}

fn build_unknown_or_invisible_tool_result_json(
    requested_name: &str,
    visible_tool_names: &[String],
    provider_callable_tool_names: &[String],
) -> String {
    let (names, remainder) = if visible_tool_names.len() > VISIBLE_TOOL_NAME_LIST_CAP {
        (
            &visible_tool_names[..VISIBLE_TOOL_NAME_LIST_CAP],
            visible_tool_names.len() - VISIBLE_TOOL_NAME_LIST_CAP,
        )
    } else {
        (visible_tool_names, 0)
    };
    let (callable_names, callable_remainder) =
        if provider_callable_tool_names.len() > VISIBLE_TOOL_NAME_LIST_CAP {
            (
                &provider_callable_tool_names[..VISIBLE_TOOL_NAME_LIST_CAP],
                provider_callable_tool_names.len() - VISIBLE_TOOL_NAME_LIST_CAP,
            )
        } else {
            (provider_callable_tool_names, 0)
        };
    let (suggested, suggested_remainder, did_you_mean) =
        suggested_exact_tool_names(requested_name, provider_callable_tool_names);

    let mut message = format!(
        "`{requested_name}` is not a visible tool for this turn. Call a tool using an exact name from callable_tool_names. Do not use toolset labels or prefixes as tool names."
    );
    if !suggested.is_empty() {
        message.push_str(" Prefer one of suggested_exact_names.");
    }
    if did_you_mean.is_some() {
        message.push_str(
            " If did_you_mean is set, emit that exact name on the next tool call; the runtime will not auto-rename.",
        );
    }

    let mut body = serde_json::json!({
        "error": "unknown_or_invisible_tool",
        "message": message,
        "requested_tool_name": requested_name,
        "visible_tool_names": names,
        "visible_tool_names_remainder": remainder,
        "callable_tool_names": callable_names,
        "callable_tool_names_remainder": callable_remainder,
        "suggested_exact_names": suggested,
        "suggested_exact_names_remainder": suggested_remainder,
        "contract_kind": "unknown_or_invisible_tool"
    });
    if let Some(name) = did_you_mean {
        body["did_you_mean"] = serde_json::Value::String(name);
    }
    body.to_string()
}

fn is_mcp_mutation_tool(tool: &ToolSpec) -> bool {
    tool.source == ToolSource::Mcp && tool.permission_level != ToolPermissionLevel::Read
}

fn enrich_mcp_mutation_audit_context(
    mut context: McpMutationExecutionAuditContext,
    input_json: &str,
) -> Result<McpMutationExecutionAuditContext> {
    if let Some(digest) = serde_json::from_str::<serde_json::Value>(input_json)
        .ok()
        .and_then(|value| {
            value
                .get("mcp_preview")
                .and_then(|item| item.get("input_digest"))
                .and_then(|item| item.as_str())
                .map(str::to_owned)
        })
    {
        context.input_digest = digest;
    }
    let sanitized = redact_mcp_mutation_input(input_json)?;
    let preview = build_mcp_mutation_preview(&serde_json::to_string(&sanitized)?)?;
    context.preview_summary_json = preview.summary_json;
    context.rollback_hint = preview.rollback_hint;
    Ok(context)
}

fn build_mcp_mutation_audit_input(
    tool_spec: &ToolSpec,
    tool_name: &str,
    audit: &McpMutationExecutionAuditContext,
) -> Result<McpMutationAuditInput> {
    Ok(McpMutationAuditInput {
        approval_request_id: Some(audit.approval_request_id.clone()),
        approval_binding_digest: audit.approval_binding_digest.clone(),
        risk_class: mcp_mutation_risk_class(tool_spec.permission_level.clone()).to_owned(),
        scope_summary: extract_mcp_mutation_scope_summary(&audit.preview_summary_json),
        result_category: String::new(),
        rollback_hint: audit.rollback_hint.clone(),
        normalized_tool_name: tool_name.to_owned(),
        server_id: None,
        input_digest: if audit.input_digest.is_empty() {
            None
        } else {
            Some(audit.input_digest.clone())
        },
        reason_code: None,
        message: None,
        original_bytes: None,
        returned_bytes: None,
        truncated: None,
    })
}

fn mcp_mutation_reason_code(error: &str) -> &str {
    error
        .split_whitespace()
        .find(|token| token.starts_with("mcp.tool."))
        .unwrap_or("tool_failed")
}

fn build_mcp_mutation_approval_metadata(
    workspace_id: &str,
    normalized_tool_name: &str,
    input_json: &str,
) -> Result<McpMutationApprovalMetadata> {
    let sanitized_input = redact_mcp_mutation_input(input_json)?;
    let sanitized_input_json = serde_json::to_string(&sanitized_input)?;
    let preview = build_mcp_mutation_preview(&sanitized_input_json)?;
    let mut execution_input = match sanitized_input {
        serde_json::Value::Object(map) => map,
        _ => return Err(anyhow!("mcp.tool.preview_insufficient")),
    };
    execution_input.insert(
        "mcp_preview".to_owned(),
        serde_json::json!({ "input_digest": preview.input_digest }),
    );
    let input_json = serde_json::to_string(&serde_json::Value::Object(execution_input))?;
    let (server_id, raw_tool_name) = parse_normalized_mcp_tool_name(normalized_tool_name)?;
    let expires_at = OffsetDateTime::now_utc() + time::Duration::minutes(15);
    let binding = McpApprovalBinding::new(McpApprovalBindingInput {
        workspace_id: WorkspaceId(workspace_id.to_owned()),
        server_id: McpServerId::new(server_id)?,
        raw_tool_name,
        canonical_input_digest: preview.input_digest.clone(),
        grant_revision: stable_digest("mcp.mutation.grant.v0.9.2-m3"),
        policy_revision: "static-personal-policy:v0.9.2-m3".to_owned(),
        config_digest: stable_digest("mcp.mutation.config.v0.9.2-m3"),
        catalog_snapshot_digest: stable_digest("mcp.mutation.catalog.v0.9.2-m3"),
        trust_digest: stable_digest("mcp.mutation.trust.v0.9.2-m3"),
        descriptor_digest: stable_digest(normalized_tool_name),
        expires_at,
    })?;
    Ok(McpMutationApprovalMetadata {
        input_json,
        binding_digest: binding.digest().as_str().to_owned(),
        preview_summary_json: preview.summary_json,
        input_digest: preview.input_digest,
        expires_at: format_timestamp_rfc3339(expires_at),
    })
}

fn parse_normalized_mcp_tool_name(tool_name: &str) -> Result<(String, String)> {
    let without_prefix = tool_name
        .strip_prefix("mcp.")
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    let (server_id, raw_tool_name) = without_prefix
        .split_once('.')
        .ok_or_else(|| anyhow!("malformed MCP tool name: {tool_name}"))?;
    Ok((server_id.to_owned(), raw_tool_name.to_owned()))
}

fn stable_digest(value: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(value.as_bytes()))
}

fn format_timestamp_rfc3339(value: OffsetDateTime) -> String {
    value
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| value.unix_timestamp().to_string())
}

fn redact_mcp_mutation_input(input_json: &str) -> Result<serde_json::Value> {
    let value: serde_json::Value =
        serde_json::from_str(input_json).map_err(|_| anyhow!("mcp.tool.preview_insufficient"))?;
    Ok(redact_secret_like_fields(value))
}

fn redact_secret_like_fields(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .filter_map(|(key, value)| {
                    if is_secret_like_key(&key) {
                        None
                    } else {
                        Some((key, redact_secret_like_fields(value)))
                    }
                })
                .collect(),
        ),
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(redact_secret_like_fields).collect())
        }
        other => other,
    }
}

fn is_secret_like_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["token", "secret", "password", "authorization", "raw_body"]
        .iter()
        .any(|needle| key.contains(needle))
}

pub(crate) fn merge_registry_tools_with_snapshot(
    mut registry_tools: Vec<ToolSpec>,
    mut conflicts: Vec<ToolRegistryConflict>,
    projection: crate::mcp::catalog_projection::McpSnapshotRegistryProjection,
) -> (Vec<ToolSpec>, Vec<ToolRegistryConflict>) {
    let registry_names = registry_tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let snapshot_names = projection
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect::<BTreeSet<_>>();
    let cross_conflicts = registry_names
        .intersection(&snapshot_names)
        .cloned()
        .collect::<BTreeSet<_>>();
    for tool_name in &cross_conflicts {
        let mut source_names = registry_tools
            .iter()
            .filter(|tool| tool.name == *tool_name)
            .map(|tool| tool.source.as_str().to_owned())
            .collect::<BTreeSet<_>>();
        source_names.insert("mcp:catalog_snapshot".to_owned());
        conflicts.push(ToolRegistryConflict {
            tool_name: tool_name.clone(),
            source_names: source_names.into_iter().collect(),
            reason: "mcp.catalog.registry_conflict".to_owned(),
        });
    }
    registry_tools.retain(|tool| !cross_conflicts.contains(&tool.name));
    registry_tools.extend(
        projection
            .tools
            .into_iter()
            .filter(|tool| !cross_conflicts.contains(&tool.name)),
    );
    conflicts.extend(projection.conflicts);
    (registry_tools, conflicts)
}

fn find_successful_shell_duplicate<'a>(
    previous_calls: &'a [ToolCallRecord],
    input_json: &str,
) -> Option<&'a ToolCallRecord> {
    let input = serde_json::from_str::<serde_json::Value>(input_json).ok()?;
    let command = input.get("command")?.as_str()?;
    let workspace_files = input
        .get("workspace_files")
        .and_then(serde_json::Value::as_str);
    previous_calls.iter().rev().find(|call| {
        call.tool_name == "native.shell.run"
            && call.lifecycle_state == ToolCallLifecycleState::Succeeded
            && serde_json::from_str::<serde_json::Value>(&call.input_json)
                .ok()
                .is_some_and(|previous_input| {
                    previous_input
                        .get("command")
                        .and_then(serde_json::Value::as_str)
                        == Some(command)
                        && previous_input
                            .get("workspace_files")
                            .and_then(serde_json::Value::as_str)
                            == workspace_files
                })
            && call
                .output_json
                .as_deref()
                .and_then(|output| serde_json::from_str::<serde_json::Value>(output).ok())
                .is_some_and(|output| {
                    output.get("exit_code").and_then(serde_json::Value::as_i64) == Some(0)
                        && output.get("timed_out").and_then(serde_json::Value::as_bool)
                            == Some(false)
                        && output
                            .get("stdout_truncated")
                            .and_then(serde_json::Value::as_bool)
                            == Some(false)
                        && output
                            .get("stderr_truncated")
                            .and_then(serde_json::Value::as_bool)
                            == Some(false)
                })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{ToolBackend, ToolInputSchema};

    #[test]
    fn duplicate_shell_guard_only_matches_completed_successful_command() {
        let now = OffsetDateTime::now_utc();
        let mut prior = ToolCallRecord {
            tool_call_id: ToolCallId(Uuid::new_v4()),
            task_id: TaskId(Uuid::new_v4()),
            session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
            tool_name: "native.shell.run".to_owned(),
            input_json: r#"{"command":"seq 1 100 | python3 guess_number.py"}"#.to_owned(),
            lifecycle_state: ToolCallLifecycleState::Succeeded,
            output_json: Some(r#"{"exit_code":0,"timed_out":false,"stdout_truncated":false,"stderr_truncated":false}"#.to_owned()),
            created_at: now,
            updated_at: now,
        };
        let input = r#"{"command":"seq 1 100 | python3 guess_number.py"}"#;
        assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_some());
        assert!(find_successful_shell_duplicate(
            &[prior.clone()],
            r#"{"command":"seq 1 100 | python3 guess_number.py","workspace_files":"data.csv"}"#
        )
        .is_none());
        assert!(
            find_successful_shell_duplicate(&[prior.clone()], r#"{"command":"echo hi"}"#).is_none()
        );
        prior.output_json = Some(r#"{"exit_code":1,"timed_out":false}"#.to_owned());
        assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_none());
        prior.output_json = Some(r#"{"exit_code":0,"timed_out":true}"#.to_owned());
        assert!(find_successful_shell_duplicate(&[prior.clone()], input).is_none());
        prior.lifecycle_state = ToolCallLifecycleState::Failed;
        assert!(find_successful_shell_duplicate(&[prior], input).is_none());
    }

    #[test]
    fn scoped_process_continuation_uses_live_breaker_epoch() {
        let source = include_str!("tool.rs");
        let marker = "async fn execute_scoped_process_continuation(";
        let start = source
            .find(marker)
            .expect("execute_scoped_process_continuation must exist");
        let body = &source[start..];
        let end = body
            .find("\n    async fn ")
            .or_else(|| body.find("\n    pub("))
            .unwrap_or(body.len().min(start + 4_000));
        let fn_body = &body[..end];
        assert!(
            fn_body.contains("handoff.current_breaker_epoch().await?"),
            "approved process continuation must load the live breaker epoch"
        );
        assert!(
            !fn_body.contains("expected_breaker_epoch: 0"),
            "approved process continuation must not hardcode expected_breaker_epoch: 0"
        );
    }

    #[test]
    fn m5_process_origins_require_typed_authority() {
        for backend in [
            ToolBackend::LocalSkillExecutable,
            ToolBackend::LocalPluginExecutable,
            ToolBackend::McpStdio,
        ] {
            assert!(process_backend_requires_v0200_authority(&backend));
        }
        assert!(!process_backend_requires_v0200_authority(&ToolBackend::Mcp));
        assert!(!process_backend_requires_v0200_authority(
            &ToolBackend::NativeBuiltin,
        ));
    }

    #[test]
    fn mcp_process_session_context_uses_trusted_workspace_and_application_session() {
        let context = trusted_mcp_process_session_context(
            "mcp.docs.search_docs",
            "workspace-trusted",
            "session-trusted",
        )
        .unwrap();

        assert_eq!(context.server_id, "docs");
        assert_eq!(context.workspace_id, "workspace-trusted");
        assert_eq!(context.application_session_id, "session-trusted");
    }

    #[test]
    fn registry_and_snapshot_name_collision_hides_both_tools() {
        let registry_tool = ToolSpec::native(
            "mcp.docs.search_docs",
            "Unexpected registry tool",
            ToolInputSchema::object(Vec::new()),
        );
        let mut snapshot_tool = registry_tool.clone();
        snapshot_tool.source = ToolSource::Mcp;
        snapshot_tool.backend = zen_agent_domain::ToolBackend::Mcp;
        let (tools, conflicts) = merge_registry_tools_with_snapshot(
            vec![registry_tool],
            Vec::new(),
            crate::mcp::catalog_projection::McpSnapshotRegistryProjection {
                tools: vec![snapshot_tool],
                conflicts: Vec::new(),
            },
        );

        assert!(tools.is_empty());
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].tool_name, "mcp.docs.search_docs");
        assert_eq!(conflicts[0].reason, "mcp.catalog.registry_conflict");
    }
}

#[derive(Debug, Deserialize)]
struct MemoryRecallToolArguments {
    query_text: String,
    scopes: Vec<String>,
    limit: usize,
    #[serde(default)]
    min_score: Option<u32>,
    #[serde(default = "default_memory_recall_char_budget")]
    char_budget: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillRecommendToolArguments {
    query_text: String,
    #[serde(default = "default_skill_recommendation_limit")]
    limit: u32,
}

fn default_skill_recommendation_limit() -> u32 {
    5
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillPreviewToolArguments {
    skill_name: String,
    #[serde(default)]
    intent_summary: Option<String>,
}

fn degraded_skill_discovery_result(tool_name: &str, reason_code: &str) -> ToolExecutionResult {
    let contract_kind = if tool_name == "skill.recommend" {
        "skill_recommendation"
    } else {
        "skill_preview"
    };
    ToolExecutionResult::succeeded(
        serde_json::json!({
            "contract_kind": contract_kind,
            "state": "degraded",
            "reason_code": reason_code,
            "next_action": "retry",
        })
        .to_string(),
    )
}

fn default_memory_recall_char_budget() -> usize {
    4096
}

fn degraded_memory_recall_projection(reason: &str) -> MemoryOnDemandRecallProjection {
    MemoryOnDemandRecallProjection {
        state: "degraded".to_owned(),
        reason: reason.to_owned(),
        summary: (reason == "validation_failed").then(|| "Memory recall was not executed: invalid arguments. Retry with nonblank query_text (1..512 characters), nonempty scopes containing only USER, WORKSPACE, or SESSION (case-sensitive), limit 1..20, and optional char_budget 1..8192 and min_score 0..4294967295. SESSION requires a valid current session.".to_owned()),
        citations: Vec::new(),
        rendered_chars: 0,
        adapter_path: "unknown".to_owned(),
        candidate_count: 0,
        scored_count: 0,
        post_min_score_count: 0,
        selected_count: 0,
        zero_match_bucket: None,
        degraded_reason: Some(reason.to_owned()),
        top_result_breakdown: None,
    }
}

#[async_trait]
impl crate::app::contracts::ToolDiagnosticsReader for ToolService {
    async fn read_session_budget_usage(&self, session_id: &str) -> Result<BudgetUsageAppSnapshot> {
        let usage = self
            .deps
            .budget
            .get_budget_usage(BudgetUsageQuery::session(session_id))
            .await?;
        Ok(BudgetUsageAppSnapshot {
            session_id: session_id.to_owned(),
            consumed_tool_units: usage.consumed_tool_units,
            max_tool_units: self
                .deps
                .session_tool_budget_limit
                .enforced_max_tool_units()
                .unwrap_or(u32::MAX),
        })
    }

    async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot> {
        ToolService::inspect_tool_diagnostics(self).await
    }

    async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<ToolDiagnosticsSnapshot> {
        ToolService::inspect_tool_diagnostics_with_mcp_evidence(self, mcp_evidence).await
    }

    async fn inspect_session_tool_ecosystem_diagnostics(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> Result<SessionToolEcosystemDiagnosticsInput> {
        let tool_diagnostics =
            ToolService::inspect_tool_diagnostics_with_mcp_evidence(self, mcp_evidence)
                .await
                .ok();
        let local_ecosystem = tool_diagnostics
            .as_ref()
            .map(ToolService::build_session_local_ecosystem_snapshot);

        Ok(SessionToolEcosystemDiagnosticsInput {
            tool_diagnostics,
            local_ecosystem,
        })
    }
}

#[async_trait]
impl ReadinessToolReader for ToolService {
    async fn inspect_tool_diagnostics(&self) -> Result<ToolDiagnosticsSnapshot> {
        ToolService::inspect_tool_diagnostics(self).await
    }

    fn inspect_tool_readiness_checks(
        &self,
        tool_diagnostics: &ToolDiagnosticsSnapshot,
        requested_tool_name: Option<String>,
    ) -> Vec<ReadinessCheckSnapshot> {
        ToolService::inspect_tool_readiness_checks(self, tool_diagnostics, requested_tool_name)
    }

    async fn inspect_policy_sandbox_budget_readiness_check(
        &self,
        session_id: Option<&str>,
        requested_tool_name: Option<String>,
        tool_diagnostics: &ToolDiagnosticsSnapshot,
    ) -> Result<ReadinessCheckSnapshot> {
        ToolService::inspect_policy_sandbox_budget_readiness_check(
            self,
            session_id,
            requested_tool_name,
            tool_diagnostics,
        )
        .await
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
        if let Some(binding_digest) = input.mcp_approval_binding_digest.as_deref() {
            let approval_request_id = input
                .approval_request_id
                .as_deref()
                .ok_or_else(|| anyhow!("mcp.tool.approval_not_eligible"))?;
            let approval_request_id = ApprovalRequestId(Uuid::parse_str(approval_request_id)?);
            let binding_digest = McpApprovalBindingDigest::parse(binding_digest.to_owned())?;
            let outcome = self
                .deps
                .approval_requests
                .consume_mcp_approval_if_pending(
                    &approval_request_id,
                    &binding_digest,
                    OffsetDateTime::now_utc(),
                )
                .await?;
            if outcome != McpApprovalConsumeOutcome::Consumed {
                return Err(anyhow!(outcome.as_reason_code()));
            }
        }
        let policy_decision = zen_agent_domain::PolicyDecision {
            tool_name: input.tool_name.clone(),
            outcome: PolicyDecisionOutcome::Allow,
            reason: "approval granted".to_owned(),
            sandbox_profile_name: input.sandbox_profile_name,
            estimated_tool_units: input.estimated_tool_units,
            risk_reason: None,
            approval_pattern_key: None,
        };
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
                    },
                    &input.input_json,
                )
            })
            .transpose()?;
        self.execute_allowed_tool_request(
            Some(input.turn_context),
            input.session,
            input.task,
            ParsedToolPrompt {
                requested_tool_name: input.tool_name,
                input_json: input.input_json,
                provider_tool_call_id: input.provider_tool_call_id,
            },
            policy_decision,
            input.sequence_start,
            mcp_mutation_audit,
            input.scoped_process_continuation,
            input.web_approval_binding,
        )
        .await
    }
}

async fn await_tool_execution<F>(
    context: &TurnExecutionContext,
    safety: ExecutionCancellationSafety,
    future: F,
) -> Result<ToolExecutionResult>
where
    F: Future<Output = Result<ToolExecutionResult>>,
{
    context.checkpoint()?;
    let _phase = context.enter_phase(TurnPhase::Tool)?;
    tokio::pin!(future);
    match safety {
        ExecutionCancellationSafety::Cooperative => tokio::select! {
            biased;
            _ = context.cancelled() => Err(anyhow!("turn.cancelled")),
            result = &mut future => result,
        },
        ExecutionCancellationSafety::BoundedOnly { max_wait } => tokio::select! {
            biased;
            _ = context.cancelled() => tokio::time::timeout(max_wait, &mut future)
                .await
                .map_err(|_| anyhow!("turn.cancellation.quiescence_deadline_exceeded"))?,
            result = &mut future => result,
        },
        ExecutionCancellationSafety::Unbounded => tokio::select! {
            result = &mut future => result,
            _ = context.cancelled() => {
                std::future::pending::<Result<ToolExecutionResult>>().await
            }
        },
    }
}

fn validate_session_tool_binding(
    authorization_root: &std::path::Path,
    working_directory: &std::path::Path,
) -> Result<()> {
    let authorization_root = std::fs::canonicalize(authorization_root)
        .map_err(|_| anyhow!("session.authorization_root.unavailable"))?;
    let working_directory = std::fs::canonicalize(working_directory)
        .map_err(|_| anyhow!("session.working_directory.unavailable"))?;
    if !authorization_root.is_dir() {
        return Err(anyhow!("session.authorization_root.not_directory"));
    }
    if !working_directory.is_dir() {
        return Err(anyhow!("session.working_directory.not_directory"));
    }
    if !working_directory.starts_with(&authorization_root) {
        return Err(anyhow!(
            "session.working_directory.outside_authorization_root"
        ));
    }
    Ok(())
}

fn tool_metadata_for_event(tool: Option<&zen_agent_domain::ToolSpec>) -> ToolEventMetadata {
    tool.map(ToolEventMetadata::from_tool).unwrap_or_default()
}

#[derive(Debug, Clone, Default)]
struct ToolEventMetadata {
    category: String,
    scope: String,
    permission_level: String,
    toolset: String,
    source: String,
    availability: String,
    requires_approval_hint: bool,
    required_sandbox_capabilities: Vec<String>,
    default_compaction_rule: String,
}

impl ToolEventMetadata {
    fn from_tool(tool: &zen_agent_domain::ToolSpec) -> Self {
        Self {
            category: tool.category.as_str().to_owned(),
            scope: tool.scope.as_str().to_owned(),
            permission_level: tool.permission_level.as_str().to_owned(),
            toolset: tool.toolset.clone(),
            source: tool.source.as_str().to_owned(),
            availability: tool.availability.as_str().to_owned(),
            requires_approval_hint: tool.requires_approval_hint,
            required_sandbox_capabilities: tool.required_sandbox_capabilities.clone(),
            default_compaction_rule: tool.default_compaction_rule.clone(),
        }
    }
}

fn filter_tools_by_query(
    tools: Vec<zen_agent_domain::ToolSpec>,
    query: ToolSpecQuery,
) -> Vec<zen_agent_domain::ToolSpec> {
    tools
        .into_iter()
        .filter(|tool| !query.high_frequency_only || tool.is_high_frequency)
        .filter(|tool| {
            query
                .toolset
                .as_deref()
                .is_none_or(|toolset| tool.toolset == toolset)
        })
        .filter(|tool| {
            query
                .category
                .as_ref()
                .is_none_or(|category| &tool.category == category)
        })
        .filter(|tool| {
            query
                .scope
                .as_ref()
                .is_none_or(|scope| &tool.scope == scope)
        })
        .filter(|tool| {
            query
                .availability
                .as_ref()
                .is_none_or(|availability| &tool.availability == availability)
        })
        .filter(|tool| {
            query
                .backend
                .as_ref()
                .is_none_or(|backend| &tool.backend == backend)
        })
        .collect()
}

#[cfg(test)]
mod workspace_binding_tests {
    use super::validate_session_tool_binding;

    #[test]
    fn workspace_binding_dispatch_revalidates_canonical_containment() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("workspace");
        let cwd = root.join("project");
        std::fs::create_dir_all(&cwd)?;
        validate_session_tool_binding(&root, &cwd)?;

        std::fs::remove_dir(&cwd)?;
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&outside)?;
        create_directory_link(&outside, &cwd)?;
        let error = validate_session_tool_binding(&root, &cwd)
            .expect_err("a replaced working-directory link must fail closed");
        assert_eq!(
            error.to_string(),
            "session.working_directory.outside_authorization_root"
        );
        Ok(())
    }

    #[cfg(unix)]
    fn create_directory_link(
        target: &std::path::Path,
        link: &std::path::Path,
    ) -> anyhow::Result<()> {
        std::os::unix::fs::symlink(target, link)?;
        Ok(())
    }

    #[cfg(windows)]
    fn create_directory_link(
        target: &std::path::Path,
        link: &std::path::Path,
    ) -> anyhow::Result<()> {
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()?;
        anyhow::ensure!(output.status.success(), "failed to create test junction");
        Ok(())
    }
}

#[cfg(test)]
mod pending_output_tool_call_tests {
    use super::*;
    use zen_agent_adapters::SqliteRuntimeStateStore;
    use zen_agent_domain::{SessionLifecycleState, SessionRecord, TaskLifecycleState, TaskRecord};
    use zen_agent_ports::{SessionStorePort, TaskStorePort};

    #[tokio::test]
    async fn process_result_remains_running_until_write_approval() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("tool-calls.sqlite3");
        let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let now = OffsetDateTime::now_utc();
        let session = store
            .create_session(SessionRecord {
                session_id: zen_agent_domain::SessionId(Uuid::new_v4()),
                workspace_id: "workspace-output".to_owned(),
                authorization_root: directory.path().to_path_buf(),
                working_directory: directory.path().to_path_buf(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let task = store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                turn_id: Uuid::new_v4().to_string(),
                workspace_id: session.workspace_id,
                input_text: "tool:constrained.snapshot.test".to_owned(),
                lifecycle_state: TaskLifecycleState::Executing,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let call = store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: task.task_id,
                session_id: task.session_id,
                tool_name: "constrained.snapshot.test".to_owned(),
                input_json: "{}".to_owned(),
                lifecycle_state: ToolCallLifecycleState::Running,
                output_json: None,
                created_at: now,
                updated_at: now,
            })
            .await?;

        persist_pending_output_tool_call(&store, call.clone(), "{\"exit_code\":0}".to_owned())
            .await?;
        let persisted = store.get_tool_call(&call.tool_call_id).await?.unwrap();
        assert_eq!(persisted.lifecycle_state, ToolCallLifecycleState::Running);
        assert_eq!(persisted.output_json.as_deref(), Some("{\"exit_code\":0}"));
        Ok(())
    }
}

// Use the same current catalog/trust/conflict projection as Agent execution.
#[derive(Clone)]
struct SharedRegisteredToolRegistry(ToolService);
#[async_trait::async_trait]
impl ToolRegistryPort for SharedRegisteredToolRegistry {
    async fn list_tools(&self, query: ToolSpecQuery) -> anyhow::Result<Vec<ToolSpec>> {
        self.0.list_registered_tools(query).await
    }
    async fn get_tool(&self, name: &str) -> anyhow::Result<Option<ToolSpec>> {
        Ok(self
            .0
            .list_registered_tools(ToolSpecQuery::all())
            .await?
            .into_iter()
            .find(|t| t.name == name))
    }
}
