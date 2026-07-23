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
    CancelTurnOutcomeSnapshot, CancelTurnRequestSnapshot, CancelTurnSnapshot,
    SessionDiagnosticsSnapshot, SessionListSnapshot, SessionSnapshot, SessionTranscriptSnapshot,
    SubmitPromptSnapshot, TranscriptItemSnapshot, ValidatedResourcePath,
};
use crate::util::{non_empty, non_zero, non_zero_i64};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    session_control_client::SessionControlClient, CancelTurnOutcome, CancelTurnRequest,
    GetSessionDiagnosticsRequest, GetSessionRequest, GetSessionTranscriptRequest,
    InterruptSessionRequest, ListSessionsRequest, ResumeSessionRequest, StartSessionRequest,
    SubmitPromptRequest, ValidateSessionResourcePathRequest,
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

async fn submit_prompt_request(
    endpoint: String,
    session_id: String,
    turn_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<SubmitPromptSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(channel);
    let reply = session
        .submit_prompt(SubmitPromptRequest {
            session_id,
            prompt_text,
            skill_names,
            turn_id,
        })
        .await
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
