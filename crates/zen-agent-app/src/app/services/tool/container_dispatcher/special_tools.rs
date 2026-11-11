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

use super::super::ToolService;

impl ToolService {
    pub(crate) async fn execute_memory_recall_tool(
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

    pub(crate) async fn execute_skill_recommend_tool(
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

    pub(crate) async fn execute_skill_preview_tool(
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
}

#[derive(Debug, Deserialize)]
pub(crate) struct MemoryRecallToolArguments {
    pub(crate) query_text: String,
    pub(crate) scopes: Vec<String>,
    pub(crate) limit: usize,
    #[serde(default)]
    pub(crate) min_score: Option<u32>,
    #[serde(default = "default_memory_recall_char_budget")]
    pub(crate) char_budget: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillRecommendToolArguments {
    pub(crate) query_text: String,
    #[serde(default = "default_skill_recommendation_limit")]
    pub(crate) limit: u32,
}

pub(crate) fn default_skill_recommendation_limit() -> u32 {
    5
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkillPreviewToolArguments {
    pub(crate) skill_name: String,
    #[serde(default)]
    pub(crate) intent_summary: Option<String>,
}

pub(crate) fn degraded_skill_discovery_result(
    tool_name: &str,
    reason_code: &str,
) -> ToolExecutionResult {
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

pub(crate) fn default_memory_recall_char_budget() -> usize {
    4096
}

pub(crate) fn degraded_memory_recall_projection(reason: &str) -> MemoryOnDemandRecallProjection {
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
