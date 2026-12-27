use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    McpToolRiskClass, ModelMessage, PolicyDecisionOutcome, PolicyDecisionRecordedPayload,
    RuntimeEventKind, ToolBackend, ToolPermissionLevel, ToolRuntimeContractKind,
    ToolRuntimeOutcome, ToolSource, WorkspaceId,
};
use zen_agent_ports::{ToolExecutionContext, MCP_STDIO_SESSION_CONTEXT_REQUIRED};

use crate::{
    app::{
        constrained_process_descriptor::ConstrainedProcessBuildContext,
        contracts::ToolRuntime,
        core_types::{
            ApprovedToolContinuationInput, PolicyToolApprovalOutcome, PolicyToolApprovalRequest,
            RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
            ScopedProcessApprovalRequest, TaskTransitionRecommendation, ToolCallExecutionOutcome,
        },
        fixed_program_admission::FIXED_PROGRAM_TOOL_NAME,
        opaque_shell_admission::{
            command_classifies_read_only_locally, prepare_opaque_shell,
            shell_approval_display_command, shell_async_execution_options,
            shell_command_and_repeat_intent, OpaqueShellBuildContext,
        },
    },
    session::cancellation::TurnExecutionContext,
    task::workflow::tool_calls::ParsedToolPrompt,
};

pub(crate) use super::admission_helpers::*;
use super::container_dispatcher::outcome::tool_metadata_for_event;
use super::container_dispatcher::process::trusted_mcp_process_session_context;
use super::ToolService;

impl ToolService {
    pub(crate) async fn admit_interaction_call(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        turn: &TurnExecutionContext,
        call: &zen_agent_domain::ModelToolCall,
    ) -> Result<String> {
        use crate::app::tool_hooks::{PreToolUseHookInput, PreToolUseOutcome};
        self.authorize_execution_context(session, task, Some(turn)).await?;
        let spec = self.resolve_registered_tool(session, &call.tool_name, Some(turn)).await?
            .filter(|spec| spec.source == ToolSource::StaticBuiltin && spec.availability == zen_agent_domain::ToolAvailability::Available)
            .ok_or_else(|| anyhow!("interaction.tool_unavailable"))?;
        let outcome = self.deps.tool_hooks.run_pre_tool_use(PreToolUseHookInput {
            session_id: session.session_id.0.to_string(),
            task_id: task.task_id.0.to_string(),
            tool_name: call.tool_name.clone(),
            input_json: call.arguments_json.clone(),
            permission_level: spec.permission_level.clone(),
            plan_mode: self.session_plan_mode(&session.session_id).await?,
        }).await?;
        let PreToolUseOutcome::Proceed { input_json, .. } = outcome else {
            anyhow::bail!("interaction.tool_blocked");
        };
        let request = zen_agent_domain::ToolPolicyRequest::for_tool(
            session.workspace_id.clone(), session.session_id.0.to_string(), task.task_id.0.to_string(), call.tool_name.clone(), 1,
        ).with_registered_tool(&spec);
        let decision = self.deps.policy.evaluate_tool_request(request).await?;
        anyhow::ensure!(decision.outcome == PolicyDecisionOutcome::Allow, "interaction.tool_blocked");
        turn.checkpoint()?;
        Ok(input_json)
    }

