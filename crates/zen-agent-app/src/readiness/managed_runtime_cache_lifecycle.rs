use anyhow::Result;
use zen_agent_domain::{
    ManagedRuntimeConfig, RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot,
    RuntimeCacheLifecycleReasonCode, RuntimeCachePruneProposal,
};
use zen_agent_ports::{
    RuntimeCacheCleanupApplyRequest, RuntimeCacheLifecycleInspectRequest,
    RuntimeCacheLifecycleListRequest, RuntimeCacheLifecyclePort,
    RuntimeCacheLifecycleVerifyRequest, RuntimeCachePruneProposalRequest,
};

#[derive(Debug, Clone)]
pub struct ManagedRuntimeCacheLifecycleInput {
    pub config: ManagedRuntimeConfig,
}

#[derive(Debug, Clone)]
pub struct ManagedRuntimeCacheEntryInput {
    pub config: ManagedRuntimeConfig,
    pub cache_key: String,
}

#[derive(Debug, Clone)]
pub struct ManagedRuntimeCacheCleanupInput {
    pub config: ManagedRuntimeConfig,
    pub proposal: RuntimeCachePruneProposal,
    pub apply: bool,
}

pub async fn list_managed_runtime_cache_entries(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheLifecycleInput,
) -> Result<Vec<RuntimeCacheEntrySnapshot>> {
    lifecycle
        .list_cache_entries(RuntimeCacheLifecycleListRequest {
            config: input.config,
        })
        .await
}

pub async fn inspect_managed_runtime_cache_entry(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheEntryInput,
) -> Result<RuntimeCacheEntrySnapshot> {
    lifecycle
        .inspect_cache_entry(RuntimeCacheLifecycleInspectRequest {
            config: input.config,
            cache_key: input.cache_key,
        })
        .await
}

pub async fn verify_managed_runtime_cache_entry(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheEntryInput,
) -> Result<RuntimeCacheEntrySnapshot> {
    lifecycle
        .verify_cache_entry(RuntimeCacheLifecycleVerifyRequest {
            config: input.config,
            cache_key: input.cache_key,
        })
        .await
}

pub async fn create_managed_runtime_cache_prune_proposal(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheLifecycleInput,
) -> Result<RuntimeCachePruneProposal> {
    lifecycle
        .create_prune_proposal(RuntimeCachePruneProposalRequest {
            config: input.config,
        })
        .await
}

pub async fn apply_managed_runtime_cache_cleanup(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheCleanupInput,
) -> Result<RuntimeCacheCleanupEvidence> {
    if !input.apply {
        return Ok(RuntimeCacheCleanupEvidence {
            proposal_id: input.proposal.proposal_id,
            applied: false,
            deleted_cache_keys: Vec::new(),
            skipped_cache_keys: input
                .proposal
                .entries
                .into_iter()
                .map(|entry| entry.cache_key)
                .collect(),
            reason_code: RuntimeCacheLifecycleReasonCode::CleanupNoop,
            operator_hint: Some("Cleanup requires explicit operator intent.".to_owned()),
        });
    }

    lifecycle
        .apply_cleanup(RuntimeCacheCleanupApplyRequest {
            config: input.config,
            proposal: input.proposal,
        })
        .await
}
