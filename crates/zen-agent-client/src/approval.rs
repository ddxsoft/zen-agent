use crate::error::ClientError;
use crate::mapping::map_remembered_approval_snapshot;
use crate::snapshots::{
    ApprovalResponseSnapshot, CorrelatedApprovalResponseRequest, RememberedApprovalDecisionSnapshot,
};
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, ListRememberedApprovalsRequest,
    RespondApprovalRequest, RevokeRememberedApprovalRequest,
};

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
    })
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
