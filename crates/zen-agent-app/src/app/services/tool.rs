use std::{path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BudgetChargeId, BudgetChargeRecord, BudgetChargedPayload, ModelMessage, PersonalBudgetLimit,
    PolicyDecisionOutcome, PolicyDecisionRecordedPayload, RuntimeEventKind,
    SandboxProfileSelectedPayload, TaskId, TaskLifecycleState, TaskStateChangedPayload,
    ToolCallCompletedPayload, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
    ToolCallRequestedPayload, ToolCallStartedPayload, ToolRuntimeContractKind, ToolRuntimeOutcome,
};
use zen_agent_ports::{
    BudgetLedgerPort, BudgetUsageQuery, PolicyEvaluatorPort, SandboxProfileCatalogPort,
    ToolCallStorePort, ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort,
    ToolOutputCompactorPort, ToolRegistryConflict, ToolRegistryPort, ToolSpecQuery,
};

use crate::{
    app::{
        contracts::{
            ApprovalCommands, RuntimeEventJournal, RuntimeSideEffects, TaskCommands, ToolRuntime,
        },
        core_types::{
            ApprovedToolContinuationInput, ExecuteToolCallInput, PolicyToolApprovalOutcome,
            PolicyToolApprovalRequest, PromptExecutionMode, RegisteredToolCallAppOutcome,
            RegisteredToolExecutionOutcome, TaskTransitionInput,
            TaskTransitionRecommendation, ToolCallExecutionOutcome,
        },
    },
    task::{
        snapshot::ToolCallSnapshot,
        workflow::{
            tool_calls::{
                build_tool_call_snapshot, tool_execution_failure_message, tool_failed_output_json,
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
    pub registry: Arc<dyn ToolRegistryPort>,
    pub executor: Arc<dyn ToolExecutorPort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub policy: Arc<dyn PolicyEvaluatorPort>,
    pub sandbox_profiles: Arc<dyn SandboxProfileCatalogPort>,
    pub budget: Arc<dyn BudgetLedgerPort>,
    pub output_compactor: Arc<dyn ToolOutputCompactorPort>,
    pub workspace_root: PathBuf,
    pub local_approval_profile_id: String,
    pub session_tool_budget_limit: PersonalBudgetLimit,
    pub model_supports_tools: bool,
    pub journal: Arc<dyn RuntimeEventJournal>,
    pub task_commands: Arc<dyn TaskCommands>,
    pub approvals: Arc<dyn ApprovalCommands>,
    pub side_effects: Option<Arc<dyn RuntimeSideEffects>>,
}

#[derive(Clone)]
pub(crate) struct ToolService {
    deps: ToolServiceDeps,
}

impl ToolService {
    pub(crate) fn new(deps: ToolServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "tool"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.registry,
            &self.deps.executor,
            &self.deps.tool_calls,
            &self.deps.policy,
            &self.deps.sandbox_profiles,
            &self.deps.budget,
            &self.deps.output_compactor,
            &self.deps.workspace_root,
            &self.deps.local_approval_profile_id,
            &self.deps.session_tool_budget_limit,
            &self.deps.model_supports_tools,
            &self.deps.journal,
            &self.deps.task_commands,
            &self.deps.approvals,
            &self.deps.side_effects,
        );
        15
    }

    pub(crate) async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> Result<Vec<zen_agent_domain::ToolSpec>> {
        self.deps.registry.list_tools(query).await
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
        let registered_tools = self.deps.registry.list_tools(ToolSpecQuery::all()).await?;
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
                sandbox_capabilities: runtime_visible_tool_sandbox_capabilities(),
                ..VisibleToolResolverContext::default()
            },
        ))
    }

    pub(crate) async fn list_registry_conflicts(&self) -> Result<Vec<ToolRegistryConflict>> {
        self.deps.registry.list_conflicts().await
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

    async fn execute_model_requested_tool_call(
        &self,
        input: ExecuteToolCallInput,
    ) -> Result<RegisteredToolCallAppOutcome> {
        if input.tool_call.tool_name.trim().is_empty() {
            self.persist_invalid_model_tool_call(
                input,
                "model requested invalid tool call: missing tool name",
            )
            .await?;
            return Err(anyhow!(
                "model requested invalid tool call: missing tool name"
            ));
        }

        self.execute_registered_tool_request(
            input.session,
            input.task,
            ParsedToolPrompt {
                requested_tool_name: input.tool_call.tool_name,
                input_json: input.tool_call.arguments_json,
                provider_tool_call_id: Some(input.tool_call.tool_call_id),
            },
            input.sequence_start,
            input.completion_mode,
        )
        .await
    }

    async fn execute_registered_tool_request(
        &self,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
        completion_mode: String,
    ) -> Result<RegisteredToolCallAppOutcome> {
        let registered_tool = self
            .deps
            .registry
            .get_tool(&tool_prompt.requested_tool_name)
            .await?;
        let tool_metadata = tool_metadata_for_event(registered_tool.as_ref());
        let policy_decision = self
            .deps
            .policy
            .evaluate_tool_request(zen_agent_domain::ToolPolicyRequest::for_tool(
                session.workspace_id.clone(),
                session.session_id.0.to_string(),
                executing_task.task_id.0.to_string(),
                tool_prompt.requested_tool_name.clone(),
                1,
            ))
            .await?;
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
                tool_prompt.requested_tool_name.clone(),
                ToolRuntimeOutcome::Rejected,
                ToolRuntimeContractKind::PolicyRejected,
                "policy rejected",
                format!("policy rejected tool: {}", tool_prompt.requested_tool_name),
                policy_decision.reason.clone(),
            )
            .await?;
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "policy rejected tool",
                    &mut next_sequence_no,
                )
                .await;
            return if tool_prompt.requested_tool_name == "echo" {
                Err(anyhow!(policy_decision.reason))
            } else {
                Err(anyhow!(
                    "policy rejected tool: {}",
                    tool_prompt.requested_tool_name
                ))
            };
        }

        let Some(_tool_spec) = registered_tool else {
            let _ = self
                .transition_task(
                    executing_task,
                    TaskLifecycleState::Failed,
                    "policy allowed missing tool registration",
                )
                .await;
            return Err(anyhow!(
                "registered policy allowed unsupported tool: {}",
                tool_prompt.requested_tool_name
            ));
        };

        if matches!(
            policy_decision.outcome,
                PolicyDecisionOutcome::RequireApproval
        ) {
            return match self
                .deps
                .approvals
                .request_policy_tool_approval(PolicyToolApprovalRequest {
                    session: session.clone(),
                    task: executing_task.clone(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    input_json: tool_prompt.input_json.clone(),
                    provider_tool_call_id: tool_prompt.provider_tool_call_id.clone(),
                    policy_decision: policy_decision.clone(),
                    sequence_start: next_sequence_no,
                    completion_mode,
                })
                .await?
            {
                PolicyToolApprovalOutcome::RememberedApproved {
                    pattern_key: _,
                    next_sequence_no,
                } => {
                    let outcome = self
                        .execute_allowed_tool_request(
                            session,
                            executing_task,
                            tool_prompt,
                            zen_agent_domain::PolicyDecision {
                                outcome: PolicyDecisionOutcome::Allow,
                                ..policy_decision
                            },
                            next_sequence_no,
                        )
                        .await?;
                    Ok(RegisteredToolCallAppOutcome::Executed(outcome))
                }
                PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                    Ok(RegisteredToolCallAppOutcome::WaitingApproval(approval))
                }
            };
        }

        let outcome = self
            .execute_allowed_tool_request(
                session,
                executing_task,
                tool_prompt,
                policy_decision,
                next_sequence_no,
            )
            .await?;
        Ok(RegisteredToolCallAppOutcome::Executed(outcome))
    }

    async fn execute_allowed_tool_request(
        &self,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        policy_decision: zen_agent_domain::PolicyDecision,
        sequence_start: i64,
    ) -> Result<RegisteredToolExecutionOutcome> {
        let mut next_sequence_no = sequence_start;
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
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "tool budget exceeded",
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!("budget exceeded for session"));
        }

        let Some(tool_spec) = self
            .deps
            .registry
            .get_tool(&tool_prompt.requested_tool_name)
            .await?
        else {
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    executing_task,
                    TaskLifecycleState::Failed,
                    "policy allowed missing tool registration",
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!(
                "registered policy allowed unsupported tool: {}",
                tool_prompt.requested_tool_name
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

        let now = OffsetDateTime::now_utc();
        let mut tool_call = self
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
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
        let waiting_task = self
            .transition_task_and_record_runtime_event(
                &session.session_id,
                executing_task,
                TaskLifecycleState::WaitingTool,
                "tool requested",
                &mut next_sequence_no,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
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
                    tool_name: tool_call.tool_name.clone(),
                })?,
            )
            .await?;

        tool_call.lifecycle_state = ToolCallLifecycleState::Running;
        tool_call.updated_at = OffsetDateTime::now_utc();
        tool_call = self.deps.tool_calls.update_tool_call(tool_call).await?;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallStarted,
                serde_json::to_string(&ToolCallStartedPayload {
                    tool_call_id: tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: tool_call.tool_name.clone(),
                })?,
            )
            .await?;

        let execution = match self
            .deps
            .executor
            .execute_tool(ToolExecutionRequest {
                tool_name: tool_call.tool_name.clone(),
                input_json: tool_call.input_json.clone(),
                context: ToolExecutionContext {
                    workspace_id: session.workspace_id.clone(),
                    session_id: session.session_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    workspace_root: self.deps.workspace_root.clone(),
                    sandbox_profile,
                },
                backend: Some(tool_spec.backend.clone()),
            })
            .await
        {
            Ok(execution) => execution,
            Err(error) => {
                self.complete_failed_tool_call(
                    &session.session_id,
                    &waiting_task,
                    tool_call,
                    tool_failed_output_json(error.to_string()),
                    &mut next_sequence_no,
                )
                .await?;
                let _ = self
                    .transition_task_and_record_runtime_event(
                        &session.session_id,
                        waiting_task,
                        TaskLifecycleState::Failed,
                        "tool execution failed",
                        &mut next_sequence_no,
                    )
                    .await;
                return Err(error);
            }
        };

        if let Some(error_message) =
            tool_execution_failure_message(&tool_call.tool_name, &execution)
        {
            self.complete_failed_tool_call(
                &session.session_id,
                &waiting_task,
                tool_call,
                tool_failed_output_json_with_evidence(
                    error_message.clone(),
                    &execution.output_json,
                ),
                &mut next_sequence_no,
            )
            .await?;
            let _ = self
                .transition_task_and_record_runtime_event(
                    &session.session_id,
                    waiting_task,
                    TaskLifecycleState::Failed,
                    "tool execution failed",
                    &mut next_sequence_no,
                )
                .await;
            return Err(anyhow!(error_message));
        }

        tool_call.lifecycle_state = ToolCallLifecycleState::Succeeded;
        tool_call.output_json = Some(execution.output_json.clone());
        tool_call.updated_at = OffsetDateTime::now_utc();
        let tool_call = self.deps.tool_calls.update_tool_call(tool_call).await?;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: tool_call.tool_name.clone(),
                    outcome: tool_call.lifecycle_state.as_str().to_owned(),
                    output_json: execution.output_json.clone(),
                })?,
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

        let executing_task = self
            .transition_task_and_record_runtime_event(
                &session.session_id,
                waiting_task,
                TaskLifecycleState::Executing,
                "tool execution finished",
                &mut next_sequence_no,
            )
            .await?;
        Ok(RegisteredToolExecutionOutcome {
            task: executing_task,
            tool_result_message: ModelMessage::tool(
                tool_prompt
                    .provider_tool_call_id
                    .unwrap_or_else(|| tool_call.tool_call_id.0.to_string()),
                Some(tool_call.tool_name.clone()),
                execution.output_json,
            ),
            next_sequence_no,
            recommended_task_transition: Some(TaskTransitionRecommendation {
                next: TaskLifecycleState::Executing,
                reason: "tool execution finished".to_owned(),
            }),
        })
    }

    async fn persist_invalid_model_tool_call(
        &self,
        input: ExecuteToolCallInput,
        error_message: &str,
    ) -> Result<()> {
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
        let waiting_task = self
            .transition_task(
                input.task,
                TaskLifecycleState::WaitingTool,
                "tool requested",
            )
            .await?;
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
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                    task_id: waiting_task.task_id.0.to_string(),
                    tool_name: failed_tool_call.tool_name.clone(),
                    outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                    output_json: failed_tool_call.output_json.unwrap_or_default(),
                })?,
            )
            .await?;
        let _ = self
            .transition_task_and_record_runtime_event(
                &input.session.session_id,
                waiting_task,
                TaskLifecycleState::Failed,
                error_message,
                &mut next_sequence_no,
            )
            .await;
        Ok(())
    }

    async fn append_non_executed_tool_outcome(
        &self,
        session_id: &zen_agent_domain::SessionId,
        next_sequence_no: &mut i64,
        task_id: &zen_agent_domain::TaskId,
        tool_name: String,
        outcome: ToolRuntimeOutcome,
        contract_kind: ToolRuntimeContractKind,
        error: impl Into<String>,
        message: impl Into<String>,
        reason: impl Into<String>,
    ) -> Result<()> {
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: format!("{}-{}", contract_kind.as_str(), Uuid::new_v4()),
                    task_id: task_id.0.to_string(),
                    tool_name,
                    outcome: outcome.as_str().to_owned(),
                    output_json: tool_runtime_contract_output_json(
                        contract_kind,
                        error,
                        message,
                        reason,
                        true,
                    ),
                })?,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }
        Ok(())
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
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: failed_tool_call.tool_call_id.0.to_string(),
                    task_id: task.task_id.0.to_string(),
                    tool_name: failed_tool_call.tool_name.clone(),
                    outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                    output_json: failed_tool_call.output_json.unwrap_or_default(),
                })?,
            )
            .await?;
        if let Some(side_effects) = &self.deps.side_effects {
            side_effects.on_post_tool_use().await;
        }
        Ok(())
    }

    async fn transition_task(
        &self,
        task: zen_agent_domain::TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
    ) -> Result<zen_agent_domain::TaskRecord> {
        Ok(self
            .deps
            .task_commands
            .transition(TaskTransitionInput {
                task,
                next,
                reason: reason.to_owned(),
            })
            .await?
            .task)
    }

    async fn transition_task_and_record_runtime_event(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: zen_agent_domain::TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        next_sequence_no: &mut i64,
    ) -> Result<zen_agent_domain::TaskRecord> {
        let previous = task.lifecycle_state.as_str().to_owned();
        let updated = self.transition_task(task, next, reason).await?;
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::TaskStateChanged,
                serde_json::to_string(&TaskStateChangedPayload {
                    task_id: updated.task_id.0.to_string(),
                    from_state: previous,
                    to_state: updated.lifecycle_state.as_str().to_owned(),
                    reason: reason.to_owned(),
                })?,
            )
            .await?;
        Ok(updated)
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
    ) -> Result<RegisteredToolExecutionOutcome> {
        let policy_decision = zen_agent_domain::PolicyDecision {
            tool_name: input.tool_name.clone(),
            outcome: PolicyDecisionOutcome::Allow,
            reason: "approval granted".to_owned(),
            sandbox_profile_name: input.sandbox_profile_name,
            estimated_tool_units: input.estimated_tool_units,
            risk_reason: None,
            approval_pattern_key: None,
        };
        self.execute_allowed_tool_request(
            input.session,
            input.task,
            ParsedToolPrompt {
                requested_tool_name: input.tool_name,
                input_json: input.input_json,
                provider_tool_call_id: input.provider_tool_call_id,
            },
            policy_decision,
            input.sequence_start,
        )
        .await
    }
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
