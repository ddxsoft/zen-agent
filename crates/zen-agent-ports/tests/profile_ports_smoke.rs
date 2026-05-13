use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProfileFact, ProfileFactId, ProfileFactState};
use zen_agent_ports::ProfileFactStorePort;

struct InMemoryProfileStore;

#[async_trait]
impl ProfileFactStorePort for InMemoryProfileStore {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
        Ok(fact)
    }

    async fn get_profile_fact(
        &self,
        _profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>> {
        Ok(None)
    }

    async fn get_profile_fact_by_key(&self, _profile_key: &str) -> Result<Option<ProfileFact>> {
        Ok(None)
    }

    async fn list_profile_facts(
        &self,
        _state: Option<ProfileFactState>,
        _limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        Ok(Vec::new())
    }

    async fn list_active_profile_facts_for_context(
        &self,
        _workspace_id: &str,
        _limit: usize,
    ) -> Result<Vec<ProfileFact>> {
        Ok(Vec::new())
    }

    async fn disable_profile_fact(
        &self,
        _profile_fact_id: &ProfileFactId,
        _reason: String,
    ) -> Result<Option<ProfileFact>> {
        Ok(None)
    }

    async fn reset_profile_facts(&self) -> Result<u64> {
        Ok(0)
    }
}

#[tokio::test]
async fn profile_store_port_exposes_operator_and_prompt_queries() -> Result<()> {
    let store = InMemoryProfileStore;
    assert!(store.list_profile_facts(None, 16).await?.is_empty());
    assert!(store
        .list_active_profile_facts_for_context("default", 16)
        .await?
        .is_empty());
    assert_eq!(store.reset_profile_facts().await?, 0);
    Ok(())
}
