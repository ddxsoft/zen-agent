use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::ContextReductionPolicyOverride;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceReductionPolicyOverrideRecord {
    pub workspace_id: String,
    pub override_policy: ContextReductionPolicyOverride,
    pub policy_digest: String,
    pub rollback_owner_note: String,
    pub updated_at: OffsetDateTime,
}

#[async_trait]
pub trait WorkspaceReductionPolicyStorePort: Send + Sync {
    async fn upsert_workspace_reduction_policy_override(
        &self,
        workspace_id: String,
        override_policy: ContextReductionPolicyOverride,
        rollback_owner_note: String,
        updated_at: OffsetDateTime,
    ) -> Result<WorkspaceReductionPolicyOverrideRecord>;

    async fn get_workspace_reduction_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceReductionPolicyOverrideRecord>>;

    async fn clear_workspace_reduction_policy_override(&self, workspace_id: &str) -> Result<()>;
}
