use std::{collections::BTreeSet, future::Future, path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::build_mcp_mutation_preview;
use zen_agent_domain::{
    suggested_exact_tool_names, BudgetChargeId, BudgetChargeRecord, BudgetChargedPayload,
    LocalEcosystemSnapshot, McpApprovalBinding, McpApprovalBindingDigest, McpApprovalBindingInput,
    McpServerId, McpToolRiskClass, ModelMessage, ModelToolCall, PersonalBudgetLimit,
    PolicyDecisionOutcome, PolicyDecisionRecordedPayload, RuntimeEventKind,
    SandboxProfileSelectedPayload, TaskId, ToolBackend, ToolCallCompletedPayload, ToolCallId,
    ToolCallLifecycleState, ToolCallRecord, ToolCallRequestedPayload, ToolCallStartedPayload,
    ToolPermissionLevel, ToolRuntimeContractKind, ToolRuntimeOutcome, ToolSource, ToolSpec,
    WorkspaceId, VISIBLE_TOOL_NAME_LIST_CAP,
};
use zen_agent_ports::{
    BudgetLedgerPort, BudgetUsageQuery, ExecutionCancellationSafety, LegacyApprovalHistoryReader,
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

mod admission_gate;
mod catalog_resolver;
mod container_dispatcher;
mod diagnostics_reader;
#[cfg(test)]
mod tests;

use self::admission_gate::{enrich_mcp_mutation_audit_context, McpMutationExecutionAuditContext};
pub(crate) use self::catalog_resolver::merge_registry_tools_with_snapshot;
use self::catalog_resolver::SharedRegisteredToolRegistry;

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
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
    pub output_compactor: Arc<dyn ToolOutputCompactorPort>,
    pub approval_requests: Arc<dyn LegacyApprovalHistoryReader>,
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
    session_mcp: Arc<tokio::sync::Mutex<container_dispatcher::session_mcp::SessionMcpPool>>,
    session_workspace: Option<
        Arc<crate::workspace::WorkspaceService<zen_agent_adapters::SqliteRuntimeStateStore>>,
    >,
}

impl ToolService {
    pub(crate) fn new(deps: ToolServiceDeps) -> Self {
        Self {
            deps,
            session_mcp: Arc::new(Default::default()),
            session_workspace: None,
        }
    }

    pub(crate) fn with_session_workspace(
        mut self,
        workspace: Option<
            Arc<crate::workspace::WorkspaceService<zen_agent_adapters::SqliteRuntimeStateStore>>,
        >,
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
        );
        23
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
            if let Some(binding_digest) = input.mcp_approval_binding_digest.as_deref() {
                let _ = McpApprovalBindingDigest::parse(binding_digest.to_owned())?;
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
