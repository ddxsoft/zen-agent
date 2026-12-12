use std::path::PathBuf;

use crate::error::ClientError;
use crate::mapping::{
    map_approval_snapshot, map_assistant_terminal_snapshot, map_background_job_snapshot,
    map_budget_usage_snapshot, map_local_ecosystem_snapshot,
    map_memory_deposition_diagnostics_snapshot, map_memory_recall_citation_snapshot,
    map_memory_recall_tool_diagnostics_snapshot, map_model_reliability_snapshot,
    map_runtime_event_delta_snapshot, map_session_list_item, map_session_snapshot,
    map_task_snapshot, map_tool_diagnostics_snapshot,
};
use crate::snapshots::{
    AssemblyEvidenceV2ClientSnapshot, BudgetEvidenceV2ClientSnapshot,
    CalibrationEvidenceV2ClientSnapshot, CancelTurnOutcomeSnapshot, CancelTurnRequestSnapshot,
    CancelTurnSnapshot, ContextControlEvidenceV2ClientSnapshot,
    ContextEvidenceReasonCountClientSnapshot, ContextEvidenceReasonSnapshot,
    FrontierEvidenceV2ClientSnapshot, RecallEvidenceV2ClientSnapshot,
    ReductionEvidenceV2ClientSnapshot, SemanticFoldEvidenceV2ClientSnapshot,
    SessionDiagnosticsSnapshot, SessionListSnapshot, SessionSnapshot, SessionTranscriptSnapshot,
    SubmitPromptSnapshot, TranscriptItemSnapshot, ValidatedResourcePath,
};
use crate::util::{non_empty, non_zero, non_zero_i64};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    session_control_client::SessionControlClient, CancelTurnOutcome, CancelTurnRequest,
    GetPendingTurnInteractionRequest, GetSessionDiagnosticsRequest, GetSessionRequest,
    GetSessionTranscriptRequest, InterruptSessionRequest, ListSessionsRequest,
    ResolveTurnInteractionRequest, ResumeSessionRequest, StartSessionRequest, SubmitPromptRequest,
    SetSessionPlanModeRequest, ValidateSessionResourcePathRequest,
};
pub use zen_agent_proto::control::{
    resolve_turn_interaction_request::Decision as TurnInteractionDecision, AnswerInteractionText,
    CancelInteraction, ChooseInteractionOption, InteractionCapability, PendingTurnInteraction,
    ApproveInteractionPlan, ReturnInteractionPlan,
};

pub async fn cancel_turn(
    endpoint: String,
    input: CancelTurnRequestSnapshot,
) -> Result<CancelTurnSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .cancel_turn(CancelTurnRequest {
            session_id: input.session_id,
            turn_id: input.turn_id,
            reason: input.reason,
            request_id: input.request_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    let outcome = match CancelTurnOutcome::try_from(reply.outcome).ok() {
        Some(CancelTurnOutcome::Accepted) => CancelTurnOutcomeSnapshot::Accepted,
        Some(CancelTurnOutcome::AlreadyCancelling) => CancelTurnOutcomeSnapshot::AlreadyCancelling,
        Some(CancelTurnOutcome::AlreadyTerminal) => CancelTurnOutcomeSnapshot::AlreadyTerminal,
        Some(CancelTurnOutcome::NotFound) => CancelTurnOutcomeSnapshot::NotFound,
        _ => {
            return Err(ClientError::InvalidResponse {
                message: "cancel turn outcome missing".to_owned(),
            });
        }
    };
    Ok(CancelTurnSnapshot {
        session_id: reply.session_id,
        turn_id: reply.turn_id,
        outcome,
        terminal_state: (!reply.terminal_state.is_empty()).then_some(reply.terminal_state),
        last_event_sequence: reply.last_event_sequence,
    })
}

pub async fn start_session(endpoint: String) -> Result<SessionSnapshot, ClientError> {
    start_session_request(endpoint, String::new()).await
}

pub async fn start_session_in_directory(
    endpoint: String,
    working_directory: PathBuf,
) -> Result<SessionSnapshot, ClientError> {
    start_session_request(endpoint, working_directory.to_string_lossy().to_string()).await
}

async fn start_session_request(
    endpoint: String,
    working_directory: String,
) -> Result<SessionSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .start_session(StartSessionRequest { working_directory })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
        authorization_root: reply.authorization_root.into(),
        working_directory: reply.working_directory.into(),
    })
}

