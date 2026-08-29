use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::FrontierRuntimePolicyOverride;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFrontierRuntimePolicyOverrideRecord {
    pub workspace_id: String,
    pub override_policy: FrontierRuntimePolicyOverride,
    pub policy_digest: String,
    pub rollback_owner_note: String,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceFrontierRuntimePolicyEnvelope {
    Decoded(WorkspaceFrontierRuntimePolicyOverrideRecord),
    Malformed {
        workspace_id: String,
        policy_digest: String,
        reason_code: String,
    },
}

#[async_trait]
pub trait WorkspaceFrontierRuntimePolicyStorePort: Send + Sync {
    async fn upsert_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: String,
        override_policy: FrontierRuntimePolicyOverride,
        rollback_owner_note: String,
        updated_at: OffsetDateTime,
    ) -> Result<WorkspaceFrontierRuntimePolicyOverrideRecord>;

    async fn get_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<Option<WorkspaceFrontierRuntimePolicyEnvelope>>;

    async fn clear_workspace_frontier_runtime_policy_override(
        &self,
        workspace_id: &str,
    ) -> Result<()>;
}
