use crate::error::ClientError;
use crate::mapping::{
    map_dependency_preparation_proposal, map_dependency_preparation_snapshot,
    map_managed_runtime_status_snapshot, map_runtime_cache_cleanup_evidence,
    map_runtime_cache_entry, map_runtime_cache_prune_proposal, map_runtime_source_policy_snapshot,
    proto_runtime_cache_prune_proposal,
};
use crate::snapshots::{
    ControlPlaneStatusSnapshot, DependencyPreparationProposalSnapshot,
    DependencyPreparationRunResult, DependencyPreparationSnapshot, ManagedRuntimeStatusSnapshot,
    RuntimeCacheCleanupEvidenceSnapshot, RuntimeCacheEntrySnapshot,
    RuntimeCachePruneProposalSnapshot, RuntimeSourcePolicySnapshot,
};
use zen_agent_proto::control::{
    health_control_client::HealthControlClient, runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient, ApplyRuntimeCacheCleanupRequest,
    BootstrapManagedRuntimeRequest, CreateDependencyPreparationProposalRequest,
    CreateRuntimeCachePruneProposalRequest, GetSessionShellRequest, GetVersionRequest,
    HealthCheckRequest, InspectDependencyPreparationRequest, InspectRuntimeCacheEntryRequest,
    ListManagedRuntimesRequest, ListRuntimeCacheEntriesRequest, ListRuntimeSourcePoliciesRequest,
    ManageWebResultCacheRequest, ReviewDependencyPreparationProposalRequest,
    RunDependencyPreparationProposalRequest, VerifyRuntimeCacheEntryRequest,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct WebResultCacheSnapshot {
    pub workspace_id: String,
    pub entries: u64,
    pub bytes: u64,
    pub oldest_at_unix: Option<i64>,
    pub newest_at_unix: Option<i64>,
    pub removed_entries: Option<u64>,
}

pub async fn manage_web_result_cache(
    client: &crate::ZenAgentClient,
    session_id: String,
    clear: bool,
) -> Result<WebResultCacheSnapshot, ClientError> {
    let reply = RuntimeControlClient::new(client.channel())
        .manage_web_result_cache(ManageWebResultCacheRequest { session_id, clear })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(WebResultCacheSnapshot {
        workspace_id: reply.workspace_id,
        entries: reply.entries,
        bytes: reply.bytes,
        oldest_at_unix: reply.oldest_at_unix,
        newest_at_unix: reply.newest_at_unix,
        removed_entries: reply.removed_entries,
    })
}

pub async fn fetch_status_snapshot(
    endpoint: String,
) -> Result<ControlPlaneStatusSnapshot, ClientError> {
    let health_channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut health = HealthControlClient::new(health_channel);
    let health = health
        .check(HealthCheckRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    let version_channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut version = RuntimeControlClient::new(version_channel);
    let version = version
        .get_version(GetVersionRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    let session_channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut session = SessionControlClient::new(session_channel);
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
        skill_packages: Vec::new(),
        remote_registries: Vec::new(),
        remote_staged_proposals: Vec::new(),
    })
}

pub async fn fetch_managed_runtime_statuses(
    endpoint: String,
) -> Result<Vec<ManagedRuntimeStatusSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .list_managed_runtimes(ListManagedRuntimesRequest {
            cache_dir: String::new(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .runtimes
        .into_iter()
        .map(map_managed_runtime_status_snapshot)
        .collect())
}

pub async fn bootstrap_managed_runtime(
    endpoint: String,
    runtime_kind: String,
    download_source: String,
    checksum: String,
    cache_dir: Option<String>,
) -> Result<(String, String), ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .bootstrap_managed_runtime(BootstrapManagedRuntimeRequest {
            runtime_kind,
            download_source,
            checksum,
            cache_dir: cache_dir.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok((reply.evidence_json, reply.resolved_evidence_json))
}

pub async fn fetch_runtime_source_policies(
    endpoint: String,
) -> Result<Vec<RuntimeSourcePolicySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .list_runtime_source_policies(ListRuntimeSourcePoliciesRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .policies
        .into_iter()
        .map(map_runtime_source_policy_snapshot)
        .collect())
}

pub async fn inspect_dependency_preparation(
    endpoint: String,
    manager: String,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .inspect_dependency_preparation(InspectDependencyPreparationRequest {
            manager,
            manifest_path_label,
            lockfile_path_label,
            dependency_root_label,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .snapshot
        .map(map_dependency_preparation_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "dependency preparation snapshot missing".to_owned(),
        })
}

pub async fn create_dependency_preparation_proposal(
    endpoint: String,
    manager: String,
    manifest_path_label: String,
    lockfile_path_label: Option<String>,
    dependency_root_label: Option<String>,
) -> Result<DependencyPreparationProposalSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .create_dependency_preparation_proposal(CreateDependencyPreparationProposalRequest {
            manager,
            manifest_path_label,
            lockfile_path_label,
            dependency_root_label,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .proposal
        .map(map_dependency_preparation_proposal)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "dependency preparation proposal missing".to_owned(),
        })
}

pub async fn review_dependency_preparation_proposal(
    endpoint: String,
    proposal_id: String,
    decision: String,
) -> Result<DependencyPreparationProposalSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .review_dependency_preparation_proposal(ReviewDependencyPreparationProposalRequest {
            proposal_id,
            decision,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .proposal
        .map(map_dependency_preparation_proposal)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "reviewed dependency proposal missing".to_owned(),
        })
}

pub async fn run_dependency_preparation_proposal(
    endpoint: String,
    proposal_id: String,
) -> Result<DependencyPreparationRunResult, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .run_dependency_preparation_proposal(RunDependencyPreparationProposalRequest {
            proposal_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(DependencyPreparationRunResult {
        proposal_id: reply.proposal_id,
        state: reply.state,
        reason_code: reply.reason_code,
        message: reply.message,
    })
}

pub async fn list_runtime_cache_entries(
    endpoint: String,
    cache_dir: Option<String>,
) -> Result<Vec<RuntimeCacheEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .list_runtime_cache_entries(ListRuntimeCacheEntriesRequest {
            cache_dir: cache_dir.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_runtime_cache_entry)
        .collect())
}

pub async fn inspect_runtime_cache_entry(
    endpoint: String,
    cache_dir: Option<String>,
    cache_key: String,
) -> Result<RuntimeCacheEntrySnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .inspect_runtime_cache_entry(InspectRuntimeCacheEntryRequest {
            cache_dir: cache_dir.unwrap_or_default(),
            cache_key,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .entry
        .map(map_runtime_cache_entry)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "runtime cache entry missing".to_owned(),
        })
}