pub async fn validate_session_resource_path(
    endpoint: String,
    session_id: String,
    candidate: PathBuf,
) -> Result<ValidatedResourcePath, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .validate_session_resource_path(ValidateSessionResourcePathRequest {
            session_id,
            candidate_path: candidate.to_string_lossy().to_string(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(ValidatedResourcePath {
        canonical_path: reply.canonical_path.into(),
    })
}

pub async fn submit_prompt(
    endpoint: String,
    session_id: String,
    prompt_text: String,
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_with_skills(endpoint, session_id, prompt_text, Vec::new()).await
}

pub async fn submit_prompt_with_skills(
    endpoint: String,
    session_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_request(
        endpoint,
        session_id,
        String::new(),
        prompt_text,
        skill_names,
    )
    .await
}

pub async fn submit_prompt_with_turn(
    endpoint: String,
    session_id: String,
    turn_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_request(endpoint, session_id, turn_id, prompt_text, skill_names).await
}

pub async fn submit_prompt_with_interactions(
    endpoint: String,
    session_id: String,
    turn_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
    capabilities: &[InteractionCapability],
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_rpc(
        endpoint,
        session_id,
        turn_id,
        prompt_text,
        skill_names,
        false,
        capabilities,
        None,
    )
    .await
}

pub async fn submit_prompt_with_readonly_subagents(
    endpoint: String, session_id: String, prompt_text: String, skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_rpc(
        endpoint, session_id, String::new(), prompt_text, skill_names, false, &[],
        Some("readonly"),
    ).await
}

pub async fn submit_prompt_with_web_research_subagents(endpoint:String,session_id:String,prompt_text:String,skill_names:Vec<String>)
    ->Result<SubmitPromptSnapshot,ClientError>{
    submit_prompt_rpc(endpoint,session_id,String::new(),prompt_text,skill_names,false,&[],Some("web_research")).await
}

pub async fn fetch_pending_turn_interaction(
    endpoint: &str,
    session_id: &str,
) -> Result<Option<PendingTurnInteraction>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint).await?;
    match SessionControlClient::new(channel)
        .get_pending_turn_interaction(GetPendingTurnInteractionRequest {
            session_id: session_id.to_owned(),
        })
        .await
    {
        Ok(reply) => Ok(reply.into_inner().interaction),
        Err(status)
            if matches!(
                status.code(),
                tonic::Code::Unimplemented | tonic::Code::NotFound
            ) =>
        {
            Ok(None)
        }
        Err(status) => Err(crate::connect::map_status(status)),
    }
}

pub async fn resolve_turn_interaction(
    endpoint: &str,
    interaction: &PendingTurnInteraction,
    decision: TurnInteractionDecision,
) -> Result<(), ClientError> {
    let channel = crate::connect::connect_channel(endpoint).await?;
    SessionControlClient::new(channel)
        .resolve_turn_interaction(ResolveTurnInteractionRequest {
            session_id: interaction.session_id.clone(),
            interaction_id: interaction.interaction_id.clone(),
            expected_revision: interaction.revision,
            decision: Some(decision),
        })
        .await
        .map_err(crate::connect::map_status)?;
    Ok(())
}

