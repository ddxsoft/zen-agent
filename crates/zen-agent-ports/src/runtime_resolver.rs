use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, RuntimeBootstrapEvidence, RuntimeResolutionEvidence,
    RuntimeSourcePolicy,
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