    pub(crate) async fn stdio_config(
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

    pub(crate) async fn admit_stdio_connection(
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
        if let Some(registry) = self.deps.mcp_catalog_registry.as_deref() {
            if let Some(raw_config) = registry
                .mcp_operator_config_for_runtime(&context.server_id)
                .await?
            {
                anyhow::ensure!(
                    raw_config.read_only
                        || (!self.deps.team_enforced && self.session_workspace.is_none()),
                    "mcp.mutation.personal_edition_required"
                );
            }
        }
        anyhow::ensure!(
            serde_json::from_str::<serde_json::Value>(&tool_prompt.input_json)?
                == serde_json::json!({}),
            "mcp.stdio.connect_input_invalid"
        );
        let (config, trust) = self
            .stdio_config(&session.workspace_id, &context.server_id)
            .await?;
        anyhow::ensure!(
            config.read_only || (!self.deps.team_enforced && self.session_workspace.is_none()),
            "mcp.mutation.personal_edition_required"
        );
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
                    staging_spec: None,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.into(),
                    sandbox_profile_name: sandbox_profile_name.into(),
                    estimated_tool_units,
                    execution_summary_override: None,
                    reusable_candidate: None,
                    reusable_coverage: None,
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    pub(crate) async fn admit_constrained_process(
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
                    staging_spec: None,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.to_owned(),
                    sandbox_profile_name: sandbox_profile_name.to_owned(),
                    estimated_tool_units,
                    execution_summary_override: None,
                    reusable_candidate,
                    reusable_coverage,
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await
    }

    pub(crate) async fn admit_opaque_shell(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        tool_prompt: &ParsedToolPrompt,
        completion_mode: &str,
        sandbox_profile_name: &str,
        estimated_tool_units: u32,
    ) -> Result<(
        crate::app::scoped_approval_handoff::ScopedApprovalAdmission,
        Option<String>,
    )> {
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
        let now = OffsetDateTime::now_utc();
        let prepared = prepare_opaque_shell(
            &tool_prompt.input_json,
            OpaqueShellBuildContext {
                workspace_id: session.workspace_id.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                authorization_root: session.authorization_root.clone(),
                origin,
                attestation,
                execpolicy: self.deps.execpolicy.clone(),
                ttl_policy: handoff.ttl_policy().clone(),
                now,
                path_probe: None,
                // Mirror the poll/cancel contract: a team session workspace is
                // edition-restricted exactly like team-enforced mode, so async
                // shell options must fail closed at admission too.
                team_enforced: self.deps.team_enforced || self.session_workspace.is_some(),
            },
        )?;
        let shell_options = shell_async_execution_options(&tool_prompt.input_json)?;
        let execpolicy_digest = self.deps.execpolicy.as_deref().map(|policy| policy.digest());
        let approval_command = shell_approval_display_command(
            &tool_prompt.input_json,
            prepared.execpolicy_family.as_deref(),
            execpolicy_digest.as_ref(),
        );
        let classification = if prepared.execpolicy_family.is_some() {
            "read"
        } else if prepared
            .plan
            .risk()
            .classes()
            .contains(&zen_agent_domain::RiskClass::WorkspaceWrite)
        {
            "write"
        } else {
            "opaque"
        };
        let mut argument_shape = serde_json::Map::new();
        argument_shape.insert(
            "execution_plan_digest".to_owned(),
            serde_json::json!(prepared.plan.execution_plan_digest().as_str()),
        );
        argument_shape.insert(
            "cwd_relative".to_owned(),
            serde_json::json!(
                crate::app::opaque_shell_admission::opaque_shell_cwd_relative(
                    &tool_prompt.input_json
                )
                .unwrap_or_else(|| ".".to_owned())
            ),
        );
        argument_shape.insert(
            "classification".to_owned(),
            serde_json::json!(classification),
        );
        argument_shape.insert(
            "timeout_secs".to_owned(),
            serde_json::json!(shell_options.timeout_secs),
        );
        if let Some(family) = prepared.execpolicy_family.as_deref() {
            argument_shape.insert("execpolicy_family".to_owned(), serde_json::json!(family));
            if let Some(digest) = execpolicy_digest.as_ref() {
                argument_shape.insert(
                    "execpolicy_digest".to_owned(),
                    serde_json::json!(digest.as_str()),
                );
            }
        }
        let execution_summary_override = zen_agent_domain::RedactedApprovalSummary::new(
            prepared.plan.tool_name(),
            serde_json::Value::Object(argument_shape).to_string(),
            "[]",
            "{}",
            "{}",
            "{}",
        )?;
        let reusable_candidate = prepared.reusable_candidate;
        let reusable_coverage = prepared.reusable_coverage;
        let admission = handoff
            .admit(
                crate::app::scoped_approval_handoff::ScopedApprovalHandoffInput {
                    ingress,
                    plan: prepared.plan,
                    exec: prepared.exec,
                    staging_spec: prepared.staging_spec,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: tool_prompt
                        .provider_tool_call_id
                        .clone()
                        .unwrap_or_else(|| Uuid::new_v4().to_string()),
                    input_json: tool_prompt.input_json.clone(),
                    completion_mode: completion_mode.to_owned(),
                    sandbox_profile_name: sandbox_profile_name.to_owned(),
                    estimated_tool_units,
                    execution_summary_override: Some(execution_summary_override),
                    reusable_candidate,
                    reusable_coverage,
                    now,
                },
            )
            .await?;
        Ok((admission, approval_command))
    }

    pub(crate) async fn shell_execution_ready(&self) -> bool {
        if self.session_workspace.is_some() {
            return true;
        }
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

    fn maybe_skip_duplicate_shell_request<'a>(
        &'a self,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<Option<ToolCallExecutionOutcome>>> + Send + 'a,
        >,
    > {
        Box::pin(async move {
            let read_only_repeat = match self.deps.execpolicy.as_deref() {
                Some(policy) if !self.deps.team_enforced && self.session_workspace.is_none() => {
                    self.fixed_program_backend_is_native_local().await
                        && self.fixed_program_origin_allowed(&session.session_id).await
                        && command_classifies_read_only_locally(
                            &tool_prompt.input_json,
                            policy,
                            &session.authorization_root,
                        )
                }
                _ => false,
            };
            if read_only_repeat {
                return Ok(None);
            }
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
                        .await
                        .map(Some);
                }
            }
            Ok(None)
        })
    }

    pub(crate) async fn execute_registered_tool_request(
        &self,
        turn_context: Option<TurnExecutionContext>,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        mut tool_prompt: ParsedToolPrompt,
        sequence_start: i64,
        completion_mode: String,
        approval_source: zen_agent_domain::ApprovalSource,
    ) -> Result<ToolCallExecutionOutcome> {
        anyhow::ensure!(
            !tool_prompt.requested_tool_name.starts_with(zen_agent_domain::SUBAGENT_PARENT_TOOL_PREFIX),
            "subagent.not_found_or_forbidden"
        );
        anyhow::ensure!(
            zen_agent_domain::InteractionKind::for_tool(&tool_prompt.requested_tool_name).is_none(),
            "interaction.model_batch_required"
        );
        self.authorize_execution_context(&session, &executing_task, turn_context.as_ref())
            .await?;
        let research = self
            .deps
            .retrieval
            .research_run(&session, &executing_task, turn_context.as_ref())
            .await?
            .is_some();
        anyhow::ensure!(
            !research
                || crate::retrieval::research_run::allowed_tool(&tool_prompt.requested_tool_name),
            "research.tool_not_allowed"
        );
        let registered_tool = self
            .resolve_registered_tool(
                &session,
                &tool_prompt.requested_tool_name,
                turn_context.as_ref(),
            )
            .await?;
        if self.session_workspace.is_some()
            && registered_tool.as_ref().is_some_and(|t| {
                super::container_dispatcher::session_tools::is_local_program(t)
                    || super::container_dispatcher::workspace_tools::is_workspace_tool(&t.name)
                    || super::container_dispatcher::repository_tools::is_repository_tool(&t.name)
            })
        {
            zen_agent_domain::reject_reserved_approval_input_keys(&tool_prompt.input_json)?;
        }
        if self.is_mobile_session(&session).await?
            && !registered_tool
                .as_ref()
                .map(|tool| self.mobile_tool_allowed(tool))
                .transpose()?
                .unwrap_or(false)
        {
            return Err(anyhow::anyhow!("remote.tool.not_allowed"));
        }
        // Run blocking/rewriting PreToolUse hooks (including Plan Mode mutation guard)
        // before creating approvals or touching any execution backend.
        // Skip duplicate invocation if the read-only prefetch path already evaluated PreToolUse.
        let already_prefetched =
            crate::app::services::model_tool_call::has_prefetched_readonly_result(
                &tool_prompt.requested_tool_name,
                &tool_prompt.input_json,
            );
        let pre_hook_permission = registered_tool
            .as_ref()
            .map(|tool| {
                if matches!(
                    tool.risk_class,
                    Some(zen_agent_domain::ToolRiskClass::ExecuteProcess)
                ) || tool.backend == ToolBackend::McpStdio
                {
                    ToolPermissionLevel::Write
                } else {
                    tool.permission_level.clone()
                }
            })
            .unwrap_or(ToolPermissionLevel::Write);
        let plan_mode_active = self.session_plan_mode(&session.session_id).await?;
        if !already_prefetched {
            match self
                .deps
                .tool_hooks
                .run_pre_tool_use(crate::app::tool_hooks::PreToolUseHookInput {
                    session_id: session.session_id.0.to_string(),
                    task_id: executing_task.task_id.0.to_string(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    input_json: tool_prompt.input_json.clone(),
                    permission_level: pre_hook_permission,
                    plan_mode: plan_mode_active,
                })
                .await?
            {
                crate::app::tool_hooks::PreToolUseOutcome::Proceed {
                    input_json,
                    rewritten_by,
                } => {
                    if !rewritten_by.is_empty() && input_json != tool_prompt.input_json {
                        let _: serde_json::Value = serde_json::from_str(&input_json)
                            .map_err(|err| anyhow!("tool_hook.invalid_rewritten_json: {err}"))?;
                        if self.session_workspace.is_some()
                            && registered_tool.as_ref().is_some_and(|t| {
                                super::container_dispatcher::session_tools::is_local_program(t)
                                    || super::container_dispatcher::workspace_tools::is_workspace_tool(
                                        &t.name,
                                    )
                                    || super::container_dispatcher::repository_tools::is_repository_tool(
                                        &t.name,
                                    )
                            })
                        {
                            zen_agent_domain::reject_reserved_approval_input_keys(&input_json)?;
                        }
                    }
                    tool_prompt.input_json = input_json;
                }
                crate::app::tool_hooks::PreToolUseOutcome::Blocked {
                    reason_code,
                    message,
                    ..
                } => {
                    let mut next_sequence_no = sequence_start;
                    if reason_code == "plan_mode.mutation_blocked" {
                        let output_json = serde_json::json!({
                            "status": "not_executed",
                            "not_executed": true,
                            "reason_code": reason_code,
                            "message": message,
                            "next_step": "Present your plan to the user or exit Plan Mode before running mutating tools."
                        })
                        .to_string();
                        self.append_non_executed_tool_outcome(
                            &session.session_id,
                            &mut next_sequence_no,
                            &executing_task.task_id,
                            &executing_task.turn_id,
                            tool_prompt.requested_tool_name.clone(),
                            ToolRuntimeOutcome::Rejected,
                            ToolRuntimeContractKind::ToolFailed,
                            reason_code.clone(),
                            message,
                            reason_code,
                        )
                        .await?;
                        return Ok(ToolCallExecutionOutcome::Completed(
                            RegisteredToolCallAppOutcome::Executed(
                                RegisteredToolExecutionOutcome {
                                    task: executing_task.clone(),
                                    tool_result_message: ModelMessage::tool(
                                        tool_prompt
                                            .provider_tool_call_id
                                            .unwrap_or_else(|| Uuid::new_v4().to_string()),
                                        Some(tool_prompt.requested_tool_name),
                                        output_json,
                                    ),
                                    next_sequence_no,
                                    pending_task_transitions: vec![
                                        self.mark_tool_requested_without_runtime_event(
                                            executing_task,
                                        ),
                                    ],
                                    recommended_task_transition: Some(
                                        TaskTransitionRecommendation::tool_execution_finished(),
                                    ),
                                    is_unknown_or_invisible_reject: false,
                                },
                            ),
                        ));
                    }
                    self.append_non_executed_tool_outcome(
                        &session.session_id,
                        &mut next_sequence_no,
                        &executing_task.task_id,
                        &executing_task.turn_id,
                        tool_prompt.requested_tool_name,
                        ToolRuntimeOutcome::Rejected,
                        ToolRuntimeContractKind::ToolFailed,
                        reason_code.clone(),
                        message,
                        reason_code.clone(),
                    )
                    .await?;
                    let transition = self.mark_tool_failed(
                        &session.session_id,
                        executing_task,
                        reason_code.clone(),
                        &mut next_sequence_no,
                    );
                    return Ok(ToolCallExecutionOutcome::Failed(
                        self.tool_failure_outcome(reason_code, vec![transition]),
                    ));
                }
            }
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
            if let Some(outcome) = self
                .maybe_skip_duplicate_shell_request(
                    session.clone(),
                    executing_task.clone(),
                    tool_prompt.clone(),
                    sequence_start,
                )
                .await?
            {
                return Ok(outcome);
            }
        }
        let tool_metadata = tool_metadata_for_event(registered_tool.as_ref());
        let mut mcp_grant_resolution = None;
        let mut policy_request = zen_agent_domain::ToolPolicyRequest::for_tool(
            session.workspace_id.clone(),
            session.session_id.0.to_string(),
            executing_task.task_id.0.to_string(),
            tool_prompt.requested_tool_name.clone(),
            1,
        );
        if let Some(tool) = registered_tool.as_ref() {
            policy_request = policy_request.with_registered_tool(tool);
            if tool.effective_risk_class() == Some(zen_agent_domain::ToolRiskClass::ExecuteProcess)
                && self.session_workspace.is_some()
            {
                // Missing or invalid configuration stays None and the team
                // evaluator denies it; approval cannot repair a missing binding.
                policy_request.execution_config_digest =
                    self.session_program_binding(&session, tool).await.ok();
            }
        }
        if let Some(tool) = registered_tool
            .as_ref()
            .filter(|tool| tool.source == ToolSource::Mcp)
        {
            if tool.permission_level == ToolPermissionLevel::Read {
                policy_request.mcp_risk_class = Some("read_only".to_owned());
            } else {
                let resolution = self
                    .resolve_mcp_mutation_grant_resolution(
                        &tool_prompt.requested_tool_name,
                        &tool_prompt.input_json,
                    )
                    .await?;
                policy_request.mcp_risk_class = Some(
                    resolution
                        .risk_class
                        .map(|risk| risk.as_str())
                        .unwrap_or("write_workspace")
                        .to_owned(),
                );
                policy_request.mcp_grant_verified = resolution.verified;
                policy_request.mcp_grant_reason = resolution.reason.clone();
                if matches!(
                    resolution.risk_class,
                    Some(McpToolRiskClass::VcsMutation | McpToolRiskClass::WriteExternal)
                ) {
                    policy_request.risk_class = policy_request
                        .risk_class
                        .map(|risk| risk.max(zen_agent_domain::ToolRiskClass::ExternalMutation));
                }
                mcp_grant_resolution = Some(resolution);
            }
        } else if tool_prompt.requested_tool_name.starts_with("mcp.") {
            // Stdio MCP stays out of the catalog projection. Still classify the
            // stored grant so expiry is distinct, and keep a verified grant from
            // becoming execution authority without a contextful process session.
            let resolution = self
                .resolve_mcp_mutation_grant_resolution(
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                )
                .await?;
            policy_request.mcp_risk_class = Some(
                resolution
                    .risk_class
                    .map(|risk| risk.as_str())
                    .unwrap_or("write_workspace")
                    .to_owned(),
            );
            policy_request.mcp_grant_verified = false;
            policy_request.mcp_grant_reason = if resolution.verified {
                if resolution.mutation_scope.is_some() {
                    Some(MCP_STDIO_SESSION_CONTEXT_REQUIRED.to_owned())
                } else {
                    Some("mcp.tool.grant_missing".to_owned())
                }
            } else {
                resolution.reason.clone()
            };
            mcp_grant_resolution = Some(resolution);
        }
        let mut policy_decision = if let Some(tool) = registered_tool.as_ref().filter(|t| {
            t.source == ToolSource::Mcp && t.permission_level == ToolPermissionLevel::Read
        }) {
            if tool.backend == ToolBackend::McpStdio
                && tool.availability == zen_agent_domain::ToolAvailability::Available
            {
                // Trusted SessionWorkspace or approved SandboxProcessBridge stdio
                // catalog; the remote HTTP dispatcher deliberately rejects stdio.
                policy_request.mcp_risk_class = Some("read_only".into());
                self.deps
                    .policy
                    .evaluate_tool_request(policy_request)
                    .await?
            } else {
                crate::mobile_access::dispatch::readonly_policy_decision(
                    self.deps.policy.as_ref(),
                    tool,
                    policy_request,
                )
                .await?
            }
        } else {
            self.deps
                .policy
                .evaluate_tool_request(policy_request)
                .await?
        };
        if self.session_workspace.is_some()
            && policy_decision.policy_revision.is_none()
            && !matches!(policy_decision.outcome, PolicyDecisionOutcome::Deny)
            && registered_tool.as_ref().is_some_and(|tool| {
                matches!(
                    tool.backend,
                    ToolBackend::LocalPluginExecutable | ToolBackend::LocalSkillExecutable
                ) || tool.name == "native.shell.run"
                    || tool.name.ends_with(".__connect")
                    || matches!(
                        tool.name.as_str(),
                        "workspace.save_artifact"
                            | "workspace.publish_document"
                            | "repository.publish_branch"
                    )
            })
        {
            policy_decision.outcome = PolicyDecisionOutcome::RequireApproval;
            if registered_tool.as_ref().is_some_and(|tool| {
                tool.backend == ToolBackend::McpStdio && tool.name.ends_with(".__connect")
            }) {
                policy_decision.sandbox_profile_name = "LOCAL_PROCESS".into();
            }
        }
        let mut next_sequence_no = sequence_start;
        self.deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::PolicyDecisionRecorded,
                serde_json::to_string(&PolicyDecisionRecordedPayload {
                    actor_user_id: turn_context
                        .as_ref()
                        .and_then(TurnExecutionContext::actor)
                        .map(|a| a.user_id().0.to_string()),
                    origin: turn_context
                        .as_ref()
                        .and_then(TurnExecutionContext::actor)
                        .map(|a| a.origin()),
                    task_id: executing_task.task_id.0.to_string(),
                    tool_name: tool_prompt.requested_tool_name.clone(),
                    outcome: match policy_decision.outcome {
                        PolicyDecisionOutcome::Allow => "ALLOW".to_owned(),
                        PolicyDecisionOutcome::RequireApproval => "REQUIRE_APPROVAL".to_owned(),
                        PolicyDecisionOutcome::Deny => "DENY".to_owned(),
                    },
                    reason: policy_decision.reason.clone(),
                    risk_class: policy_decision.risk_class,
                    approval_mode: policy_decision.approval_mode,
                    policy_revision: policy_decision.policy_revision.clone(),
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

        if tool_prompt.requested_tool_name == FIXED_PROGRAM_TOOL_NAME {
            if self.session_workspace.is_some() || self.deps.team_enforced {
                return self
                    .fail_fixed_program_admission(
                        &session,
                        executing_task,
                        tool_prompt.requested_tool_name,
                        "program.team_edition_denied",
                        "Managed CLI execution is only allowed in personal edition.",
                        next_sequence_no,
                    )
                    .await;
            }
            if !self.fixed_program_backend_is_native_local().await {
                return self
                    .fail_fixed_program_admission(
                        &session,
                        executing_task,
                        tool_prompt.requested_tool_name,
                        "program.backend_unsupported",
                        "Managed CLI execution requires a verified local native sandbox backend.",
                        next_sequence_no,
                    )
                    .await;
            }
            if !self.fixed_program_origin_allowed(&session.session_id).await {
                return self
                    .fail_fixed_program_admission(
                        &session,
                        executing_task,
                        tool_prompt.requested_tool_name,
                        "program.origin_denied",
                        "Managed CLI execution is only allowed from interactive local or ACP origins.",
                        next_sequence_no,
                    )
                    .await;
            }
        }

        let Some(tool_spec) = registered_tool.as_ref() else {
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
        if tool_spec.availability == zen_agent_domain::ToolAvailability::Disabled {
            let transition =
                self.mark_task_failed(executing_task, "registered tool is disabled".to_owned());
            return Ok(ToolCallExecutionOutcome::Failed(self.tool_failure_outcome(
                format!(
                    "registered tool is disabled: {}",
                    tool_prompt.requested_tool_name
                ),
                vec![transition],
            )));
        }

        if tool_prompt.requested_tool_name.ends_with(".__connect")
            && self.session_workspace.is_none()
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

        if self.session_workspace.is_none()
            && self
                .deps
                .constrained_process_descriptor
                .as_ref()
                .is_some_and(|descriptor| descriptor.tool_name() == tool_prompt.requested_tool_name)
        {
            let admission = self
                .admit_constrained_process(
                    &session,
                    &executing_task,
                    &tool_prompt,
                    &completion_mode,
                    &policy_decision.sandbox_profile_name,
                    policy_decision.estimated_tool_units,
                )
                .await?;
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
                            None,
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
                        _ => Err(anyhow!("approval.scoped_remembered_authority_forbidden")),
                    }
                }
            };
        }

        if tool_prompt.requested_tool_name == "native.shell.run"
            && self.session_workspace.is_none()
            && matches!(
                policy_decision.outcome,
                PolicyDecisionOutcome::RequireApproval
            )
            && self.deps.scoped_approval_handoff.is_some()
        {
            let (admission, approval_command) = self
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
                crate::app::scoped_approval_handoff::ScopedApprovalAdmission::Reusable(
                    continuation,
                ) => {
                    if continuation.plan().process().operation
                        != zen_agent_domain::ProcessOperationKind::ShellReadOnly
                    {
                        return Err(anyhow!("approval.opaque_shell_reuse_forbidden"));
                    }
                    let outcome = Box::pin(self.execute_allowed_tool_request(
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
                        None,
                        None,
                    ))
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
                            command: approval_command,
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
            };
        }

        if tool_prompt.requested_tool_name == FIXED_PROGRAM_TOOL_NAME {
            return self
                .execute_fixed_program_gate(
                    turn_context,
                    session,
                    executing_task,
                    tool_prompt,
                    policy_decision,
                    next_sequence_no,
                    completion_mode,
                )
                .await;
        }

        if matches!(
            policy_decision.outcome,
            PolicyDecisionOutcome::RequireApproval
        ) {
            if !research
                && matches!(
                    tool_prompt.requested_tool_name.as_str(),
                    "native.web.search" | "native.web.fetch"
                )
            {
                if let (Some(turn), Some(revision)) = (
                    turn_context.as_ref(),
                    self.deps.policy.web_research_policy_revision(&policy_decision),
                ) {
                    let context = ToolExecutionContext {
                        workspace_id: session.workspace_id.clone(),
                        session_id: session.session_id.0.to_string(),
                        task_id: executing_task.task_id.0.to_string(),
                        authorization_root: session.authorization_root.clone(),
                        working_directory: session.working_directory.clone(),
                        sandbox_profile: zen_agent_domain::SandboxProfile::web_retrieval(),
                    };
                    let tool_call_id = zen_agent_domain::ToolCallId(
                        tool_prompt.provider_tool_call_id.as_ref().map_or_else(
                            uuid::Uuid::new_v4,
                            |id| uuid::Uuid::new_v5(&executing_task.task_id.0, id.as_bytes()),
                        ),
                    );
                    if let Ok(research) = self
                        .deps
                        .retrieval
                        .prepare_research_call(
                            &context,
                            &session.owner_id,
                            &tool_prompt.requested_tool_name,
                            &tool_prompt.input_json,
                            turn,
                            tool_call_id,
                            revision,
                        )
                        .await
                    {
                        let result = self
                            .execute_allowed_tool_request(
                                turn_context.clone(),
                                session.clone(),
                                executing_task.clone(),
                                tool_prompt.clone(),
                                policy_decision.clone(),
                                next_sequence_no,
                                None,
                                None,
                                None,
                                None,
                                Some(research),
                            )
                            .await;
                        match result {
                            Ok(outcome) => {
                                return Ok(self.tool_execution_result_to_call_outcome(outcome));
                            }
                            Err(error) => {
                                let fallback = error.downcast::<crate::retrieval::research_dispatch::WebResearchApprovalFallback>()?;
                                next_sequence_no = fallback.next_sequence_no;
                                self.authorize_execution_context(&session, &executing_task, Some(turn))
                                    .await?;
                            }
                        }
                    }
                }
            }
            let mut approval_input_json = tool_prompt.input_json.clone();
            let mut sealed_binding = None;
            if self.session_workspace.is_some()
                && tool_prompt.requested_tool_name == "repository.publish_branch"
            {
                let (args, sealed) = self
                    .freeze_repository_approval(
                        &session,
                        &tool_prompt.input_json,
                        turn_context.as_ref(),
                    )
                    .await?;
                approval_input_json = args;
                sealed_binding = Some(sealed);
            }
            if self.session_workspace.is_some()
                && matches!(
                    tool_prompt.requested_tool_name.as_str(),
                    "workspace.save_artifact" | "workspace.publish_document"
                )
            {
                let (args, sealed) = self
                    .freeze_workspace_approval(
                        &session,
                        &executing_task,
                        &tool_prompt.requested_tool_name,
                        &tool_prompt.input_json,
                        turn_context.as_ref(),
                    )
                    .await?;
                approval_input_json = args;
                sealed_binding = Some(sealed);
            }
            let mut mcp_approval_binding_digest = None;
            let mut mcp_grant_binding_digest = None;
            let mut mcp_mutation_scope = None;
            let mut mcp_network_scope = None;
            let mut mcp_risk_class = None;
            let mut mcp_grant_expires_at = None;
            let mut mcp_preview_summary_json = None;
            let mut mcp_input_digest = None;
            let mut mcp_approval_expires_at = None;
            if registered_tool.as_ref().is_some_and(is_mcp_mutation_tool) {
                let metadata = build_mcp_mutation_approval_metadata_with_resolution(
                    &session.workspace_id,
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                    mcp_grant_resolution.as_ref(),
                )?;
                approval_input_json = metadata.input_json;
                mcp_approval_binding_digest = Some(metadata.binding_digest);
                if mcp_grant_resolution
                    .as_ref()
                    .is_some_and(|resolution| resolution.verified)
                {
                    mcp_grant_binding_digest = Some(metadata.mcp_grant_binding_digest);
                    mcp_mutation_scope = metadata.mutation_scope;
                    mcp_network_scope = metadata.network_scope;
                    mcp_risk_class = metadata.risk_class;
                    mcp_grant_expires_at = metadata.grant_expires_at;
                }
                mcp_preview_summary_json = Some(metadata.preview_summary_json);
                mcp_input_digest = Some(metadata.input_digest);
                mcp_approval_expires_at = Some(metadata.expires_at);
            }
            if self.session_workspace.is_some()
                && super::container_dispatcher::session_tools::is_local_program(tool_spec)
            {
                sealed_binding = Some(zen_agent_domain::SealedToolBinding::SessionProgram {
                    config_digest: self.session_program_binding(&session, tool_spec).await?,
                });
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
            let mut approval_ingress =
                crate::session::api::TrustedIngressContext::from_session_restriction(
                    self.deps
                        .sessions
                        .session_authority_restriction(&session.session_id)
                        .await?,
                );
            if turn_context
                .as_ref()
                .is_some_and(TurnExecutionContext::is_local_workbench)
            {
                approval_ingress = approval_ingress.with_local_workbench_provenance();
            }
            if let Some(actor) = turn_context.as_ref().and_then(TurnExecutionContext::actor) {
                approval_ingress = approval_ingress.with_actor(actor.clone())?;
            }
            return match self
                .deps
                .approvals
                .request_policy_tool_approval(PolicyToolApprovalRequest {
                    web_approval_binding,
                    sealed_binding,
                    ingress: approval_ingress,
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
                    mcp_grant_binding_digest,
                    mcp_mutation_scope,
                    mcp_network_scope,
                    mcp_risk_class,
                    mcp_grant_expires_at,
                    mcp_grant_allows_session: mcp_grant_resolution
                        .as_ref()
                        .is_some_and(|grant| grant.verified && grant.allows_session),
                    mcp_preview_summary_json,
                    mcp_input_digest,
                    mcp_approval_expires_at,
                })
                .await?
            {
                PolicyToolApprovalOutcome::WaitingApproval(approval) => {
                    Ok(ToolCallExecutionOutcome::Completed(
                        RegisteredToolCallAppOutcome::WaitingApproval(approval),
                    ))
                }
                PolicyToolApprovalOutcome::Authorized {
                    binding,
                    request_id,
                    tool_call_id,
                    next_sequence_no,
                } => {
                    let outcome = self
                        .execute_approved(ApprovedToolContinuationInput {
                            policy_decision: binding.policy_decision,
                            web_approval_binding: None,
                            sealed_binding: binding.sealed_binding,
                            turn_context: turn_context
                                .ok_or_else(|| anyhow!("team.execution.denied"))?,
                            approval_request_id: Some(request_id),
                            session,
                            task: executing_task,
                            tool_name: tool_prompt.requested_tool_name,
                            input_json: binding.input_json,
                            provider_tool_call_id: Some(tool_call_id),
                            sandbox_profile_name: binding.sandbox_profile_name,
                            estimated_tool_units: binding.estimated_tool_units,
                            sequence_start: next_sequence_no,
                            mcp_approval_binding_digest: binding.mcp_approval_binding_digest,
                            mcp_grant_binding_digest: binding.mcp_grant_binding_digest,
                            mcp_mutation_scope: binding.mcp_mutation_scope,
                            mcp_network_scope: binding.mcp_network_scope,
                            mcp_risk_class: binding.mcp_risk_class,
                            mcp_grant_expires_at: binding.mcp_grant_expires_at,
                            approval_scope: Some(zen_agent_domain::ApprovalScope::Session),
                            scoped_process_continuation: None,
                        })
                        .await?;
                    Ok(self.tool_execution_result_to_call_outcome(outcome))
                }
            };
        }

        let mut allowed_sealed_binding = None;
        if self.session_workspace.is_some()
            && tool_prompt.requested_tool_name == "workspace.save_artifact"
            && policy_decision.policy_revision.is_some()
        {
            let (args, sealed) = self
                .freeze_workspace_approval(
                    &session,
                    &executing_task,
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                    turn_context.as_ref(),
                )
                .await?;
            tool_prompt.input_json = args;
            allowed_sealed_binding = Some(sealed);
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
                allowed_sealed_binding,
                None,
            )
            .await?;
        Ok(self.tool_execution_result_to_call_outcome(outcome))
    }
}