pub async fn set_session_plan_mode(
    endpoint: &str,
    session_id: &str,
    enabled: bool,
) -> Result<bool, ClientError> {
    let channel = crate::connect::connect_channel(endpoint).await?;
    let reply = SessionControlClient::new(channel)
        .set_session_plan_mode(SetSessionPlanModeRequest {
            session_id: session_id.to_owned(),
            enabled,
        })
        .await
        .map_err(crate::connect::map_status)?;
    Ok(reply.into_inner().enabled)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct PlanReviewInteraction {
    pub plan_id: String,
    pub plan_revision: u64,
    pub digest: String,
    pub markdown: String,
}

impl PlanReviewInteraction {
    pub fn parse(interaction: &PendingTurnInteraction) -> Result<Self, ClientError> {
        if interaction.kind == InteractionCapability::PlanReview as i32 {
            if let Ok(plan) = serde_json::from_str(&interaction.payload_json) {
                return Ok(plan);
            }
        }
        Err(ClientError::InvalidResponse { message: "invalid plan review interaction".to_owned() })
    }
}

pub fn parse_turn_interaction_decision(
    interaction: &PendingTurnInteraction,
    answer: &str,
) -> Option<TurnInteractionDecision> {
    if answer == "/cancel" {
        return Some(TurnInteractionDecision::CancelInteraction(CancelInteraction {}));
    }
    if let Ok(plan) = PlanReviewInteraction::parse(interaction) {
        if answer == "/approve" {
            return Some(TurnInteractionDecision::ApprovePlan(ApproveInteractionPlan {
                plan_id: plan.plan_id, plan_revision: plan.plan_revision, digest: plan.digest,
            }));
        }
        let feedback = answer.strip_prefix("/return ")?.trim();
        return (!feedback.is_empty() && feedback.len() <= 4096).then(|| {
            TurnInteractionDecision::ReturnPlan(ReturnInteractionPlan {
                plan_id: plan.plan_id, plan_revision: plan.plan_revision, digest: plan.digest,
                feedback: feedback.to_owned(),
            })
        });
    }
    let question = QuestionInteraction::parse(interaction).ok()?;
    let option = answer.parse::<usize>().ok().and_then(|index| index.checked_sub(1))
        .and_then(|index| question.options.get(index));
    if let Some(option) = option {
        return Some(TurnInteractionDecision::ChooseOption(ChooseInteractionOption { option_id: option.id.clone() }));
    }
    (question.allows_text() && !answer.is_empty() && answer.len() <= 4096)
        .then(|| TurnInteractionDecision::AnswerText(AnswerInteractionText { text: answer.to_owned() }))
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct QuestionInteraction {
    pub question: String,
    pub options: Vec<QuestionInteractionOption>,
    pub allow_free_text: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct QuestionInteractionOption {
    pub id: String,
    pub label: String,
}

impl QuestionInteraction {
    pub fn allows_text(&self) -> bool {
        self.options.is_empty() || self.allow_free_text.unwrap_or(false)
    }

    pub fn parse(interaction: &PendingTurnInteraction) -> Result<Self, ClientError> {
        if interaction.kind == InteractionCapability::Question as i32 {
            if let Ok(question) = serde_json::from_str(&interaction.payload_json) {
                return Ok(question);
            }
        }
        Err(ClientError::InvalidResponse {
            message: "invalid question interaction".to_owned(),
        })
    }
}

pub async fn submit_acp_prompt(
    endpoint: String,
    session_id: String,
    turn_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_rpc(
        endpoint,
        session_id,
        turn_id,
        prompt_text,
        skill_names,
        true,
        &[],
        None,
    )
    .await
}

async fn submit_prompt_request(
    endpoint: String,
    session_id: String,
    turn_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    submit_prompt_rpc(
        endpoint,
        session_id,
        turn_id,
        prompt_text,
        skill_names,
        false,
        &[],
        None,
    )
    .await
}

fn submit_prompt_transport_policy(subagent_preset: Option<&str>) -> crate::connect::TransportPolicy {
    let mut policy = crate::connect::TransportPolicy::default();
    if subagent_preset == Some("readonly") {
        // The synchronous reply can outlive the 300-second approval window
        // while the parent runs its remaining model calls and combines results.
        policy.request_timeout = std::time::Duration::from_secs(600);
    }
    policy
}

#[cfg(test)]
mod submit_prompt_transport_tests {
    use super::submit_prompt_transport_policy;
    use crate::connect::TransportPolicy;
    use std::time::Duration;

    #[test]
    fn readonly_submit_covers_the_delegated_approval_window() {
        let ordinary = submit_prompt_transport_policy(None);
        let readonly = submit_prompt_transport_policy(Some("readonly"));

        assert_eq!(ordinary, TransportPolicy::default());
        assert_eq!(readonly.connect_timeout, ordinary.connect_timeout);
        assert!(readonly.request_timeout > Duration::from_secs(300 + 120));
    }
}

async fn submit_prompt_rpc(
    endpoint: String,
    session_id: String,
    turn_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
    acp: bool,
    capabilities: &[InteractionCapability],
    subagent_preset: Option<&str>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    let channel = crate::connect::connect_channel_with_policy(
        endpoint.as_str(),
        submit_prompt_transport_policy(subagent_preset),
    )
    .await?;
    let mut session = SessionControlClient::new(channel);
    let request = SubmitPromptRequest {
        session_id,
        prompt_text,
        skill_names,
        turn_id,
        subagent_preset: subagent_preset.map(str::to_owned),
        interaction_capabilities: capabilities
            .iter()
            .map(|capability| *capability as i32)
            .collect(),
    };
    let reply = if acp {
        session.submit_acp_prompt(request).await
    } else {
        session.submit_prompt(request).await
    }
    .map_err(crate::connect::map_status)?
    .into_inner();

    Ok(SubmitPromptSnapshot {
        session_id: reply.session_id,
        turn_id: reply.turn_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        assistant_text: reply.assistant_text,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        approval_request_id: reply.approval_request_id,
        approval_request_state: reply.approval_request_state,
        background_job_id: reply.background_job_id,
        background_job_state: reply.background_job_state,
        applied_skills: reply.applied_skills,
    })
}

pub async fn fetch_session_transcript(
    endpoint: String,
    session_id: String,
) -> Result<SessionTranscriptSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .get_session_transcript(GetSessionTranscriptRequest { session_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(SessionTranscriptSnapshot {
        session_id: reply.session_id,
        items: reply
            .items
            .into_iter()
            .map(|item| TranscriptItemSnapshot {
                sequence_no: item.sequence_no,
                role: item.role,
                text: item.text,
                source_event_type: item.source_event_type,
                recorded_at: item.recorded_at,
            })
            .collect(),
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
    })
}

pub async fn fetch_session_snapshot(
    endpoint: String,
    session_id: String,
) -> Result<SessionSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .get_session(GetSessionRequest { session_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
        authorization_root: reply.authorization_root.into(),
        working_directory: reply.working_directory.into(),
    })
}

pub(crate) async fn fetch_execution_todo(
    endpoint: &str,
    session_id: &str,
) -> Result<Option<crate::snapshots::ExecutionTodoSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint).await?;
    let reply = SessionControlClient::new(channel)
        .get_session(GetSessionRequest { session_id: session_id.to_owned() })
        .await.map_err(crate::connect::map_status)?.into_inner();
    if reply.session_id != session_id {
        return Err(ClientError::InvalidResponse { message: "session identity mismatch".to_owned() });
    }
    Ok(reply.execution_todo.map(|todo| crate::snapshots::ExecutionTodoSnapshot {
        revision: todo.revision,
        items: todo.items.into_iter().map(|item| crate::snapshots::ExecutionTodoItemSnapshot {
            id: item.id,
            text: item.text,
            status: item.status,
        }).collect(),
    }))
}

pub async fn list_sessions(
    endpoint: String,
    limit: u32,
    status_filter: Option<String>,
) -> Result<SessionListSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .list_sessions(ListSessionsRequest {
            limit,
            status_filter: status_filter.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(SessionListSnapshot {
        items: reply.items.into_iter().map(map_session_list_item).collect(),
    })
}

pub async fn get_session_diagnostics(
    endpoint: String,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<SessionDiagnosticsSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no,
            limit,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    let context_control_evidence_v2 = reply
        .context_control_evidence_v2
        .map(map_context_control_evidence_v2);

    Ok(SessionDiagnosticsSnapshot {
        session: map_session_snapshot(reply.session.ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "session should exist".to_owned(),
        })?),
        latest_task: reply.latest_task.map(map_task_snapshot),
        latest_approval: reply.latest_approval.map(map_approval_snapshot),
        latest_background_job: reply.latest_background_job.map(map_background_job_snapshot),
        tool_diagnostics: reply.tool_diagnostics.map(map_tool_diagnostics_snapshot),
        local_ecosystem: reply.local_ecosystem.map(map_local_ecosystem_snapshot),
        budget_usage: map_budget_usage_snapshot(reply.budget_usage.ok_or_else(|| {
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: "budget should exist".to_owned(),
            }
        })?),
        runtime_events: reply
            .runtime_events
            .into_iter()
            .map(map_runtime_event_delta_snapshot)
            .collect(),
        latest_thinking_delta_count: non_zero(reply.latest_thinking_delta_count),
        latest_thinking_event_summary: non_empty(reply.latest_thinking_event_summary),
        latest_provider_usage_summary: non_empty(reply.latest_provider_usage_summary),
        latest_provider_cost_summary: non_empty(reply.latest_provider_cost_summary),
        latest_context_pressure_state: non_empty(reply.latest_context_pressure_state),
        latest_context_used_units: non_zero(reply.latest_context_used_units),
        latest_context_max_units: non_zero(reply.latest_context_max_units),
        context_effective_units_before: non_zero(reply.context_effective_units_before),
        context_effective_units_after: non_zero(reply.context_effective_units_after),
        reduction_apply_mode: non_empty(reply.reduction_apply_mode),
        reduction_apply_degraded_reason: non_empty(reply.reduction_apply_degraded_reason),
        context_control_evidence_v2,
        context_evidence_authority_source: non_empty(reply.context_evidence_authority_source),
        context_evidence_conflict_count: reply.context_evidence_conflict_count,
        context_evidence_degraded_reason: non_empty(reply.context_evidence_degraded_reason),
        model_reliability: reply.model_reliability.map(map_model_reliability_snapshot),
        assistant_terminal: reply
            .assistant_terminal
            .map(map_assistant_terminal_snapshot),
        memory_recall_state: non_empty(reply.memory_recall_state),
        memory_recall_count: non_zero(reply.memory_recall_count),
        latest_memory_recall_summary: non_empty(reply.latest_memory_recall_summary),
        memory_recall_citations: reply
            .memory_recall_citations
            .into_iter()
            .map(map_memory_recall_citation_snapshot)
            .collect(),
        memory_recall_adapter_path: non_empty(reply.memory_recall_adapter_path),
        memory_recall_candidate_count: non_zero(reply.memory_recall_candidate_count),
        memory_recall_scored_count: non_zero(reply.memory_recall_scored_count),
        memory_recall_post_min_score_count: non_zero(reply.memory_recall_post_min_score_count),
        memory_recall_selected_count: non_zero(reply.memory_recall_selected_count),
        memory_recall_zero_match_bucket: non_empty(reply.memory_recall_zero_match_bucket),
        memory_recall_degraded_reason: non_empty(reply.memory_recall_degraded_reason),
        memory_recall_top_result_breakdown: non_empty(reply.memory_recall_top_result_breakdown),
        tool_rule_projection_state: non_empty(reply.tool_rule_projection_state),
        tool_rule_projection_count: non_zero(reply.tool_rule_projection_count),
        tool_rule_projection_rendered_chars: non_zero(reply.tool_rule_projection_rendered_chars),
        tool_rule_projection_truncated: Some(reply.tool_rule_projection_truncated),
        tool_rule_projection_note: non_empty(reply.tool_rule_projection_note),
        memory_deposition: reply
            .memory_deposition
            .map(map_memory_deposition_diagnostics_snapshot),
        memory_recall_tool: reply
            .memory_recall_tool
            .map(map_memory_recall_tool_diagnostics_snapshot),
        memory_write_state: non_empty(reply.memory_write_state),
        recovery_projection_state: non_empty(reply.recovery_projection_state),
        latest_compression_summary: non_empty(reply.latest_compression_summary),
        latest_checkpoint_id: non_empty(reply.latest_checkpoint_id),
        latest_checkpoint_layer: non_empty(reply.latest_checkpoint_layer),
        latest_checkpoint_trigger_reason: non_empty(reply.latest_checkpoint_trigger_reason),
        latest_checkpoint_source_sequence_start: non_zero_i64(
            reply.latest_checkpoint_source_sequence_start,
        ),
        latest_checkpoint_source_sequence_end: non_zero_i64(
            reply.latest_checkpoint_source_sequence_end,
        ),
        latest_checkpoint_gap: non_zero_i64(reply.latest_checkpoint_gap),
        microcompact_available: Some(reply.microcompact_available),
        reactive_retry_available: Some(reply.reactive_retry_available),
        latest_retry_attempt_id: non_empty(reply.latest_retry_attempt_id),
        latest_retry_state: non_empty(reply.latest_retry_state),
        latest_retry_trigger_error: non_empty(reply.latest_retry_trigger_error),
        latest_retry_input_units_before: non_zero(reply.latest_retry_input_units_before),
        latest_retry_input_units_after: non_zero(reply.latest_retry_input_units_after),
        llm_compaction_policy_enabled: Some(reply.llm_compaction_policy_enabled),
        llm_compaction_configured_mode: non_empty(reply.llm_compaction_configured_mode),
        llm_compaction_active_mode: non_empty(reply.llm_compaction_active_mode),
        llm_compaction_breaker_state: non_empty(reply.llm_compaction_breaker_state),
        llm_compaction_breaker_reason: non_empty(reply.llm_compaction_breaker_reason),
        llm_compaction_consecutive_failures: non_zero(reply.llm_compaction_consecutive_failures),
        latest_llm_compaction_attempt_id: non_empty(reply.latest_llm_compaction_attempt_id),
        latest_llm_compaction_attempt_layer: non_empty(reply.latest_llm_compaction_attempt_layer),
        latest_llm_compaction_attempt_state: non_empty(reply.latest_llm_compaction_attempt_state),
        latest_llm_compaction_provider: non_empty(reply.latest_llm_compaction_provider),
        latest_llm_compaction_model: non_empty(reply.latest_llm_compaction_model),
        latest_llm_compaction_input_units: non_zero(reply.latest_llm_compaction_input_units),
        latest_llm_compaction_output_units: non_zero(reply.latest_llm_compaction_output_units),
        latest_llm_compaction_fallback_reason: non_empty(
            reply.latest_llm_compaction_fallback_reason,
        ),
        latest_llm_compaction_validation_failure: non_empty(
            reply.latest_llm_compaction_validation_failure,
        ),
        latest_llm_compaction_cost_micros: (reply.latest_llm_compaction_cost_micros != 0)
            .then_some(reply.latest_llm_compaction_cost_micros),
        llm_compaction_deterministic_fallback_available: Some(
            reply.llm_compaction_deterministic_fallback_available,
        ),
        latest_provider_error_category: non_empty(reply.latest_provider_error_category),
        latest_provider_error_message: non_empty(reply.latest_provider_error_message),
        latest_provider_error_provider: non_empty(reply.latest_provider_error_provider),
        latest_provider_error_model: non_empty(reply.latest_provider_error_model),
        latest_provider_error_note: non_empty(reply.latest_provider_error_note),
        active_provider: non_empty(reply.active_provider),
        active_model: non_empty(reply.active_model),
        active_streaming_state: non_empty(reply.active_streaming_state),
        active_streaming_unsupported_reason: reply.active_streaming_unsupported_reason,
        active_tool_calls_state: non_empty(reply.active_tool_calls_state),
        active_tool_calls_unsupported_reason: reply.active_tool_calls_unsupported_reason,
        active_max_context_units: reply.active_max_context_units,
        latest_policy_tool_category: non_empty(reply.latest_policy_tool_category),
        latest_policy_tool_scope: non_empty(reply.latest_policy_tool_scope),
        latest_policy_tool_permission_level: non_empty(reply.latest_policy_tool_permission_level),
        latest_policy_tool_toolset: non_empty(reply.latest_policy_tool_toolset),
        latest_policy_tool_source: non_empty(reply.latest_policy_tool_source),
        latest_policy_tool_availability: non_empty(reply.latest_policy_tool_availability),
        latest_policy_requires_approval_hint: Some(reply.latest_policy_requires_approval_hint),
        latest_sandbox_required_capabilities: reply.latest_sandbox_required_capabilities,
        latest_sandbox_tool_permission_level: non_empty(reply.latest_sandbox_tool_permission_level),
        latest_sandbox_tool_toolset: non_empty(reply.latest_sandbox_tool_toolset),
        latest_budget_tool_toolset: non_empty(reply.latest_budget_tool_toolset),
        latest_budget_tool_source: non_empty(reply.latest_budget_tool_source),
        latest_budget_default_compaction_rule: non_empty(
            reply.latest_budget_default_compaction_rule,
        ),
        latest_tool_name: reply.latest_tool_name,
        latest_tool_outcome: reply.latest_tool_outcome,
        latest_tool_contract_kind: reply.latest_tool_contract_kind,
        latest_tool_not_executed: reply.latest_tool_not_executed,
        latest_tool_message: reply.latest_tool_message,
        latest_failure_chain: non_empty(reply.latest_failure_chain),
        latest_stuck_reason: non_empty(reply.latest_stuck_reason),
        latest_recovery_path: non_empty(reply.latest_recovery_path),
        latest_replay_rebuild_source: non_empty(reply.latest_replay_rebuild_source),
        latest_experience_id: non_empty(reply.latest_experience_id),
        latest_experience_outcome: non_empty(reply.latest_experience_outcome),
        latest_experience_extraction_status: non_empty(reply.latest_experience_extraction_status),
        latest_experience_summary: non_empty(reply.latest_experience_summary),
        latest_channel_message_id: non_empty(reply.latest_channel_message_id),
        latest_channel_user_id: non_empty(reply.latest_channel_user_id),
        latest_channel_identity_binding_id: non_empty(reply.latest_channel_identity_binding_id),
        latest_channel_thread_binding_id: non_empty(reply.latest_channel_thread_binding_id),
        latest_channel_attachment_skipped_reason: non_empty(
            reply.latest_channel_attachment_skipped_reason,
        ),
        latest_channel_ingress_diagnostic_id: non_empty(reply.latest_channel_ingress_diagnostic_id),
        latest_channel_source_event_id: non_empty(reply.latest_channel_source_event_id),
        profile_context_state: non_empty(reply.profile_context_state),
        profile_context_count: non_zero(reply.profile_context_count),
        active_skill_version_count: non_zero(reply.active_skill_version_count),
        latest_active_skill_version_ids: reply.latest_active_skill_version_ids,
        skill_context_state: non_empty(reply.skill_context_state),
        learning_intent_count: non_zero(reply.learning_intent_count),
        pending_learning_intent_count: non_zero(reply.pending_learning_intent_count),
        latest_learning_intent_kind: non_empty(reply.latest_learning_intent_kind),
        latest_learning_intent_state: non_empty(reply.latest_learning_intent_state),
        latest_learning_route_target: non_empty(reply.latest_learning_route_target),
        learning_degraded_reason: non_empty(reply.learning_degraded_reason),
    })
}

