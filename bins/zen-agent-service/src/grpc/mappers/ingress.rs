#[allow(unused_imports)]
use super::super::*;

pub(crate) fn map_gateway_submit_reply(
    result: zen_agent_app::GatewaySubmitPromptResult,
) -> SubmitGatewayPromptReply {
    SubmitGatewayPromptReply {
        session_id: result.session_id,
        task_id: result.task_id,
        task_lifecycle_state: result.task_lifecycle_state,
        created_session: result.created_session,
        applied_skills: result.applied_skills,
    }
}

pub(crate) fn map_channel_ingress_reply(
    result: zen_agent_app::ChannelIngressResult,
) -> SubmitChannelIngressReply {
    SubmitChannelIngressReply {
        session_id: result.session_id,
        task_id: result.task_id,
        task_lifecycle_state: result.task_lifecycle_state,
        created_session: result.created_session,
        duplicate_ingress: result.duplicate_ingress,
        binding_state: result.binding_state,
        binding_decision_id: result.binding_decision_id.unwrap_or_default(),
        ingress_diagnostic_id: result.ingress_diagnostic_id.unwrap_or_default(),
        duplicate_reason: result.duplicate_reason.unwrap_or_default(),
    }
}

pub(crate) fn map_submit_ingress_error(error: zen_agent_app::SubmitIngressError) -> tonic::Status {
    match error {
        zen_agent_app::SubmitIngressError::Validation(error) => {
            tonic::Status::invalid_argument(error.to_string())
        }
        zen_agent_app::SubmitIngressError::Delegated(error) => {
            let message = error.to_string();
            if message == "gateway not found" || message.starts_with("channel not found:") {
                tonic::Status::not_found(message)
            } else if message == "session interrupted" || message.starts_with("channel disabled:") {
                tonic::Status::failed_precondition(message)
            } else {
                internal_error(error)
            }
        }
    }
}

#[cfg(test)]
mod unified_ingress_status_tests {
    use super::*;

    #[test]
    fn unified_ingress_error_mapping_preserves_status_classes() {
        let validation = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Validation(
            zen_agent_app::SubmitIngressValidationError::UnsupportedIngressKind,
        ));
        assert_eq!(validation.code(), tonic::Code::InvalidArgument);

        let not_found = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("channel not found: missing.default"),
        ));
        assert_eq!(not_found.code(), tonic::Code::NotFound);

        let precondition = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("session interrupted"),
        ));
        assert_eq!(precondition.code(), tonic::Code::FailedPrecondition);

        let internal = map_submit_ingress_error(zen_agent_app::SubmitIngressError::Delegated(
            anyhow::anyhow!("store unavailable"),
        ));
        assert_eq!(internal.code(), tonic::Code::Internal);
    }
}
pub(crate) fn map_submit_prompt_error(error: anyhow::Error) -> tonic::Status {
    if let Some(normalized) = error.downcast_ref::<zen_agent_domain::NormalizedProviderError>() {
        return map_normalized_provider_status(normalized);
    }

    match error.to_string().as_str() {
        "session not found" => tonic::Status::not_found("session not found"),
        "session interrupted" => tonic::Status::failed_precondition("session interrupted"),
        "research.workflow_disabled" => tonic::Status::failed_precondition("research.workflow_disabled"),
        "subagent.disabled"
        | "subagent.model_route_unavailable"
        | "web.setup_needed"
        | "web.provider_qualification_required" => tonic::Status::failed_precondition(error.to_string()),
        "subagent.foreground_required" | "subagent.readonly_research_conflict" =>
            tonic::Status::invalid_argument(error.to_string()),
        "prompt.turn_id.invalid" => tonic::Status::invalid_argument("prompt.turn_id.invalid"),
        "prompt.turn_id.conflict" => tonic::Status::already_exists("prompt.turn_id.conflict"),
        _ => internal_error(error),
    }
}

