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
    BudgetLedgerPort, BudgetUsageQuery, ExecutionCancellationSafety, McpToolGrantStorePort,
    PolicyEvaluatorPort, SandboxProfileCatalogPort, SessionStorePort, ToolCallStorePort,
    ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
    ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery,
    MCP_STDIO_SESSION_CONTEXT_REQUIRED,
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
pub(super) mod outcome;
pub(super) mod process;
pub(super) mod repository_tools;
pub(super) mod session_mcp;
pub(super) mod session_tools;
pub(super) mod special_tools;
pub(super) mod workspace_tools;

use self::outcome::{
    await_tool_execution, build_unknown_or_invisible_tool_result_json,
    persist_pending_output_tool_call, registered_tool_call_id, tool_metadata_for_event,
    validate_session_tool_binding,
};
use self::process::{
    process_backend_requires_v0200_authority, trusted_mcp_process_session_context,
};
use super::admission_gate::{
    build_mcp_mutation_audit_input, is_mcp_mutation_tool, mcp_mutation_reason_code,
    McpMutationApprovalMetadata, McpMutationExecutionAuditContext,
};

impl ToolService {
    pub(super) async fn authorize_execution_context(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<()> {
        self.deps
            .sessions
            .authorize_execution(task, turn.and_then(TurnExecutionContext::actor))
            .await?;
        let canonical = self
            .deps
            .sessions
            .get_session(&task.session_id)
            .await?
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        anyhow::ensure!(
            session.session_id == canonical.session_id
                && session.owner_id == canonical.owner_id
                && session.project_id == canonical.project_id
                && session.workspace_id == canonical.workspace_id
                && session.authorization_root == canonical.authorization_root
                && session.working_directory == canonical.working_directory,
            "team.execution.scope_mismatch"
        );
        if let Some(workspace) = &self.session_workspace {
            let actor = turn
                .and_then(TurnExecutionContext::actor)
                .ok_or_else(|| anyhow!("team.execution.denied"))?;
            workspace
                .prepare_session(actor, &session.session_id, &[])
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn execute_model_requested_tool_call(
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

    pub(crate) async fn execute_allowed_tool_request(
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
        self.authorize_execution_context(&session, &executing_task, turn_context.as_ref())
            .await?;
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
        } else if self.session_workspace.is_some() && scoped_process_continuation.is_some() {
            (
                Err(anyhow!("approval.session_binding_required")),
                Vec::new(),
            )
        } else if self.session_workspace.is_some()
            && repository_tools::is_repository_tool(&tool_call.tool_name)
        {
            (
                self.execute_repository_tool(
                    &session,
                    &tool_call.tool_name,
                    &tool_call.input_json,
                    turn_context.as_ref(),
                )
                .await,
                Vec::new(),
            )
        } else if self.session_workspace.is_some()
            && workspace_tools::is_workspace_tool(&tool_call.tool_name)
        {
            (
                self.execute_workspace_tool(
                    &session,
                    &waiting_task,
                    &tool_call.tool_name,
                    &tool_call.input_json,
                    turn_context.as_ref(),
                )
                .await,
                Vec::new(),
            )
        } else if self.session_workspace.is_some() && session_tools::is_local_program(&tool_spec) {
            (
                self.execute_session_tool(
                    &session,
                    &waiting_task,
                    &tool_spec,
                    &tool_call.input_json,
                    &sandbox_profile,
                    turn_context.as_ref(),
                )
                .await,
                Vec::new(),
            )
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
}
