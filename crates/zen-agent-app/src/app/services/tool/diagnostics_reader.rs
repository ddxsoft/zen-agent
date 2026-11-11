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

use super::ToolService;

impl ToolService {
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

    pub(crate) fn build_session_local_ecosystem_snapshot(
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