pub async fn interrupt_session(
    endpoint: String,
    session_id: String,
) -> Result<SessionSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .interrupt_session(InterruptSessionRequest { session_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
        authorization_root: reply.authorization_root.into(),
        working_directory: reply.working_directory.into(),
    })
}

pub async fn resume_session(
    endpoint: String,
    session_id: String,
) -> Result<SessionSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .resume_session(ResumeSessionRequest { session_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(SessionSnapshot {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        runtime_event_count: reply.runtime_event_count,
        last_event_type: reply.last_event_type,
        authorization_root: reply.authorization_root.into(),
        working_directory: reply.working_directory.into(),
    })
}

#[allow(dead_code)] // Kept in lockstep with the complete wire category contract.
#[derive(Clone, Copy)]
enum ContextEvidenceReasonCategory {
    ContextBudgetDegraded,
    ContextDecision,
    ContextPlanningNormalization,
    ReductionStage,
    ReductionSkip,
    ReductionDegraded,
    FinalGuard,
    FrontierRuntime,
    FrontierSkip,
    FrontierTerminal,
    RecallChannelDegraded,
    RecallDecision,
    RecallRuntime,
    CalibrationEstimate,
    CalibrationRuntime,
    CalibrationInvalid,
}

impl ContextEvidenceReasonCategory {
    fn values(self) -> &'static [&'static str] {
        match self {
            Self::ContextBudgetDegraded => &["provider_window_missing_fallback"],
            Self::ContextDecision => &[
                "required_candidate",
                "explicit_unit_cap",
                "explicit_byte_cap",
                "budget_exhausted",
                "lower_priority",
                "lower_relevance",
                "minimum_allocation_unsatisfied",
                "critical_input_exceeds_budget",
                "provider_window_missing_fallback",
            ],
            Self::ContextPlanningNormalization => {
                &["pipeline_requires_planner", "planner_requires_pipeline"]
            }
            Self::ReductionStage => &[
                "tool_projection_reload",
                "microcompact",
                "deterministic_autocompact",
                "transcript_llm_autocompact",
            ],
            Self::ReductionSkip => &[
                "below_soft_trigger",
                "disabled_by_policy",
                "replay_range_covered",
                "no_eligible_input",
                "breaker_open",
            ],
            Self::ReductionDegraded => &[
                "stage_failed_continue",
                "provisional_request_view",
                "remeasure_failed",
            ],
            Self::FinalGuard => &[
                "within_hard_limit",
                "reduction_still_available",
                "final_hard_limit_exceeded",
                "envelope_invalid",
                "pipeline_incomplete_at_provider_boundary",
            ],
            Self::FrontierRuntime => &[
                "release_default_selected",
                "explicit_workspace_override",
                "kill_switch_enabled",
                "missing_workspace_override",
                "malformed_workspace_override",
                "unsupported_workspace_override",
                "policy_store_read_degraded",
                "promotion_gate_not_satisfied",
            ],
            Self::FrontierSkip => &[
                "not_triggered",
                "replay_already_within_target",
                "no_foldable_prefix",
                "legacy_projection_unsafe",
                "summary_schema_invalid",
                "summary_budget_exceeded",
                "projection_budget_exceeded",
                "secret_like_content",
                "no_measurable_benefit",
            ],
            Self::FrontierTerminal => &[
                "invalid_base_identity",
                "non_contiguous_replay",
                "protected_floor_before_target",
                "candidate_not_monotonic",
                "checkpoint_delta_mismatch",
                "candidate_rerender_failed",
                "protected_message_lost",
            ],
            Self::RecallChannelDegraded => &[
                "io_timeout",
                "io_failure",
                "payload_limit_exceeded",
                "provider_native_prefilter",
                "unsupported",
            ],
            Self::RecallDecision => &[
                "selected",
                "duplicate_merged",
                "below_relevance_gate",
                "top_k_exceeded",
                "retrieval_budget_exceeded",
                "planner_budget_exceeded",
                "channel_degraded",
                "invalid_channel_score",
                "authoritative_record_missing",
                "authoritative_store_degraded",
                "knowledge_identity_conflict",
                "knowledge_content_alias",
            ],
            Self::RecallRuntime => &[
                "legacy_configured",
                "shadow_configured",
                "canary_selected",
                "canary_not_selected",
                "release_default",
                "kill_switch",
            ],
            Self::CalibrationEstimate => &[
                "missing_state",
                "policy_revision_mismatch",
                "under_sample_floor",
                "active",
                "arithmetic_overflow",
            ],
            Self::CalibrationRuntime => &[
                "kill_switch",
                "diagnostics_only",
                "shadow",
                "canary_not_selected",
                "canary_selected",
                "release_default",
                "missing_state",
                "policy_revision_mismatch",
                "under_sample_floor",
                "store_read_failed",
                "invalid_configuration",
            ],
            Self::CalibrationInvalid => &[
                "invocation_mismatch",
                "provider_mismatch",
                "model_mismatch",
                "zero_estimate",
                "zero_actual_usage",
                "arithmetic_overflow",
                "policy_invalid",
            ],
        }
    }
}

