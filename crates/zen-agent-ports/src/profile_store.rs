use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProfileFact, ProfileFactId, ProfileFactState, UserId};

#[async_trait]
pub trait ProfileFactStorePort: Send + Sync {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact>;

    async fn get_profile_fact(
        &self,
        owner_id: &UserId,
        profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>>;

    async fn get_profile_fact_by_key(
        &self,
        owner_id: &UserId,
        profile_key: &str,
    ) -> Result<Option<ProfileFact>>;

    async fn list_profile_facts(
        &self,
        owner_id: &UserId,
        state: Option<ProfileFactState>,
        limit: usize,
    ) -> Result<Vec<ProfileFact>>;

    async fn list_active_profile_facts_for_context(
        &self,
        owner_id: &UserId,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<ProfileFact>>;

    async fn disable_profile_fact(
        &self,
        owner_id: &UserId,
        profile_fact_id: &ProfileFactId,
        reason: String,
    ) -> Result<Option<ProfileFact>>;

    async fn reset_profile_facts(&self, owner_id: &UserId) -> Result<u64>;
}
