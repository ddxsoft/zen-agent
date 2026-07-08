use crate::error::ClientError;
use crate::mapping::{
    map_external_source_trust_policy_snapshot, map_model_descriptor_snapshot,
    map_provider_check_evidence_snapshot, map_provider_profile_snapshot,
    map_provider_status_snapshot,
};
use crate::snapshots::{
    ExternalSourceTrustPolicySnapshot, ExternalSourceTrustUpsertRequest,
    ModelDescriptorSnapshot, ProviderCheckEvidenceSnapshot, ProviderProfileSnapshot,
    ProviderStatusSnapshot,
};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    provider_control_client::ProviderControlClient, CheckProviderProfileRequest,
    GetProviderStatusRequest, ListExternalSourceTrustPoliciesRequest, ListModelsRequest,
    ListProviderProfilesRequest, SwitchModelRequest, SwitchProviderProfileRequest,
    UpsertExternalSourceTrustPolicyRequest,
};

pub async fn get_provider_status(
    endpoint: String,
) -> Result<ProviderStatusSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut provider = ProviderControlClient::new(channel);
    let reply = provider
        .get_provider_status(GetProviderStatusRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .status
        .map(map_provider_status_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "provider status missing".to_owned(),
        })
}

pub async fn list_models(endpoint: String) -> Result<Vec<ModelDescriptorSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut provider = ProviderControlClient::new(channel);
    let reply = provider
        .list_models(ListModelsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .models
        .into_iter()
        .map(map_model_descriptor_snapshot)
        .collect())
}

pub async fn switch_model(
    endpoint: String,
    model: String,
) -> Result<ProviderStatusSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut provider = ProviderControlClient::new(channel);
    let reply = provider
        .switch_model(SwitchModelRequest { model })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .status
        .map(map_provider_status_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "provider status missing".to_owned(),
        })
}

pub async fn list_provider_profiles(
    endpoint: String,
) -> Result<(String, Vec<ProviderProfileSnapshot>), ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut provider = ProviderControlClient::new(channel);
    let reply = provider
        .list_provider_profiles(ListProviderProfilesRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok((
        reply.active_profile_name,
        reply
            .profiles
            .into_iter()
            .map(map_provider_profile_snapshot)
            .collect(),
    ))
}

pub async fn list_external_source_trust_policies(
    endpoint: String,
) -> Result<Vec<ExternalSourceTrustPolicySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .list_external_source_trust_policies(ListExternalSourceTrustPoliciesRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .policies
        .into_iter()
        .map(map_external_source_trust_policy_snapshot)
        .collect())
}

pub async fn upsert_external_source_trust_policy(
    endpoint: String,
    request: ExternalSourceTrustUpsertRequest,
) -> Result<ExternalSourceTrustPolicySnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
            source_kind: request.source_kind,
            source_id: request.source_id,
            allowed_credential_scopes: vec![request.credential_scope],
            allowed_tool_permission_levels: vec![request.permission],
            allowed_transports: vec![request.transport],
            allow_network_egress: request.allow_network_egress,
            allow_local_process: request.allow_local_process,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            readiness_state: "trusted".to_owned(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .policy
        .map(map_external_source_trust_policy_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "upsert trust policy reply missing policy".to_owned(),
        })
}

pub async fn switch_provider_profile(
    endpoint: String,
    profile_name: String,
) -> Result<ProviderProfileSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut provider = ProviderControlClient::new(channel);
    let reply = provider
        .switch_provider_profile(SwitchProviderProfileRequest { profile_name })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .profile
        .map(map_provider_profile_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "provider profile missing".to_owned(),
        })
}

pub async fn check_provider_profile(
    endpoint: String,
    profile_name: Option<String>,
) -> Result<ProviderCheckEvidenceSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut provider = ProviderControlClient::new(channel);
    let reply = provider
        .check_provider_profile(CheckProviderProfileRequest { profile_name })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .evidence
        .map(map_provider_check_evidence_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "provider check evidence missing".to_owned(),
        })
}
