use std::{path::PathBuf, sync::Arc};

use anyhow::{anyhow, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    BudgetChargeId, BudgetChargeRecord, BudgetChargedPayload, ModelMessage, RuntimeEventKind,
    SandboxProfileSelectedPayload, ToolBackend, ToolCallCompletedPayload, ToolCallLifecycleState,
    ToolCallRecord, ToolCallRequestedPayload, ToolCallStartedPayload, ToolSpec,
};
use zen_agent_ports::{
    BudgetUsageQuery, ToolExecutionContext, ToolExecutionRequest, ToolExecutionResult,
};

use crate::{
    app::{
        core_types::{
            ExecuteToolCallInput, RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
            RegisteredToolExecutionResult, TaskTransitionRecommendation, ToolCallExecutionOutcome,
        },
        scoped_approval_handoff::PreparedSandboxContinuation,
    },
    autonomy::workflow::audit::{
        project_mcp_mutation_failure_output, project_mcp_mutation_success_output,
    },
    session::cancellation::{TurnExecutionContext, TurnPhase},
    task::workflow::tool_calls::{
        tool_event_output_projection, tool_execution_failure_message, tool_failed_output_json,
        tool_failed_output_json_with_evidence, ParsedToolPrompt,
    },
};

use super::ToolService;
pub(super) mod outcome;
pub(super) mod process;
pub(super) mod program_async;
pub(super) mod repository_tools;
pub(super) mod session_mcp;
pub(super) mod session_tools;
pub(super) mod special_tools;
pub(super) mod workspace_tools;

use self::outcome::{
    await_tool_execution, registered_tool_call_id, tool_metadata_for_event,
    validate_session_tool_binding,
};
use self::process::{
    process_backend_requires_v0200_authority, trusted_mcp_process_session_context,
};
use super::admission_gate::{
    build_mcp_mutation_audit_input, is_mcp_mutation_tool, mcp_mutation_reason_code,
    McpMutationExecutionAuditContext,
};

impl ToolService {
    pub(crate) async fn execute_delegated_research_tool(
        &self,
        turn: &TurnExecutionContext,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        spec: &ToolSpec,
        call: &zen_agent_domain::ModelToolCall,
        sequence: &mut i64,
    ) -> Result<ModelMessage> {
        use zen_agent_domain::{PolicyDecisionOutcome, ToolPolicyRequest};
        anyhow::ensure!(turn.delegated_research().is_some() && spec.name == call.tool_name
            && crate::retrieval::research_run::allowed_tool(&spec.name), "subagent.not_found_or_forbidden");
        let policy = self.deps.policy.evaluate_tool_request(ToolPolicyRequest::for_tool(
            session.workspace_id.clone(), session.session_id.0.to_string(), task.task_id.0.to_string(),
            spec.name.clone(), 1,
        ).with_registered_tool(spec)).await?;
        anyhow::ensure!(match policy.outcome {
            PolicyDecisionOutcome::Allow => true,
            PolicyDecisionOutcome::RequireApproval => self.deps.policy.web_research_policy_revision(&policy).is_some(),
            PolicyDecisionOutcome::Deny => false,
        }, "subagent.tool_denied");
        use crate::app::tool_hooks::{PreToolUseHookInput, PreToolUseOutcome};
        let input_json = match self.deps.tool_hooks.run_pre_tool_use(PreToolUseHookInput {
            session_id: session.session_id.0.to_string(),
            task_id: task.task_id.0.to_string(),
            tool_name: spec.name.clone(),
            input_json: call.arguments_json.clone(),
            permission_level: spec.permission_level.clone(),
            plan_mode: self.session_plan_mode(&session.session_id).await?,
        }).await? {
            PreToolUseOutcome::Proceed { input_json, .. } => input_json,
            PreToolUseOutcome::Blocked { reason_code, .. } => return Err(anyhow!(reason_code)),
        };
        let result = self.execute_allowed_tool_request(
            Some(turn.clone()), session.clone(), task.clone(), ParsedToolPrompt {
                requested_tool_name: call.tool_name.clone(), input_json,
                provider_tool_call_id: Some(call.tool_call_id.clone()),
            }, policy, *sequence, None, None, None, None, None,
        ).await?;
        match result {
            RegisteredToolExecutionResult::Executed(outcome) => {
                *sequence = outcome.next_sequence_no;
                Ok(outcome.tool_result_message)
            }
            RegisteredToolExecutionResult::Failed(outcome) => Err(anyhow!(outcome.message)),
            RegisteredToolExecutionResult::WaitingApproval(_) => Err(anyhow!("subagent.child_approval_denied")),
        }
    }

