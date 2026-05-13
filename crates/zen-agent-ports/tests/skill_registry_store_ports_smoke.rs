use async_trait::async_trait;
use zen_agent_domain::{
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionId,
};
use zen_agent_ports::SkillRegistryStorePort;

#[derive(Clone)]
struct CompileOnlySkillRegistryStore;

#[async_trait]
impl SkillRegistryStorePort for CompileOnlySkillRegistryStore {
    async fn upsert_skill_registry_entry(
        &self,
        entry: SkillRegistryEntry,
    ) -> anyhow::Result<SkillRegistryEntry> {
        Ok(entry)
    }

    async fn create_skill_version(&self, version: SkillVersion) -> anyhow::Result<SkillVersion> {
        Ok(version)
    }

    async fn get_skill_registry_entry(
        &self,
        _id: &SkillRegistryEntryId,
    ) -> anyhow::Result<Option<SkillRegistryEntry>> {
        Ok(None)
    }

    async fn get_skill_registry_entry_by_stable_name(
        &self,
        _stable_name: &str,
    ) -> anyhow::Result<Option<SkillRegistryEntry>> {
        Ok(None)
    }

    async fn get_skill_version(
        &self,
        _id: &SkillVersionId,
    ) -> anyhow::Result<Option<SkillVersion>> {
        Ok(None)
    }

    async fn list_skill_registry_entries(
        &self,
        _state: Option<SkillRegistryEntryState>,
        _limit: usize,
    ) -> anyhow::Result<Vec<SkillRegistryEntry>> {
        Ok(Vec::new())
    }

    async fn list_skill_versions(
        &self,
        _entry_id: &SkillRegistryEntryId,
    ) -> anyhow::Result<Vec<SkillVersion>> {
        Ok(Vec::new())
    }

    async fn list_active_skill_versions(&self) -> anyhow::Result<Vec<SkillVersion>> {
        Ok(Vec::new())
    }

    async fn set_active_skill_version(
        &self,
        _entry_id: &SkillRegistryEntryId,
        _version_id: &SkillVersionId,
    ) -> anyhow::Result<Option<SkillVersion>> {
        Ok(None)
    }

    async fn set_skill_registry_entry_state(
        &self,
        _entry_id: &SkillRegistryEntryId,
        _state: SkillRegistryEntryState,
    ) -> anyhow::Result<Option<SkillRegistryEntry>> {
        Ok(None)
    }

    async fn mark_skill_version_rolled_back(
        &self,
        _from_version_id: &SkillVersionId,
        _to_version_id: &SkillVersionId,
    ) -> anyhow::Result<Option<SkillVersion>> {
        Ok(None)
    }

    async fn update_skill_version_effectiveness(
        &self,
        version: SkillVersion,
    ) -> anyhow::Result<SkillVersion> {
        Ok(version)
    }
}

#[test]
fn skill_registry_store_port_is_runtime_compatible() {
    fn assert_port<T: SkillRegistryStorePort + Send + Sync>() {}
    assert_port::<CompileOnlySkillRegistryStore>();
}
