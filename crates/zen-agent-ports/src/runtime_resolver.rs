use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, RuntimeBootstrapEvidence,
    RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot, RuntimeCachePruneProposal,
    RuntimeResolutionEvidence, RuntimeSourcePolicy,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeResolveRequest {
    pub kind: ManagedRuntimeKind,
    pub config: ManagedRuntimeConfig,
}

#[async_trait]
pub trait RuntimeResolverPort: Send + Sync {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> Result<RuntimeResolutionEvidence>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeBootstrapRequest {
    pub kind: ManagedRuntimeKind,
    pub config: ManagedRuntimeConfig,
    pub source_policy: RuntimeSourcePolicy,
}

#[async_trait]
pub trait RuntimeBootstrapPort: Send + Sync {
    async fn bootstrap_runtime(
        &self,
        request: RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapEvidence>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheLifecycleListRequest {
    pub config: ManagedRuntimeConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheLifecycleInspectRequest {
    pub config: ManagedRuntimeConfig,
    pub cache_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheLifecycleVerifyRequest {
    pub config: ManagedRuntimeConfig,
    pub cache_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCachePruneProposalRequest {
    pub config: ManagedRuntimeConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCacheCleanupApplyRequest {
    pub config: ManagedRuntimeConfig,
    pub proposal: RuntimeCachePruneProposal,
}

#[async_trait]
pub trait RuntimeCacheLifecyclePort: Send + Sync {
    async fn list_cache_entries(
        &self,
        request: RuntimeCacheLifecycleListRequest,
    ) -> Result<Vec<RuntimeCacheEntrySnapshot>>;

    async fn inspect_cache_entry(
        &self,
        request: RuntimeCacheLifecycleInspectRequest,
    ) -> Result<RuntimeCacheEntrySnapshot>;

    async fn verify_cache_entry(
        &self,
        request: RuntimeCacheLifecycleVerifyRequest,
    ) -> Result<RuntimeCacheEntrySnapshot>;

    async fn create_prune_proposal(
        &self,
        request: RuntimeCachePruneProposalRequest,
    ) -> Result<RuntimeCachePruneProposal>;

    async fn apply_cleanup(
        &self,
        request: RuntimeCacheCleanupApplyRequest,
    ) -> Result<RuntimeCacheCleanupEvidence>;
}
