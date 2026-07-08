use crate::error::ClientError;
use crate::mapping::{
    map_executable_source_lifecycle_snapshot, map_mcp_authorization_start,
    map_mcp_authorization_status, map_mcp_server_check_evidence,
    map_mcp_server_operator_snapshot, map_remote_catalog_entry_operator_snapshot,
    map_remote_registry_install_review_snapshot, map_remote_registry_refresh_snapshot,
    map_remote_registry_source_operator_snapshot, map_remote_registry_staged_proposal_snapshot,
};
use crate::snapshots::{
    ExecutableSourceLifecycleSnapshot, McpAuthorizationSnapshot,
    McpRegistryApplySnapshot, McpServerAuthorizationStartSnapshot,
    McpServerCheckEvidenceSnapshot, McpServerOperatorSnapshot,
    RemoteCatalogEntryOperatorSnapshot, RemoteRegistryInstallReviewSnapshot,
    RemoteRegistryRefreshSnapshot, RemoteRegistrySourceOperatorSnapshot,
    RemoteRegistryStagedProposalSnapshot,
};
use zen_agent_proto::control::{
    extension_control_client::ExtensionControlClient, ApplyMcpRegistryDraftRequest,
    ApproveRemoteRegistryReviewRequest, CheckMcpServerRequest, GetMcpAuthorizationStatusRequest,
    InspectExecutableSourceLifecycleRequest, InspectMcpServerRequest,
    InspectRemoteCatalogEntryRequest, InspectRemoteRegistryRequest, ListMcpServersRequest,
    ListRemoteCatalogEntriesRequest, ListRemoteRegistriesRequest,
    ListRemoteRegistryStagedProposalsRequest, RefreshRemoteRegistryRequest,
    RejectRemoteRegistryReviewRequest, ReviewRemoteCatalogEntryRequest,
    RevokeMcpAuthorizationRequest, SetExecutableSourceLifecycleRequest,
    SetMcpServerEnabledRequest, StartMcpAuthorizationRequest,
};

pub async fn list_mcp_servers(
    endpoint: String,
) -> Result<Vec<McpServerOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_mcp_servers(ListMcpServersRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .servers
        .into_iter()
        .map(map_mcp_server_operator_snapshot)
        .collect())
}

