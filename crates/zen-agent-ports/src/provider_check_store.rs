use std::collections::BTreeMap;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::ProviderCheckEvidence;

#[async_trait]
pub trait ProviderCheckStorePort: Send + Sync {
    async fn record_provider_check_evidence(
        &self,
        evidence: ProviderCheckEvidence,
    ) -> Result<ProviderCheckEvidence>;

    async fn latest_provider_check_evidence(
        &self,
        profile_name: &str,
    ) -> Result<Option<ProviderCheckEvidence>>;

    async fn latest_provider_check_evidence_batch(
        &self,
        profile_names: &[String],
    ) -> Result<BTreeMap<String, ProviderCheckEvidence>> {
        let mut results = BTreeMap::new();
        for profile_name in profile_names {
            if let Some(evidence) = self.latest_provider_check_evidence(profile_name).await? {
                results.insert(profile_name.clone(), evidence);
            }
        }
        Ok(results)
    }
}