pub async fn verify_runtime_cache_entry(
    endpoint: String,
    cache_dir: Option<String>,
    cache_key: String,
) -> Result<RuntimeCacheEntrySnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .verify_runtime_cache_entry(VerifyRuntimeCacheEntryRequest {
            cache_dir: cache_dir.unwrap_or_default(),
            cache_key,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .entry
        .map(map_runtime_cache_entry)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "runtime cache entry missing".to_owned(),
        })
}

pub async fn create_runtime_cache_prune_proposal(
    endpoint: String,
    cache_dir: Option<String>,
) -> Result<RuntimeCachePruneProposalSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .create_runtime_cache_prune_proposal(CreateRuntimeCachePruneProposalRequest {
            cache_dir: cache_dir.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .proposal
        .map(map_runtime_cache_prune_proposal)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "runtime cache prune proposal missing".to_owned(),
        })
}

pub async fn apply_runtime_cache_cleanup(
    endpoint: String,
    cache_dir: Option<String>,
    apply: bool,
    proposal: RuntimeCachePruneProposalSnapshot,
) -> Result<RuntimeCacheCleanupEvidenceSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .apply_runtime_cache_cleanup(ApplyRuntimeCacheCleanupRequest {
            cache_dir: cache_dir.unwrap_or_default(),
            apply,
            proposal: Some(proto_runtime_cache_prune_proposal(proposal)),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .evidence
        .map(map_runtime_cache_cleanup_evidence)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "runtime cache cleanup evidence missing".to_owned(),
        })
}
