use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionId,
};

#[async_trait]
pub trait SkillRegistryStorePort: Send + Sync {
    async fn upsert_skill_registry_entry(
        &self,
        entry: SkillRegistryEntry,
    ) -> Result<SkillRegistryEntry>;

    async fn create_skill_version(&self, version: SkillVersion) -> Result<SkillVersion>;

    async fn get_skill_registry_entry(
        &self,
        id: &SkillRegistryEntryId,
    ) -> Result<Option<SkillRegistryEntry>>;

    async fn get_skill_registry_entry_by_stable_name(
        &self,
        stable_name: &str,
    ) -> Result<Option<SkillRegistryEntry>>;

    async fn get_skill_version(&self, id: &SkillVersionId) -> Result<Option<SkillVersion>>;

    async fn list_skill_registry_entries(
        &self,
        state: Option<SkillRegistryEntryState>,
        limit: usize,
    ) -> Result<Vec<SkillRegistryEntry>>;

    async fn list_skill_versions(
        &self,
        entry_id: &SkillRegistryEntryId,
    ) -> Result<Vec<SkillVersion>>;

    async fn list_active_skill_versions(&self) -> Result<Vec<SkillVersion>>;

    async fn set_active_skill_version(
        &self,
        entry_id: &SkillRegistryEntryId,
        version_id: &SkillVersionId,
    ) -> Result<Option<SkillVersion>>;

    async fn set_skill_registry_entry_state(
        &self,
        entry_id: &SkillRegistryEntryId,
        state: SkillRegistryEntryState,
    ) -> Result<Option<SkillRegistryEntry>>;

    async fn mark_skill_version_rolled_back(
        &self,
        from_version_id: &SkillVersionId,
        to_version_id: &SkillVersionId,
    ) -> Result<Option<SkillVersion>>;

    async fn update_skill_version_effectiveness(
        &self,
        version: SkillVersion,
    ) -> Result<SkillVersion>;
}