fn map_context_control_evidence_v2(
    evidence: zen_agent_proto::control::ContextControlEvidenceV2Snapshot,
) -> ContextControlEvidenceV2ClientSnapshot {
    ContextControlEvidenceV2ClientSnapshot {
        schema_revision: evidence.schema_revision,
        budget: evidence.budget.map(map_budget_evidence_v2),
        assembly: evidence.assembly.map(map_assembly_evidence_v2),
        reduction: evidence.reduction.map(map_reduction_evidence_v2),
        frontier: evidence.frontier.map(map_frontier_evidence_v2),
        recall: evidence.recall.map(map_recall_evidence_v2),
        calibration: evidence.calibration.map(map_calibration_evidence_v2),
    }
}

fn map_budget_evidence_v2(
    section: zen_agent_proto::control::BudgetEvidenceV2Snapshot,
) -> BudgetEvidenceV2ClientSnapshot {
    BudgetEvidenceV2ClientSnapshot {
        section_schema_revision: section.section_schema_revision,
        estimator_revision: section.estimator_revision,
        provider_window_units: section.provider_window_units,
        output_reserve_units: section.output_reserve_units,
        protocol_overhead_units: section.protocol_overhead_units,
        hard_input_limit_units: section.hard_input_limit_units,
        raw_estimated_input_units: section.raw_estimated_input_units,
        effective_estimated_input_units: section.effective_estimated_input_units,
        pressure_state: section.pressure_state,
        degraded_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::ContextBudgetDegraded,
            section.degraded_reason,
        ),
        final_guard_evaluation: section.final_guard_evaluation,
        final_guard_state: non_empty(section.final_guard_state),
        final_guard_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::FinalGuard,
            section.final_guard_reason,
        ),
        provider_call_allowed: section.provider_call_allowed,
    }
}

