use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    AutonomyAuditEvent, AutonomyAuditEventId, AutonomyLevel, DelegationScope, DelegationScopeId,
    StewardshipGoalId,
};

#[async_trait]
pub trait AutonomyStorePort: Send + Sync {
    async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: AutonomyLevel,
    ) -> Result<AutonomyLevel>;
    async fn get_workspace_autonomy_level(&self, workspace_id: &str) -> Result<AutonomyLevel>;
    async fn upsert_delegation_scope(&self, scope: DelegationScope) -> Result<DelegationScope>;
    async fn get_delegation_scope(
        &self,
        scope_id: &DelegationScopeId,
    ) -> Result<Option<DelegationScope>>;
    async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<DelegationScope>>;
    async fn list_active_delegations_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        now: OffsetDateTime,
    ) -> Result<Vec<DelegationScope>>;
    async fn record_autonomy_audit_event(
        &self,
        event: AutonomyAuditEvent,
    ) -> Result<AutonomyAuditEvent>;
    async fn get_autonomy_audit_event(
        &self,
        event_id: &AutonomyAuditEventId,
    ) -> Result<Option<AutonomyAuditEvent>>;
    async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEvent>>;
}