pub(crate) async fn submit_prompt_with_ingress(
    service: &ControlPlaneGrpc,
    request: SubmitPromptRequest,
    mut ingress: zen_agent_app::TrustedIngressContext,
) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
    match request.subagent_preset.as_deref() {
        None => {}
        Some("readonly") => {
            if service.team_ingress.team_enforced() {
                return Err(tonic::Status::permission_denied("subagent.not_found_or_forbidden"));
            }
            ingress = ingress.with_readonly_subagents()
                .map_err(|_| tonic::Status::permission_denied("subagent.not_found_or_forbidden"))?;
        }
        Some("web_research") => {
            if service.team_ingress.team_enforced() {return Err(tonic::Status::permission_denied("subagent.not_found_or_forbidden"));}
            ingress=ingress.with_web_research_subagents()
                .map_err(|_|tonic::Status::permission_denied("subagent.not_found_or_forbidden"))?;
        }
        Some(_) => return Err(tonic::Status::invalid_argument("subagent.invalid_preset")),
    }
    let turn_id = (!request.turn_id.is_empty()).then_some(request.turn_id);
    let applied_skills = request.skill_names.clone();
    let app = service.app.clone();
    // Initial execution has the same lifetime requirement as an approved
    // continuation: accepting a prompt must not bind its task to an RPC waiter.
    let reply = tokio::spawn(async move {
        let session_id = request.session_id;
        let result = app
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id,
                    prompt_text: request.prompt_text,
                    skill_names: request.skill_names,
                },
                ingress,
            )
            .await;
        if result.is_err() {
            tracing::warn!(
                %session_id,
                reason_code = "prompt.execution_failed",
                "prompt operation ended with an error"
            );
        }
        result
    })
    .await
    .map_err(|_| tonic::Status::internal("prompt.execution_worker_failed"))?
    .map_err(map_submit_prompt_error)?;

    Ok(tonic::Response::new(SubmitPromptReply {
        session_id: reply.session_id,
        lifecycle_state: reply.lifecycle_state,
        workspace_id: reply.workspace_id,
        assistant_text: reply.assistant_text,
        runtime_event_count: reply.runtime_event_count as u64,
        last_event_type: reply.last_event_type.unwrap_or_default(),
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        approval_request_id: reply.approval_request_id.unwrap_or_default(),
        approval_request_state: reply.approval_request_state.unwrap_or_default(),
        background_job_id: reply.background_job_id.unwrap_or_default(),
        background_job_state: reply.background_job_state.unwrap_or_default(),
        applied_skills,
        turn_id: reply.turn_id,
    }))
}

pub(crate) fn parse_requested_approval_scope(
    value: i32,
) -> Result<Option<zen_agent_domain::ApprovalScope>, tonic::Status> {
    match ApprovalScopeValue::try_from(value) {
        Ok(ApprovalScopeValue::Unspecified) => Ok(None),
        Ok(ApprovalScopeValue::Once) => Ok(Some(zen_agent_domain::ApprovalScope::Once)),
        Ok(ApprovalScopeValue::Session) => Ok(Some(zen_agent_domain::ApprovalScope::Session)),
        Ok(ApprovalScopeValue::ExactRule) => Ok(Some(zen_agent_domain::ApprovalScope::ExactRule)),
        Err(_) => Err(tonic::Status::invalid_argument(
            "unknown approval_scope is not allowed",
        )),
    }
}

pub(crate) fn approval_scope_to_proto(scope: zen_agent_domain::ApprovalScope) -> i32 {
    match scope {
        zen_agent_domain::ApprovalScope::Once => ApprovalScopeValue::Once as i32,
        zen_agent_domain::ApprovalScope::Session => ApprovalScopeValue::Session as i32,
        zen_agent_domain::ApprovalScope::ExactRule => ApprovalScopeValue::ExactRule as i32,
    }
}

