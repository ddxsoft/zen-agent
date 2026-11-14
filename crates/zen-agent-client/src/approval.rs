use crate::error::ClientError;
use crate::mapping::map_remembered_approval_snapshot;
use crate::snapshots::{
    ApprovalResponseSnapshot, ApprovalScopeSnapshot, CorrelatedApprovalResponseRequest,
    RememberedApprovalDecisionSnapshot, ScopedApprovalResponseRequest,
};
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, ApprovalScopeValue,
    ListRememberedApprovalsRequest, RespondApprovalRequest, RevokeRememberedApprovalRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDecisionSummarySnapshot {
    pub approval_request_id: String,
    pub approval_state: String,
    pub approver_route: String,
    pub target_project_id: String,
    pub safe_action: String,
    pub argument_shape_json: String,
    pub expires_at: String,
    pub updated_at: String,
}

/// Fetch just the decision view using the currently authenticated client identity.
pub async fn get_approval_decision_summary(
    endpoint: String,
    approval_request_id: String,
) -> Result<ApprovalDecisionSummarySnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let reply = ApprovalControlClient::new(channel)
        .get_approval_decision_summary(zen_agent_proto::control::GetApprovalDecisionSummaryRequest {
            approval_request_id,
        }).await.map_err(crate::connect::map_status)?.into_inner();
    Ok(ApprovalDecisionSummarySnapshot {
        approval_request_id: reply.approval_request_id,
        approval_state: reply.approval_state,
        approver_route: reply.approver_route,
        target_project_id: reply.target_project_id,
        safe_action: reply.safe_action,
        argument_shape_json: reply.argument_shape_json,
        expires_at: reply.expires_at,
        updated_at: reply.updated_at,
    })
}

pub async fn respond_approval(
    endpoint: String,
    approval_request_id: String,
    decision: String,
    note: String,
    remember_for_profile: bool,
) -> Result<ApprovalResponseSnapshot, ClientError> {
    respond_approval_request(
        endpoint,
        RespondApprovalRequest {
            approval_request_id,
            decision,
            note,
            remember_for_profile,
            ..Default::default()
        },
    )
    .await
}

pub async fn respond_approval_correlated(
    endpoint: String,
    input: CorrelatedApprovalResponseRequest,
) -> Result<ApprovalResponseSnapshot, ClientError> {
    respond_approval_request(
        endpoint,
        RespondApprovalRequest {
            approval_request_id: input.approval_request_id,
            decision: input.decision,
            note: input.note,
            remember_for_profile: input.remember_for_profile,
            session_id: input.session_id,
            turn_id: input.turn_id,
            tool_call_id: input.tool_call_id,
            request_id: input.request_id,
            approval_scope: ApprovalScopeValue::Unspecified as i32,
        },
    )
    .await
}

pub async fn respond_approval_scoped(
    endpoint: String,
    input: ScopedApprovalResponseRequest,
) -> Result<ApprovalResponseSnapshot, ClientError> {
    let approval_scope = approval_scope_to_proto(input.approval_scope)?;
    respond_approval_request(
        endpoint,
        RespondApprovalRequest {
            approval_request_id: input.approval_request_id,
            decision: input.decision,
            note: input.note,
            remember_for_profile: false,
            session_id: input.session_id,
            turn_id: input.turn_id,
            tool_call_id: input.tool_call_id,
            request_id: input.request_id,
            approval_scope,
        },
    )
    .await
}

async fn respond_approval_request(
    endpoint: String,
    request: RespondApprovalRequest,
) -> Result<ApprovalResponseSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut approval = ApprovalControlClient::new(channel);
    let reply = approval
        .respond_approval(request)
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(ApprovalResponseSnapshot {
        approval_request_id: reply.approval_request_id,
        approval_state: reply.approval_state,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        session_id: reply.session_id,
        turn_id: reply.turn_id,
        tool_call_id: reply.tool_call_id,
        request_id: reply.request_id,
        effective_scope: approval_scope_from_proto(reply.effective_scope),
    })
}

fn approval_scope_to_proto(scope: ApprovalScopeSnapshot) -> Result<i32, ClientError> {
    let scope = match scope {
        ApprovalScopeSnapshot::Unspecified => ApprovalScopeValue::Unspecified,
        ApprovalScopeSnapshot::Once => ApprovalScopeValue::Once,
        ApprovalScopeSnapshot::Session => ApprovalScopeValue::Session,
        ApprovalScopeSnapshot::ExactRule => ApprovalScopeValue::ExactRule,
        ApprovalScopeSnapshot::Unknown(_) => {
            return Err(ClientError::InvalidResponse {
                message: "unknown approval scope cannot be submitted".to_owned(),
            })
        }
    };
    Ok(scope as i32)
}

pub(crate) fn approval_scope_from_proto(value: i32) -> ApprovalScopeSnapshot {
    match ApprovalScopeValue::try_from(value) {
        Ok(ApprovalScopeValue::Unspecified) => ApprovalScopeSnapshot::Unspecified,
        Ok(ApprovalScopeValue::Once) => ApprovalScopeSnapshot::Once,
        Ok(ApprovalScopeValue::Session) => ApprovalScopeSnapshot::Session,
        Ok(ApprovalScopeValue::ExactRule) => ApprovalScopeSnapshot::ExactRule,
        Err(_) => ApprovalScopeSnapshot::Unknown(value),
    }
}

pub async fn list_remembered_approvals(
    endpoint: String,
) -> Result<Vec<RememberedApprovalDecisionSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut approval = ApprovalControlClient::new(channel);
    let reply = approval
        .list_remembered_approvals(ListRememberedApprovalsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .decisions
        .into_iter()
        .map(map_remembered_approval_snapshot)
        .collect())
}

pub async fn revoke_remembered_approval(
    endpoint: String,
    remembered_approval_id: String,
) -> Result<bool, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut approval = ApprovalControlClient::new(channel);
    let reply = approval
        .revoke_remembered_approval(RevokeRememberedApprovalRequest {
            remembered_approval_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.revoked)
}
