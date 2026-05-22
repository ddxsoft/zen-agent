use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExternalSourceTrustPolicyQuery {
    pub source_kind: Option<ExternalSourceKind>,
}

#[async_trait]
pub trait ExternalSourceTrustPolicyStorePort: Send + Sync {
    async fn upsert_trust_policy(
        &self,
        policy: ExternalSourceTrustPolicy,
    ) -> Result<ExternalSourceTrustPolicy>;

    async fn list_trust_policies(
        &self,
        query: ExternalSourceTrustPolicyQuery,
    ) -> Result<Vec<ExternalSourceTrustPolicy>>;

    async fn get_trust_policy_for_source(
        &self,
        source_kind: ExternalSourceKind,
        source_id: &ExternalSourceId,
    ) -> Result<Option<ExternalSourceTrustPolicy>>;
}