pub async fn inspect_mcp_server(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpServerOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .inspect_mcp_server(InspectMcpServerRequest { server_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.server.map(map_mcp_server_operator_snapshot))
}

pub async fn set_mcp_server_enabled(
    endpoint: String,
    server_id: String,
    enabled: bool,
    reason: String,
) -> Result<Option<McpServerOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .set_mcp_server_enabled(SetMcpServerEnabledRequest {
            server_id,
            enabled,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.server.map(map_mcp_server_operator_snapshot))
}

pub async fn check_mcp_server(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpServerCheckEvidenceSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .check_mcp_server(CheckMcpServerRequest { server_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.evidence.map(map_mcp_server_check_evidence))
}

pub async fn start_mcp_authorization(
    endpoint: String,
    server_id: String,
    pkce: bool,
) -> Result<Option<McpServerAuthorizationStartSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .start_mcp_authorization(StartMcpAuthorizationRequest {
            server_id,
            grant_intent: if pkce { 2 } else { 0 },
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.authorization.map(map_mcp_authorization_start))
}

pub async fn get_mcp_authorization_status(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpAuthorizationSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .get_mcp_authorization_status(GetMcpAuthorizationStatusRequest { server_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.authorization.map(map_mcp_authorization_status))
}

pub async fn revoke_mcp_authorization(
    endpoint: String,
    server_id: String,
) -> Result<Option<McpAuthorizationSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .revoke_mcp_authorization(RevokeMcpAuthorizationRequest { server_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.authorization.map(map_mcp_authorization_status))
}

pub async fn apply_mcp_registry_draft(
    endpoint: String,
    workspace_id: String,
    candidate_id: String,
    draft_digest: String,
    expected_config_revision: Option<String>,
) -> Result<Option<McpRegistryApplySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .apply_mcp_registry_draft(ApplyMcpRegistryDraftRequest {
            workspace_id,
            candidate_id,
            draft_digest,
            expected_config_revision,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.apply.map(|apply| McpRegistryApplySnapshot {
        state: apply.state,
        reason_code: apply.reason_code,
        config_revision: apply.config_revision,
        next_action: apply.next_action,
        redaction_marker: apply.redaction_marker,
    }))
}

pub async fn list_remote_registries(
    endpoint: String,
) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_remote_registries(ListRemoteRegistriesRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .registries
        .into_iter()
        .map(map_remote_registry_source_operator_snapshot)
        .collect())
}

pub async fn inspect_remote_registry(
    endpoint: String,
    registry_id: String,
) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .inspect_remote_registry(InspectRemoteRegistryRequest { registry_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .registry
        .map(map_remote_registry_source_operator_snapshot))
}

pub async fn refresh_remote_registry(
    endpoint: String,
    registry_id: String,
) -> Result<Option<RemoteRegistryRefreshSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .refresh_remote_registry(RefreshRemoteRegistryRequest { registry_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.refresh.map(map_remote_registry_refresh_snapshot))
}

pub async fn list_remote_catalog_entries(
    endpoint: String,
    registry_id: String,
) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_remote_catalog_entries(ListRemoteCatalogEntriesRequest { registry_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_remote_catalog_entry_operator_snapshot)
        .collect())
}

pub async fn inspect_remote_catalog_entry(
    endpoint: String,
    registry_id: String,
    entry_id: String,
) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .inspect_remote_catalog_entry(InspectRemoteCatalogEntryRequest {
            registry_id,
            entry_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.entry.map(map_remote_catalog_entry_operator_snapshot))
}

pub async fn review_remote_catalog_entry(
    endpoint: String,
    registry_id: String,
    entry_id: String,
) -> Result<Option<RemoteRegistryInstallReviewSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .review_remote_catalog_entry(ReviewRemoteCatalogEntryRequest {
            registry_id,
            entry_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .review
        .map(map_remote_registry_install_review_snapshot))
}

pub async fn approve_remote_registry_review(
    endpoint: String,
    review_id: String,
    reviewed_by: String,
    review_note: String,
) -> Result<Option<RemoteRegistryInstallReviewSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .approve_remote_registry_review(ApproveRemoteRegistryReviewRequest {
            review_id,
            reviewed_by,
            review_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .review
        .map(map_remote_registry_install_review_snapshot))
}

pub async fn reject_remote_registry_review(
    endpoint: String,
    review_id: String,
    reviewed_by: String,
    review_note: String,
) -> Result<Option<RemoteRegistryInstallReviewSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .reject_remote_registry_review(RejectRemoteRegistryReviewRequest {
            review_id,
            reviewed_by,
            review_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .review
        .map(map_remote_registry_install_review_snapshot))
}

pub async fn list_remote_registry_staged_proposals(
    endpoint: String,
) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_remote_registry_staged_proposals(ListRemoteRegistryStagedProposalsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .proposals
        .into_iter()
        .map(map_remote_registry_staged_proposal_snapshot)
        .collect())
}

pub async fn inspect_executable_source_lifecycle(
    endpoint: String,
    source_kind: String,
    source_id: String,
) -> Result<Option<ExecutableSourceLifecycleSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .inspect_executable_source_lifecycle(InspectExecutableSourceLifecycleRequest {
            source_kind,
            source_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.source.map(map_executable_source_lifecycle_snapshot))
}

pub async fn set_executable_source_lifecycle(
    endpoint: String,
    source_kind: String,
    source_id: String,
    action: String,
    reason: String,
    rollback_posture: String,
) -> Result<Option<ExecutableSourceLifecycleSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .set_executable_source_lifecycle(SetExecutableSourceLifecycleRequest {
            source_kind,
            source_id,
            action,
            reason,
            rollback_posture,
            operator_intent_id: "operator:cli".to_owned(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.source.map(map_executable_source_lifecycle_snapshot))
}