fn map_assembly_evidence_v2(
    section: zen_agent_proto::control::AssemblyEvidenceV2Snapshot,
) -> AssemblyEvidenceV2ClientSnapshot {
    AssemblyEvidenceV2ClientSnapshot {
        section_schema_revision: section.section_schema_revision,
        request_source: section.request_source,
        policy_source: section.policy_source,
        normalization_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::ContextPlanningNormalization,
            section.normalization_reason,
        ),
        candidate_count: section.candidate_count,
        decision_count: section.decision_count,
        selected_candidate_count: section.selected_candidate_count,
        dropped_candidate_count: section.dropped_candidate_count,
        decision_reason_counts: section
            .decision_reason_counts
            .into_iter()
            .map(|value| ContextEvidenceReasonCountClientSnapshot {
                reason: map_required_context_reason(
                    ContextEvidenceReasonCategory::ContextDecision,
                    &value.reason,
                ),
                count: value.count,
            })
            .collect(),
        estimated_input_units: section.estimated_input_units,
        rendered_input_units: section.rendered_input_units,
        estimate_drift_units: section.estimate_drift_units,
        requires_reduction: section.requires_reduction,
        planning_latency_micros: section.planning_latency_micros,
    }
}

fn map_reduction_evidence_v2(
    section: zen_agent_proto::control::ReductionEvidenceV2Snapshot,
) -> ReductionEvidenceV2ClientSnapshot {
    ReductionEvidenceV2ClientSnapshot {
        section_schema_revision: section.section_schema_revision,
        invocation: section.invocation,
        apply_mode: section.apply_mode,
        effective_units_before: section.effective_units_before,
        effective_units_after: section.effective_units_after,
        applied_stages: map_context_reason_values(
            ContextEvidenceReasonCategory::ReductionStage,
            section.applied_stages,
        ),
        skipped_reasons: map_context_reason_values(
            ContextEvidenceReasonCategory::ReductionSkip,
            section.skipped_reasons,
        ),
        degraded_reasons: map_context_reason_values(
            ContextEvidenceReasonCategory::ReductionDegraded,
            section.degraded_reasons,
        ),
        stage_remeasure_count: section.stage_remeasure_count,
        final_estimated_input_units: section.final_estimated_input_units,
        final_guard_evaluation: section.final_guard_evaluation,
        final_guard_state: non_empty(section.final_guard_state),
        final_guard_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::FinalGuard,
            section.final_guard_reason,
        ),
        provider_call_allowed: section.provider_call_allowed,
    }
}