    pub(crate) async fn execute_delegated_readonly_tool(
        &self,
        store: &dyn zen_agent_ports::SubagentRunStorePort,
        lease: &zen_agent_ports::ChildLease,
        turn: &TurnExecutionContext,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        call: &zen_agent_domain::ModelToolCall,
        next_sequence_no: &mut i64,
    ) -> Result<ToolExecutionResult> {
        use zen_agent_domain::{PolicyDecisionOutcome, ToolPolicyRequest};
        anyhow::ensure!(task.task_id == lease.child_id && task.session_id == lease.session_id,
            "subagent.not_found_or_forbidden");
        let spec = self.delegated_readonly_tools(&lease.scope).await?.into_iter()
            .find(|spec| spec.name == call.tool_name)
            .ok_or_else(|| anyhow!("subagent.not_found_or_forbidden"))?;
        self.authorize_execution_context(session, task, Some(turn)).await?;
        let request = ToolPolicyRequest::for_tool(
            session.workspace_id.clone(), session.session_id.0.to_string(), task.task_id.0.to_string(),
            call.tool_name.clone(), 1,
        ).with_registered_tool(&spec);
        let decision = self.deps.policy.evaluate_tool_request(request).await?;
        if decision.outcome == PolicyDecisionOutcome::RequireApproval {
            self.deps.journal.append(&session.session_id, next_sequence_no, RuntimeEventKind::PolicyDecisionRecorded,
                serde_json::json!({
                    "task_id": task.task_id.0, "tool_name": spec.name, "outcome": "DENY",
                    "reason": "subagent.child_approval_denied"
                }).to_string()).await?;
            anyhow::bail!("subagent.child_approval_denied");
        }
        anyhow::ensure!(decision.outcome == PolicyDecisionOutcome::Allow, "subagent.tool_denied");
        let profile = self.deps.sandbox_profiles.get_sandbox_profile(&decision.sandbox_profile_name).await?;
        if self.session_workspace.is_none() {
            validate_session_tool_binding(&session.authorization_root, &session.working_directory)?;
        }
        turn.checkpoint()?;
        anyhow::ensure!(store.child_can_dispatch(lease, OffsetDateTime::now_utc()).await?, "subagent.stale_lease");
        if self.session_workspace.is_some() {
            return self.execute_session_tool(session, task, &spec, &call.arguments_json, &profile, None, Some(turn)).await;
        }
        self.deps.executor.execute_tool(ToolExecutionRequest {
            tool_name: spec.name,
            input_json: call.arguments_json.clone(),
            backend: Some(spec.backend),
            context: ToolExecutionContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                working_directory: session.working_directory.clone(),
                sandbox_profile: profile,
            },
        }).await
    }

    /// Speculatively executes a pure read-only native tool call so batches of
    /// 2+ read-only calls run I/O concurrently while journal commits remain sequential.
    pub(crate) async fn prefetch_readonly_tool_call(
        &self,
        turn_context: &TurnExecutionContext,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_call: &zen_agent_domain::ModelToolCall,
        visible_tool_names: Option<&[String]>,
    ) -> Option<std::result::Result<ToolExecutionResult, String>> {
        if turn_context.checkpoint().is_err() {
            return None;
        }
        if !matches!(
            self.deps.retrieval.research_run(session, task, Some(turn_context)).await,
            Ok(None)
        ) {
            return None;
        }
        if let Some(visible) = visible_tool_names {
            if !visible.iter().any(|name| name == &tool_call.tool_name) {
                return None;
            }
        }
        if self.session_workspace.is_some()
            || !crate::app::services::model_tool_call::is_parallel_read_only_tool(
                &tool_call.tool_name,
            )
            || matches!(
                tool_call.tool_name.as_str(),
                "native.web.search"
                    | "native.web.fetch"
                    | "knowledge.search"
                    | "knowledge.fetch"
                    | "native.history.search"
                    | "native.history.read"
            )
        {
            return None;
        }
        if self.is_mobile_session(session).await.unwrap_or(true) {
            return None;
        }
        if self
            .authorize_execution_context(session, task, Some(turn_context))
            .await
            .is_err()
        {
            return None;
        }
        let tool_spec = self
            .resolve_registered_tool(session, &tool_call.tool_name, Some(turn_context))
            .await
            .ok()??;
        let plan_mode_active = self.session_plan_mode(&session.session_id).await.ok()?;
        match self
            .deps
            .tool_hooks
            .run_pre_tool_use(crate::app::tool_hooks::PreToolUseHookInput {
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                tool_name: tool_call.tool_name.clone(),
                input_json: tool_call.arguments_json.clone(),
                permission_level: tool_spec.permission_level.clone(),
                plan_mode: plan_mode_active,
            })
            .await
        {
            Ok(crate::app::tool_hooks::PreToolUseOutcome::Proceed {
                input_json,
                rewritten_by,
            }) if rewritten_by.is_empty() && input_json == tool_call.arguments_json => {}
            _ => return None,
        }
        let mut policy_request = zen_agent_domain::ToolPolicyRequest::for_tool(
            session.workspace_id.clone(),
            session.session_id.0.to_string(),
            task.task_id.0.to_string(),
            tool_call.tool_name.clone(),
            1,
        );
        policy_request = policy_request.with_registered_tool(&tool_spec);
        let policy_decision = self
            .deps
            .policy
            .evaluate_tool_request(policy_request)
            .await
            .ok()?;
        if !matches!(
            policy_decision.outcome,
            zen_agent_domain::PolicyDecisionOutcome::Allow
        ) {
            return None;
        }
        if let Ok(usage) = self
            .deps
            .budget
            .get_budget_usage(BudgetUsageQuery::session(&session.session_id.0.to_string()))
            .await
        {
            if !self
                .deps
                .session_tool_budget_limit
                .allows(usage.consumed_tool_units, policy_decision.estimated_tool_units)
            {
                return None;
            }
        }
        let sandbox_profile = self
            .deps
            .sandbox_profiles
            .get_sandbox_profile(&policy_decision.sandbox_profile_name)
            .await
            .ok()?;
        validate_session_tool_binding(&session.authorization_root, &session.working_directory)
            .ok()?;
        let request = ToolExecutionRequest {
            tool_name: tool_call.tool_name.clone(),
            input_json: tool_call.arguments_json.clone(),
            context: ToolExecutionContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                working_directory: session.working_directory.clone(),
                sandbox_profile,
            },
            backend: Some(tool_spec.backend),
        };
        let mcp_scope = zen_agent_ports::McpSessionScope::new(
            session.owner_id.0.clone(),
            session.session_id.0.to_string(),
        );
        let token = turn_context.cancellation_token();
        let exec_fut = zen_agent_ports::with_mcp_session_scope(
            mcp_scope,
            self.deps.executor.execute_tool(request),
        );
        let res = tokio::select! {
            biased;
            _ = token.cancelled() => return None,
            res = exec_fut => res.map_err(|err| err.to_string()),
        };
        Some(res)
    }

    pub(crate) async fn authorize_execution_context(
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
        anyhow::ensure!(
            canonical.owner_id == zen_agent_domain::UserId::local_single_user()
                || self.session_workspace.is_some(),
            "session.container_unavailable"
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

    #[allow(clippy::too_many_arguments)]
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
        sealed_binding: Option<zen_agent_domain::SealedToolBinding>,
        web_research: Option<crate::retrieval::research_dispatch::PreparedWebResearchCall>,
    ) -> Result<RegisteredToolExecutionResult> {
        anyhow::ensure!(
            web_approval_binding.is_none() || web_research.is_none(),
            "web.approval_conflict"
        );
        self.authorize_execution_context(&session, &executing_task, turn_context.as_ref())
            .await?;
        let is_research = self
            .deps
            .retrieval
            .research_run(&session, &executing_task, turn_context.as_ref())
            .await?
            .is_some();
        if is_research {
            anyhow::ensure!(
                web_research.is_none()
                    && crate::retrieval::research_run::allowed_tool(
                        &tool_prompt.requested_tool_name
                    ),
                "research.tool_not_allowed"
            );
        }
        if self.session_plan_mode(&session.session_id).await? {
            let permission = self
                .resolve_registered_tool(&session, &tool_prompt.requested_tool_name, turn_context.as_ref())
                .await?
                .map(|spec| {
                    if spec.risk_class == Some(zen_agent_domain::ToolRiskClass::ExecuteProcess)
                        || spec.backend == zen_agent_domain::ToolBackend::McpStdio
                    {
                        zen_agent_domain::ToolPermissionLevel::Write
                    } else {
                        spec.permission_level
                    }
                })
                .unwrap_or(zen_agent_domain::ToolPermissionLevel::Write);
            anyhow::ensure!(
                crate::app::tool_hooks::is_plan_mode_allowed_tool(&tool_prompt.requested_tool_name, &permission),
                "plan_mode.mutation_blocked"
            );
        }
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

        let tool_call_id = if turn_context.as_ref().and_then(TurnExecutionContext::delegated_research).is_some() {
            let provider_id = tool_prompt.provider_tool_call_id.as_deref()
                .filter(|id| !id.is_empty()).ok_or_else(|| anyhow!("subagent.tool_call_id_required"))?;
            zen_agent_domain::ToolCallId(Uuid::new_v5(&executing_task.task_id.0, provider_id.as_bytes()))
        } else {
            web_research.as_ref().map_or_else(
                || registered_tool_call_id(tool_prompt.provider_tool_call_id.as_deref()),
                |research| research.tool_call_id(),
            )
        };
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
        let (execution_result, discovery_evidence) = if let Err(error) = binding_validation {
            (Err(error), Vec::new())
        } else if tool_call.tool_name == "todo.write" {
            (
                crate::session::workflow::execution_todo::write_execution_todo(
                    self.deps.interactions.as_ref(),
                    &session.session_id,
                    &tool_call.input_json,
                    self.deps.plan_mode.default_enabled(),
                ).await,
                Vec::new(),
            )
        } else if tool_call.tool_name == "memory.recall_on_demand" {
            (
                Ok(self
                    .execute_memory_recall_tool(
                        crate::app::contracts::TrustedModelRecallContext::after_authorization(
                            session.clone(),
                            turn_context
                                .as_ref()
                                .and_then(TurnExecutionContext::actor)
                                .cloned(),
                            self.session_workspace.is_none(),
                        )?,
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
        } else if tool_call.tool_name == "skill.read_reference" {
            let (result, evidence) = self
                .execute_skill_read_reference_tool(
                    &session.session_id,
                    &waiting_task.task_id,
                    &tool_call.tool_call_id,
                    &tool_call.input_json,
                )
                .await;
            (Ok(result), evidence)
        } else if tool_call.tool_name == "native.program.output_read" {
            (
                self.execute_program_output_read(&session, &tool_call.input_json)
                    .await,
                Vec::new(),
            )
        } else if tool_call.tool_name == "native.shell.output_read" {
            (
                self.execute_shell_output_read(&session, &tool_call.input_json)
                    .await,
                Vec::new(),
            )
        } else if tool_call.tool_name == "native.program.poll" {
            (
                self.execute_program_poll(&session, &tool_call.input_json)
                    .await,
                Vec::new(),
            )
        } else if tool_call.tool_name == "native.program.cancel" {
            (
                self.execute_program_cancel(&session, &tool_call.input_json)
                    .await,
                Vec::new(),
            )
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
                    sealed_binding.as_ref(),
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
                    sealed_binding.as_ref(),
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
                    sealed_binding.as_ref(),
                    turn_context.as_ref(),
                )
                .await,
                Vec::new(),
            )
        } else if let Some(continuation) = scoped_process_continuation {
            (
                self.execute_scoped_process_continuation(
                    &tool_spec,
                    continuation,
                    turn_context.as_ref(),
                    Some((&session.session_id, &mut next_sequence_no)),
                )
                .await
                .and_then(|(result, candidate)| {
                    anyhow::ensure!(candidate.is_none(), "approval.output.path_retired");
                    Ok(result)
                }),
                Vec::new(),
            )
        } else if tool_call.tool_name == "native.shell.run"
            || tool_call.tool_name == crate::app::fixed_program_admission::FIXED_PROGRAM_TOOL_NAME
        {
            // M5/v0.30.0 accepts process execution only through SandboxProcessBridge with a
            // typed scoped authority.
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
            if let Some(research) = &web_research {
                use crate::retrieval::research_dispatch::{WebResearchApprovalFallback, WebResearchCallOutcome};
                let policy = self.deps.policy.clone();
                let decision = policy_decision.clone();
                let revision = std::sync::Arc::new(move || {
                    policy.web_research_policy_revision(&decision).map(str::to_owned)
                });
                match self.deps.retrieval.execute_research_call(&request, research, revision).await {
                    WebResearchCallOutcome::Completed(result) => (Ok(result), Vec::new()),
                    WebResearchCallOutcome::NeedsApproval(reason) => {
                        if let Some(turn) = &turn_context {
                            turn.checkpoint()?;
                        }
                        tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
                        tool_call.updated_at = OffsetDateTime::now_utc();
                        tool_call.output_json = Some(serde_json::json!({
                            "state": "waiting_approval", "reason_code": reason.reason_code(), "dispatched": false,
                        }).to_string());
                        self.deps.tool_calls.update_tool_call(tool_call.clone()).await?;
                        self.deps.journal.append(
                            &session.session_id,
                            &mut next_sequence_no,
                            RuntimeEventKind::WebResearchGrantChanged,
                            serde_json::json!({
                                "tool_call_id": tool_call.tool_call_id.0.to_string(),
                                "turn_id": waiting_task.turn_id,
                                "grant_id": research.grant().grant_id,
                                "authorization_revision": research.grant().authorization_revision,
                                "reason_code": reason.reason_code(),
                                "dispatched": false,
                            }).to_string(),
                        ).await?;
                        if let Some(side_effects) = &self.deps.side_effects {
                            side_effects.on_post_tool_use().await;
                        }
                        return Err(WebResearchApprovalFallback {
                            reason,
                            next_sequence_no,
                        }
                        .into());
                    }
                }
            } else if matches!(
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
                            &session,
                            &waiting_task,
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
            } else if let Some(prefetched) =
                crate::app::services::model_tool_call::take_prefetched_readonly_result(
                    &request.tool_name,
                    &request.input_json,
                )
            {
                (prefetched, Vec::new())
            } else {
                let safety = self.deps.executor.cancellation_safety(&request);
                let mcp_scope = zen_agent_ports::McpSessionScope::new(
                    session.owner_id.0.clone(),
                    session.session_id.0.to_string(),
                );
                let exec_fut = zen_agent_ports::with_mcp_session_scope(
                    mcp_scope,
                    self.deps.executor.execute_tool(request),
                );
                match &turn_context {
                    Some(context) => (
                        await_tool_execution(context, safety, exec_fut).await,
                        Vec::new(),
                    ),
                    None => (exec_fut.await, Vec::new()),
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

        // Run blocking/rewriting PostToolUse hooks before finalizing tool output.
        match self
            .deps
            .tool_hooks
            .run_post_tool_use(crate::app::tool_hooks::PostToolUseHookInput {
                session_id: session.session_id.0.to_string(),
                task_id: waiting_task.task_id.0.to_string(),
                tool_name: tool_call.tool_name.clone(),
                input_json: tool_call.input_json.clone(),
                output_json: execution.output_json.clone(),
                succeeded: tool_execution_failure_message(&tool_call.tool_name, &execution)
                    .is_none(),
            })
            .await
        {
            Ok(crate::app::tool_hooks::PostToolUseOutcome::Proceed { output_json, .. }) => {
                if is_research && execution.output_json != output_json {
                    execution = ToolExecutionResult::failed_with_evidence(
                        "research.state_unavailable",
                        serde_json::json!({
                            "state": "failed", "reason_code": "research.state_unavailable"
                        })
                        .to_string(),
                    );
                } else {
                    execution.output_json = output_json;
                }
            }
            Ok(crate::app::tool_hooks::PostToolUseOutcome::Blocked {
                reason_code,
                message,
                ..
            }) => {
                // Never persist raw blocked tool output into the DB or audit stream.
                let failure_output = tool_failed_output_json(format!("{reason_code}: {message}"));
                self.complete_failed_tool_call(
                    &session.session_id,
                    &waiting_task,
                    tool_call,
                    failure_output,
                    &mut next_sequence_no,
                )
                .await?;
                pending_task_transitions.push(self.mark_tool_failed(
                    &session.session_id,
                    waiting_task,
                    reason_code.clone(),
                    &mut next_sequence_no,
                ));
                return Ok(RegisteredToolExecutionResult::Failed(
                    self.tool_failure_outcome(reason_code, pending_task_transitions),
                ));
            }
            Err(err) => {
                let reason_code = "tool_hook.post_tool_use_failed".to_owned();
                let failure_output = tool_failed_output_json(format!("{reason_code}: {err}"));
                self.complete_failed_tool_call(
                    &session.session_id,
                    &waiting_task,
                    tool_call,
                    failure_output,
                    &mut next_sequence_no,
                )
                .await?;
                pending_task_transitions.push(self.mark_tool_failed(
                    &session.session_id,
                    waiting_task,
                    reason_code.clone(),
                    &mut next_sequence_no,
                ));
                return Ok(RegisteredToolExecutionResult::Failed(
                    self.tool_failure_outcome(reason_code, pending_task_transitions),
                ));
            }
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
            if is_research
                && failed_receipt.is_ok()
                && matches!(
                    error_message.as_str(),
                    "research.round_limit"
                        | "research.budget_exhausted"
                        | "research.source_out_of_scope"
                        | "web.budget_exhausted"
                )
            {
                return Ok(RegisteredToolExecutionResult::Executed(
                    RegisteredToolExecutionOutcome {
                        task: waiting_task,
                        tool_result_message: ModelMessage::tool(
                            tool_prompt
                                .provider_tool_call_id
                                .unwrap_or_else(|| tool_call.tool_call_id.0.to_string()),
                            Some(tool_call.tool_name),
                            execution.output_json,
                        ),
                        next_sequence_no,
                        pending_task_transitions,
                        recommended_task_transition: Some(
                            TaskTransitionRecommendation::tool_execution_finished(),
                        ),
                        is_unknown_or_invisible_reject: false,
                    },
                ));
            }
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

        if let Some(research) = &web_research {
            self.deps
                .retrieval
                .delivered_research_result(research, &execution.output_json);
        }
        if crate::retrieval::research_run::allowed_tool(&tool_call.tool_name) {
            self.deps
                .retrieval
                .delivered_research_tool(
                    &session,
                    &waiting_task,
                    &tool_call.tool_name,
                    &tool_call.tool_call_id.0.to_string(),
                    &execution.output_json,
                    turn_context.as_ref(),
                )
                .await?;
        }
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

    /// Serves `native.program.output_read`: one bounded slice of an
    /// already-redacted managed program output artifact.
    ///
    /// The workspace/session binding always comes from the authenticated
    /// session record; a model-supplied workspace or session id is rejected by
    /// the input schema and never trusted here. The port enforces the
    /// session-scoped artifact location and the 32 KiB read ceiling.
    pub(crate) async fn execute_program_output_read(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: FixedProgramOutputReadInput = serde_json::from_str(input_json)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        anyhow::ensure!(
            !input.run_id.starts_with("shell_"),
            "program.output_invalid_request"
        );
        let stream = zen_agent_domain::ProgramOutputStream::parse_canonical(&input.stream)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        let artifacts = self
            .deps
            .program_output_artifacts
            .as_deref()
            .ok_or_else(|| anyhow!("program.output_unavailable"))?;
        let is_grep = input.grep_pattern.is_some();
        let slice = artifacts
            .read_slice(zen_agent_ports::ReadProgramOutputSliceQuery {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                run_id: input.run_id,
                stream,
                offset_bytes: input.offset_bytes.unwrap_or(0),
                limit_bytes: input
                    .limit_bytes
                    .unwrap_or(zen_agent_adapters::MAX_PROGRAM_OUTPUT_READ_BYTES),
                grep_pattern: input.grep_pattern,
            })
            .await?;
        let payload = program_output_slice_json(slice, is_grep)?;
        Ok(ToolExecutionResult::succeeded(payload))
    }

    /// Serves `native.shell.output_read`: one bounded slice of an
    /// already-redacted `native.shell.run` output artifact. The `shell_*`
    /// namespace stays disjoint from managed program `run_*` artifacts.
    pub(crate) async fn execute_shell_output_read(
        &self,
        session: &zen_agent_domain::SessionRecord,
        input_json: &str,
    ) -> Result<ToolExecutionResult> {
        self.ensure_fixed_program_control_allowed(session).await?;
        let input: ShellOutputReadInput = serde_json::from_str(input_json)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        validate_shell_artifact_id(&input.artifact_id)?;
        let stream = zen_agent_domain::ProgramOutputStream::parse_canonical(&input.stream)
            .map_err(|_| anyhow!("program.output_invalid_request"))?;
        let limit_bytes = match input.limit_bytes {
            Some(0) => anyhow::bail!("program.output_invalid_request"),
            Some(limit) => limit.min(zen_agent_adapters::MAX_PROGRAM_OUTPUT_READ_BYTES),
            None => DEFAULT_SHELL_OUTPUT_READ_LIMIT_BYTES,
        };
        let artifacts = self
            .deps
            .program_output_artifacts
            .as_deref()
            .ok_or_else(|| anyhow!("program.output_unavailable"))?;
        let is_grep = input.grep_pattern.is_some();
        let slice = artifacts
            .read_slice(zen_agent_ports::ReadProgramOutputSliceQuery {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                run_id: input.artifact_id,
                stream,
                offset_bytes: input.offset_bytes.unwrap_or(0),
                limit_bytes,
                grep_pattern: input.grep_pattern,
            })
            .await?;
        let payload = output_slice_json(slice, is_grep, Some("native.shell.output_read"))?;
        Ok(ToolExecutionResult::succeeded(payload))
    }
}

/// Default slice size for `native.shell.output_read` when omitted.
pub(crate) const DEFAULT_SHELL_OUTPUT_READ_LIMIT_BYTES: u64 = 16 * 1024;

fn validate_shell_artifact_id(value: &str) -> Result<()> {
    let Some(rest) = value.strip_prefix("shell_") else {
        anyhow::bail!("program.output_invalid_request");
    };
    anyhow::ensure!(
        !rest.is_empty()
            && rest.len() <= 96
            && rest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
        "program.output_invalid_request"
    );
    Ok(())
}

/// Maximum serialized size of one `program_output_slice/v1` tool result.
pub(crate) const MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES: usize = 64 * 1024;

/// Serializes one output slice, shrinking `content` until the JSON envelope fits
/// the tool-result ceiling.
///
/// A 32 KiB slice of quote/backslash/control-heavy text (the exact shape of an
/// offloaded JSON document) can expand past 64 KiB once JSON-escaped. Returning
/// that would make the generic compactor hard-truncate a JSON document in the
/// middle, so the cursor and the payload would both be lost. Shrinking here
/// keeps every response valid JSON with a usable `next_offset_bytes`.
pub(crate) fn program_output_slice_json(
    slice: zen_agent_domain::ProgramOutputSlice,
    is_grep: bool,
) -> Result<String> {
    output_slice_json(slice, is_grep, None)
}

fn output_slice_json(
    slice: zen_agent_domain::ProgramOutputSlice,
    is_grep: bool,
    tool: Option<&str>,
) -> Result<String> {
    let offset_bytes = slice.offset_bytes;

    let mut content = slice.content;
    let mut next_offset_bytes = slice.next_offset_bytes;
    let mut truncated = slice.truncated;
    loop {
        let mut payload = serde_json::json!({
            "contract_kind": "program_output_slice/v1",
            "run_id": slice.artifact_id,
            "stream": slice.stream.as_str(),
            "offset_bytes": offset_bytes,
            "next_offset_bytes": next_offset_bytes,
            "total_bytes": slice.total_bytes,
            "truncated": truncated,
            "content": content,
            "content_trust": "untrusted_external_tool_output",
        });
        if let Some(tool) = tool {
            payload["tool"] = serde_json::Value::String(tool.to_owned());
        }
        let text = payload.to_string();
        if text.len() <= MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES {
            return Ok(text);
        }
        if content.is_empty() {
            return Err(anyhow!("program.output_unavailable"));
        }
        let over = text.len() - MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES;
        let shrink = over.saturating_add(over / 2).max(1);
        let mut new_len = content.len().saturating_sub(shrink);
        while new_len > 0 && !content.is_char_boundary(new_len) {
            new_len -= 1;
        }
        if new_len == 0 {
            content.clear();
            continue;
        }
        content.truncate(new_len);
        truncated = true;
        if !is_grep {
            next_offset_bytes = offset_bytes + content.len() as u64;
        }
    }
}

/// Model-facing input for `native.program.output_read`.
#[derive(Debug, Clone, Deserialize)]
struct FixedProgramOutputReadInput {
    run_id: String,
    stream: String,
    offset_bytes: Option<u64>,
    limit_bytes: Option<u64>,
    grep_pattern: Option<String>,
}

/// Model-facing input for `native.shell.output_read`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellOutputReadInput {
    artifact_id: String,
    stream: String,
    offset_bytes: Option<u64>,
    limit_bytes: Option<u64>,
    grep_pattern: Option<String>,
}

#[cfg(test)]
mod slice_json_tests {
    use super::*;
    use zen_agent_domain::{ProgramOutputStream, ProgramOutputSlice};

    fn slice(content: &str, next_offset_bytes: u64, truncated: bool) -> ProgramOutputSlice {
        ProgramOutputSlice {
            artifact_id: "run_01".to_owned(),
            stream: ProgramOutputStream::Stdout,
            offset_bytes: 0,
            next_offset_bytes,
            total_bytes: 200_000,
            truncated,
            content: content.to_owned(),
        }
    }

    #[test]
    fn small_slice_passes_through_with_its_cursor() {
        let text = program_output_slice_json(slice("hello\n", 6, true), false).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["contract_kind"], "program_output_slice/v1");
        assert_eq!(value["content"], "hello\n");
        assert_eq!(value["next_offset_bytes"], 6);
        assert_eq!(value["truncated"], true);
        assert_eq!(value["content_trust"], "untrusted_external_tool_output");
    }

    #[test]
    fn quote_heavy_slice_is_shrunk_to_valid_json_within_the_result_ceiling() {
        // A slice of an offloaded JSON document: every quote re-escapes on the way
        // back into the tool result, doubling its wire size.
        let content = "\"".repeat(40_000);
        let text = program_output_slice_json(slice(&content, 40_000, false), false).unwrap();
        assert!(
            text.len() <= MAX_PROGRAM_OUTPUT_SLICE_RESULT_BYTES,
            "serialized slice must stay within 64 KiB, got {}",
            text.len()
        );
        let value: serde_json::Value =
            serde_json::from_str(&text).expect("shrunk slice must stay valid JSON");
        assert_eq!(value["truncated"], true);
        let content_len = value["content"].as_str().unwrap().len();
        assert!(content_len > 0 && content_len < 40_000);
        assert_eq!(
            value["next_offset_bytes"].as_u64().unwrap(),
            content_len as u64,
            "the cursor must follow the shrunk content so paging stays usable"
        );
    }

    #[test]
    fn small_eof_non_grep_slice_still_updates_cursor_when_shrunk_for_json_escaping() {
        let content = "\"".repeat(40_000);
        let eof_slice = ProgramOutputSlice {
            artifact_id: "run_02".to_owned(),
            stream: ProgramOutputStream::Stdout,
            offset_bytes: 0,
            next_offset_bytes: 40_000,
            total_bytes: 40_000,
            truncated: false,
            content,
        };
        let text = program_output_slice_json(eof_slice, false).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let content_len = value["content"].as_str().unwrap().len();
        assert_eq!(value["truncated"], true);
        assert_eq!(value["next_offset_bytes"].as_u64().unwrap(), content_len as u64);
    }
}
