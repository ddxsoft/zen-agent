use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProviderProfile, ProviderProfileName};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchActiveProfileRequest {
    pub profile_name: ProviderProfileName,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchActiveModelRequest {
    pub profile_name: ProviderProfileName,
    pub model: String,
}

#[async_trait]
pub trait ProviderProfileStorePort: Send + Sync {
    async fn upsert_provider_profile(&self, profile: ProviderProfile) -> Result<ProviderProfile>;

    async fn list_provider_profiles(&self) -> Result<Vec<ProviderProfile>>;

    async fn get_provider_profile_by_name(
        &self,
        name: &ProviderProfileName,
    ) -> Result<Option<ProviderProfile>>;

    async fn get_active_provider_profile(&self) -> Result<Option<ProviderProfile>>;

    async fn switch_active_provider_profile(
        &self,
        request: SwitchActiveProfileRequest,
    ) -> Result<Option<ProviderProfile>>;

    async fn switch_active_model(
        &self,
        request: SwitchActiveModelRequest,
    ) -> Result<Option<ProviderProfile>>;
}