fn map_frontier_evidence_v2(
    section: zen_agent_proto::control::FrontierEvidenceV2Snapshot,
) -> FrontierEvidenceV2ClientSnapshot {
    FrontierEvidenceV2ClientSnapshot {
        section_schema_revision: section.section_schema_revision,
        configured_mode: section.configured_mode,
        effective_mode: section.effective_mode,
        policy_source: section.policy_source,
        resolution_reason: map_required_context_reason(
            ContextEvidenceReasonCategory::FrontierRuntime,
            &section.resolution_reason,
        ),
        selection: section.selection,
        skip_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::FrontierSkip,
            section.skip_reason,
        ),
        terminal_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::FrontierTerminal,
            section.terminal_reason,
        ),
        source_sequence_start: section.source_sequence_start,
        source_sequence_end: section.source_sequence_end,
        checkpoint_id: non_empty(section.checkpoint_id),
        projection_through_sequence_no: section.projection_through_sequence_no,
        cas_count: section.cas_count,
        cas_outcome: section.cas_outcome,
        final_guard_required: section.final_guard_required,
        semantic_fold: section
            .semantic_fold
            .map(|semantic| SemanticFoldEvidenceV2ClientSnapshot {
                evaluation: semantic_public_label(semantic.evaluation),
                mode: semantic_public_label(semantic.mode),
                attempt_state: semantic_public_label(semantic.attempt_state),
                fallback_reason: non_empty(semantic.fallback_reason).map(semantic_public_label),
                outbound_digest_sha256: non_empty(semantic.outbound_digest_sha256)
                    .filter(|digest| {
                        digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
                    .map(|digest| digest.to_ascii_lowercase()),
                outbound_policy_decision: non_empty(semantic.outbound_policy_decision)
                    .map(semantic_public_label),
                outbound_policy_revision: semantic.outbound_policy_revision,
                outbound_data_classes: semantic
                    .outbound_data_classes
                    .into_iter()
                    .map(semantic_public_label)
                    .collect(),
                summary_bytes: semantic.summary_bytes,
                summary_units: semantic.summary_units,
                input_tokens: semantic.input_tokens,
                output_tokens: semantic.output_tokens,
                total_tokens: semantic.total_tokens,
                estimated_cost_micros: semantic.estimated_cost_micros,
                cost_state: semantic_public_label(semantic.cost_state),
                latency_micros: semantic.latency_micros,
            }),
    }
}

