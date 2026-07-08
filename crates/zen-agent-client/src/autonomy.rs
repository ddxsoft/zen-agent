use crate::error::ClientError;
use crate::mapping::{
    map_autonomy_audit_event_snapshot, map_autonomy_decision_snapshot, map_autonomy_level_snapshot,
    map_delegation_scope_snapshot,
};
use crate::snapshots::{
    AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
    DecideAutonomyCommand, DelegationScopeSnapshot, GrantDelegationScopeCommand,
};
use zen_agent_proto::control::{
    autonomy_control_client::AutonomyControlClient, DecideAutonomyRequest, GetAutonomyLevelRequest,
    GrantDelegationScopeRequest, ListAutonomyAuditEventsRequest, ListDelegationScopesRequest,
    RevokeDelegationScopeRequest, SetAutonomyLevelRequest,
};

pub async fn set_autonomy_level(
    endpoint: String,
    workspace_id: String,
    level: String,
) -> Result<AutonomyLevelSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .set_autonomy_level(SetAutonomyLevelRequest {
            workspace_id,
            level,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .level
        .map(map_autonomy_level_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "autonomy level should exist".to_owned(),
        })
}

pub async fn get_autonomy_level(
    endpoint: String,
    workspace_id: String,
) -> Result<AutonomyLevelSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .get_autonomy_level(GetAutonomyLevelRequest { workspace_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .level
        .map(map_autonomy_level_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "autonomy level should exist".to_owned(),
        })
}

pub async fn grant_delegation_scope(
    endpoint: String,
    request: GrantDelegationScopeCommand,
) -> Result<DelegationScopeSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: request.workspace_id,
            goal_id: request.goal_id,
            autonomy_level: request.autonomy_level,
            allowed_actions: request.allowed_actions,
            allowed_tools: request.allowed_tools,
            allowed_channels: request.allowed_channels,
            starts_at: request.starts_at,
            expires_at: request.expires_at,
            grant_reason: request.grant_reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .scope
        .map(map_delegation_scope_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "delegation scope should exist".to_owned(),
        })
}

pub async fn list_delegation_scopes(
    endpoint: String,
    workspace_id: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<DelegationScopeSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .list_delegation_scopes(ListDelegationScopesRequest {
            workspace_id,
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .scopes
        .into_iter()
        .map(map_delegation_scope_snapshot)
        .collect())
}

pub async fn revoke_delegation_scope(
    endpoint: String,
    delegation_scope_id: String,
    reason: String,
) -> Result<Option<DelegationScopeSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .revoke_delegation_scope(RevokeDelegationScopeRequest {
            delegation_scope_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.scope.map(map_delegation_scope_snapshot))
}

pub async fn decide_autonomy(
    endpoint: String,
    request: DecideAutonomyCommand,
) -> Result<AutonomyDecisionSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .decide_autonomy(DecideAutonomyRequest {
            workspace_id: request.workspace_id,
            action_kind: request.action_kind,
            goal_id: request.goal_id.unwrap_or_default(),
            session_id: request.session_id.unwrap_or_default(),
            channel_adapter_id: request.channel_adapter_id.unwrap_or_default(),
            tool_name: request.tool_name.unwrap_or_default(),
            reason: request.reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .decision
        .map(map_autonomy_decision_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "autonomy decision should exist".to_owned(),
        })
}

pub async fn list_autonomy_audit_events(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<Vec<AutonomyAuditEventSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut autonomy = AutonomyControlClient::new(channel);
    let reply = autonomy
        .list_autonomy_audit_events(ListAutonomyAuditEventsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .events
        .into_iter()
        .map(map_autonomy_audit_event_snapshot)
        .collect())
}