pub(crate) fn map_cancel_turn_error(error: anyhow::Error) -> tonic::Status {
    let reason = error.to_string();
    match reason.as_str() {
        "session.cancel_turn.invalid_session_id"
        | "session.cancel_turn.invalid_turn_id"
        | "session.cancel_turn.request_id_required"
        | "session.cancel_turn.request_id_too_long"
        | "session.cancel_turn.session_turn_mismatch" => tonic::Status::invalid_argument(reason),
        "prompt.session_quarantined" => tonic::Status::failed_precondition(reason),
        "turn.cancellation.quiescence_deadline_exceeded" => {
            tonic::Status::deadline_exceeded(reason)
        }
        _ => tonic::Status::internal("session.cancel_turn.internal"),
    }
}

pub(crate) fn map_app_service_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message == "session not found" {
        return tonic::Status::not_found("session not found");
    }
    if message.starts_with("unsupported session status_filter:") {
        return tonic::Status::invalid_argument(message);
    }

    internal_error(error)
}

pub(crate) fn map_start_session_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("session.working_directory.") {
        tonic::Status::invalid_argument(message)
    } else {
        internal_error(error)
    }
}

pub(crate) fn map_mcp_authorization_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("unknown MCP server") {
        return tonic::Status::not_found("mcp.authorization.server_not_found");
    }
    if message.starts_with("mcp.trust.") || message == "mcp.authorization.metadata_invalid" {
        return tonic::Status::invalid_argument(message);
    }
    if message.starts_with("mcp.authorization.")
        || message == "credential.setup_needed"
        || message == "credential.missing"
    {
        return tonic::Status::failed_precondition(message);
    }
    internal_error(anyhow::anyhow!("mcp.authorization.failed"))
}

pub(crate) fn map_stewardship_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "stewardship goal not found" => tonic::Status::not_found("stewardship goal not found"),
        "follow-up task not found" => tonic::Status::not_found("follow-up task not found"),
        "session not found" => tonic::Status::not_found("session not found"),
        "task not found" => tonic::Status::not_found("task not found"),
        "stewardship goal is not active" => {
            tonic::Status::failed_precondition("stewardship goal is not active")
        }
        "follow-up does not belong to stewardship goal" => {
            tonic::Status::invalid_argument("follow-up does not belong to stewardship goal")
        }
        _ => internal_error(error),
    }
}

pub(crate) fn limit_or_default(limit: u32, default: usize) -> usize {
    if limit == 0 {
        default
    } else {
        limit as usize
    }
}

pub(crate) fn optional_non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

pub(crate) fn optional_non_blank(value: String) -> Option<String> {
    (!value.trim().is_empty()).then_some(value)
}

pub(crate) fn parse_rfc3339(value: &str) -> anyhow::Result<OffsetDateTime> {
    Ok(OffsetDateTime::parse(
        value,
        &time::format_description::well_known::Rfc3339,
    )?)
}

pub(crate) fn map_approval_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "team.approval.denied"
        | "team.approval.self_forbidden"
        | "team.approval.maintainer_required"
        | "team.approval.actor_required"
        | "team.execution.denied" => tonic::Status::permission_denied("approval decision denied"),
        "approval request not found" => tonic::Status::not_found("approval request not found"),
        "approval request already resolved" => {
            tonic::Status::failed_precondition("approval request already resolved")
        }
        "approval.request.conflict" => {
            tonic::Status::failed_precondition("approval.request.conflict")
        }
        "approval.correlation.partial" => {
            tonic::Status::invalid_argument("approval.correlation.partial")
        }
        "approval.correlation.mismatch" => {
            tonic::Status::failed_precondition("approval.correlation.mismatch")
        }
        "unsupported approval decision" => {
            tonic::Status::invalid_argument("unsupported approval decision")
        }
        "approval.scope.explicit_with_legacy_remember" | "approval.scope.unavailable" => {
            tonic::Status::invalid_argument(error.to_string())
        }
        _ => internal_error(error),
    }
}