fn semantic_public_label(value: String) -> String {
    if !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        value
    } else {
        "unknown".to_owned()
    }
}

fn map_recall_evidence_v2(
    section: zen_agent_proto::control::RecallEvidenceV2Snapshot,
) -> RecallEvidenceV2ClientSnapshot {
    RecallEvidenceV2ClientSnapshot {
        section_schema_revision: section.section_schema_revision,
        score_revision: section.score_revision,
        configured_mode: section.configured_mode,
        production_path: section.production_path,
        runtime_reason: map_required_context_reason(
            ContextEvidenceReasonCategory::RecallRuntime,
            &section.runtime_reason,
        ),
        channel_count: section.channel_count,
        raw_hit_count: section.raw_hit_count,
        unique_identity_count: section.unique_identity_count,
        merged_candidate_count: section.merged_candidate_count,
        scored_count: section.scored_count,
        post_gate_count: section.post_gate_count,
        selected_count: section.selected_count,
        reason_counts: section
            .reason_counts
            .into_iter()
            .map(|value| ContextEvidenceReasonCountClientSnapshot {
                reason: map_required_context_reason(
                    ContextEvidenceReasonCategory::RecallDecision,
                    &value.reason,
                ),
                count: value.count,
            })
            .collect(),
    }
}

fn map_calibration_evidence_v2(
    section: zen_agent_proto::control::CalibrationEvidenceV2Snapshot,
) -> CalibrationEvidenceV2ClientSnapshot {
    CalibrationEvidenceV2ClientSnapshot {
        section_schema_revision: section.section_schema_revision,
        evaluation: section.evaluation,
        state: non_empty(section.state),
        provider_id: non_empty(section.provider_id),
        model_id: non_empty(section.model_id),
        estimator_revision: section.estimator_revision,
        policy_revision: section.policy_revision,
        configured_mode: section.configured_mode,
        production_path: non_empty(section.production_path),
        runtime_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::CalibrationRuntime,
            section.runtime_reason,
        ),
        estimate_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::CalibrationEstimate,
            section.estimate_reason,
        ),
        invalid_reason: map_optional_context_reason(
            ContextEvidenceReasonCategory::CalibrationInvalid,
            section.invalid_reason,
        ),
        raw_estimated_input_units: section.raw_estimated_input_units,
        effective_estimated_input_units: section.effective_estimated_input_units,
        effective_ratio_millis: section.effective_ratio_millis,
        canary_bucket: section.canary_bucket,
    }
}

fn map_optional_context_reason(
    category: ContextEvidenceReasonCategory,
    value: String,
) -> Option<ContextEvidenceReasonSnapshot> {
    non_empty(value).map(|value| map_required_context_reason(category, &value))
}

fn map_required_context_reason(
    category: ContextEvidenceReasonCategory,
    value: &str,
) -> ContextEvidenceReasonSnapshot {
    if category.values().contains(&value) {
        ContextEvidenceReasonSnapshot::Known(value.to_owned())
    } else {
        ContextEvidenceReasonSnapshot::Unknown
    }
}

fn map_context_reason_values(
    category: ContextEvidenceReasonCategory,
    values: Vec<String>,
) -> Vec<ContextEvidenceReasonSnapshot> {
    values
        .into_iter()
        .map(|value| map_required_context_reason(category, &value))
        .collect()
}
