use std::future::Future;

use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    suggested_exact_tool_names, ModelMessage, ModelToolCall, RuntimeEventKind,
    ToolCallCompletedPayload, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
    ToolCallRequestedPayload, ToolRuntimeContractKind, ToolRuntimeOutcome,
    VISIBLE_TOOL_NAME_LIST_CAP,
};
use zen_agent_ports::{ExecutionCancellationSafety, ToolExecutionContext, ToolExecutionResult};

use crate::{
    app::core_types::{
        ExecuteToolCallInput, RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome,
        RegisteredToolExecutionResult, TaskTransitionRecommendation, ToolCallExecutionOutcome,
        ToolCallFailureOutcome, ToolTaskTransitionIntent,
    },
    session::cancellation::{TurnExecutionContext, TurnPhase},
    task::workflow::tool_calls::{
        tool_event_output_projection, tool_failed_output_json,
        tool_failed_output_json_with_evidence, tool_runtime_contract_output_json, ParsedToolPrompt,
    },
};

use super::super::ToolService;

impl ToolService {
    // The dispatcher future includes every backend branch. Construct and pin
    // it here so each admission branch retains only a pointer across await.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_allowed_tool_request(
        &self,
        turn_context: Option<TurnExecutionContext>,
        session: zen_agent_domain::SessionRecord,
        executing_task: zen_agent_domain::TaskRecord,
        tool_prompt: ParsedToolPrompt,
        policy_decision: zen_agent_domain::PolicyDecision,
        sequence_start: i64,
        mcp_mutation_audit: Option<super::McpMutationExecutionAuditContext>,
        scoped_process_continuation: Option<super::PreparedSandboxContinuation>,
        web_approval_binding: Option<crate::retrieval::admission::WebApprovalBinding>,
        sealed_binding: Option<zen_agent_domain::SealedToolBinding>,
        web_research: Option<crate::retrieval::research_dispatch::PreparedWebResearchCall>,
    ) -> impl Future<Output = Result<RegisteredToolExecutionResult>> + Send + '_ {
        Box::pin(self.dispatch_allowed_tool(
            turn_context,
            session,
            executing_task,
            tool_prompt,
            policy_decision,
            sequence_start,
            mcp_mutation_audit,
            scoped_process_continuation,
            web_approval_binding,
            sealed_binding,
            web_research,
        ))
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

    pub(crate) async fn persist_invalid_model_tool_call(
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
                    provider_tool_call_id: Some(input.tool_call.tool_call_id),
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

    pub(crate) async fn persist_unknown_or_invisible_tool_reject(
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
                input_json: if model_tool_call.tool_name.starts_with("mcp.")
                    || model_tool_call.tool_name.starts_with("mcp__")
                {
                    super::mcp_stored_input(&model_tool_call.arguments_json)
                } else {
                    model_tool_call.arguments_json
                },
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
                    provider_tool_call_id: Some(provider_tool_call_id.clone()),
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
            local_tool_call_id: Some(failed_tool_call.tool_call_id),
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

    pub(crate) async fn append_non_executed_tool_outcome(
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

    pub(crate) fn rollback_retrieval_result(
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

    pub(crate) async fn complete_failed_tool_call(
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

    pub(crate) async fn complete_cancelled_tool_call(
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

    pub(crate) fn mark_task_failed(
        &self,
        task: zen_agent_domain::TaskRecord,
        reason: String,
    ) -> ToolTaskTransitionIntent {
        ToolTaskTransitionIntent::MarkTaskFailed { task, reason }
    }

    pub(crate) fn mark_tool_requested_without_runtime_event(
        &self,
        task: zen_agent_domain::TaskRecord,
    ) -> ToolTaskTransitionIntent {
        ToolTaskTransitionIntent::MarkToolRequestedWithoutRuntimeEvent { task }
    }

    pub(crate) fn mark_tool_requested(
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

    pub(crate) fn mark_tool_failed(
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

    pub(crate) fn tool_failure_outcome(
        &self,
        message: impl Into<String>,
        transitions: Vec<ToolTaskTransitionIntent>,
    ) -> ToolCallFailureOutcome {
        ToolCallFailureOutcome::new(message, transitions)
    }

    pub(crate) fn tool_execution_result_to_call_outcome(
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
}

pub(crate) fn registered_tool_call_id(provider_tool_call_id: Option<&str>) -> ToolCallId {
    ToolCallId(
        provider_tool_call_id
            .and_then(|value| Uuid::parse_str(value).ok())
            .unwrap_or_else(Uuid::new_v4),
    )
}

#[cfg(test)]
pub(crate) async fn persist_pending_output_tool_call(
    store: &dyn zen_agent_ports::ToolCallStorePort,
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

pub(crate) fn build_unknown_or_invisible_tool_result_json(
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

pub(crate) async fn await_tool_execution<F>(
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

pub(crate) fn validate_session_tool_binding(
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

pub(crate) fn tool_metadata_for_event(
    tool: Option<&zen_agent_domain::ToolSpec>,
) -> ToolEventMetadata {
    tool.map(ToolEventMetadata::from_tool).unwrap_or_default()
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ToolEventMetadata {
    pub(crate) category: String,
    pub(crate) scope: String,
    pub(crate) permission_level: String,
    pub(crate) toolset: String,
    pub(crate) source: String,
    pub(crate) availability: String,
    pub(crate) requires_approval_hint: bool,
    pub(crate) required_sandbox_capabilities: Vec<String>,
    pub(crate) default_compaction_rule: String,
}

impl ToolEventMetadata {
    pub(super) fn from_tool(tool: &zen_agent_domain::ToolSpec) -> Self {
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
