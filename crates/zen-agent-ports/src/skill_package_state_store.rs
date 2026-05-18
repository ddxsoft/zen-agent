use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SkillPackageStateRecord, WorkspaceId};

#[async_trait]
pub trait SkillPackageStateStorePort: std::fmt::Debug + Send + Sync {
    async fn get_skill_package_state(
        &self,
        workspace_id: &WorkspaceId,
        skill_name: &str,
    ) -> Result<Option<SkillPackageStateRecord>>;

    async fn upsert_skill_package_state(&self, record: SkillPackageStateRecord) -> Result<()>;

    async fn list_skill_package_states(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Vec<SkillPackageStateRecord>>;

    async fn list_disabled_skill_names(&self, workspace_id: &WorkspaceId) -> Result<Vec<String>>;
}
