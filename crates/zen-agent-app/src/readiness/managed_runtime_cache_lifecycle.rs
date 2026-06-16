use anyhow::Result;
use zen_agent_domain::{
    ManagedRuntimeConfig, RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot,
    RuntimeCachePruneProposal,
};
use zen_agent_ports::RuntimeCacheLifecyclePort;

use crate::app::services::extensions::ExtensionService;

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
    ExtensionService::list_managed_runtime_cache_entries(lifecycle, input).await
}

pub async fn inspect_managed_runtime_cache_entry(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheEntryInput,
) -> Result<RuntimeCacheEntrySnapshot> {
    ExtensionService::inspect_managed_runtime_cache_entry(lifecycle, input).await
}

pub async fn verify_managed_runtime_cache_entry(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheEntryInput,
) -> Result<RuntimeCacheEntrySnapshot> {
    ExtensionService::verify_managed_runtime_cache_entry(lifecycle, input).await
}

pub async fn create_managed_runtime_cache_prune_proposal(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheLifecycleInput,
) -> Result<RuntimeCachePruneProposal> {
    ExtensionService::create_managed_runtime_cache_prune_proposal(lifecycle, input).await
}

pub async fn apply_managed_runtime_cache_cleanup(
    lifecycle: &dyn RuntimeCacheLifecyclePort,
    input: ManagedRuntimeCacheCleanupInput,
) -> Result<RuntimeCacheCleanupEvidence> {
    ExtensionService::apply_managed_runtime_cache_cleanup(lifecycle, input).await
}
