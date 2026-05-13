use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyAuditEvent, AutonomyAuditEventId, AutonomyLevel, DelegationScope, DelegationScopeId,
    StewardshipGoalId,
};
use zen_agent_ports::AutonomyStorePort;

#[tokio::test]
async fn autonomy_store_port_covers_level_delegation_revocation_and_audit() -> Result<()> {
    struct PlaceholderStore;

    #[async_trait]
    impl AutonomyStorePort for PlaceholderStore {
        async fn set_workspace_autonomy_level(
            &self,
            _workspace_id: &str,
            level: AutonomyLevel,
        ) -> Result<AutonomyLevel> {
            Ok(level)
        }

        async fn get_workspace_autonomy_level(
            &self,
            _workspace_id: &str,
        ) -> Result<AutonomyLevel> {
            Ok(AutonomyLevel::ObserveOnly)
        }

        async fn upsert_delegation_scope(
            &self,
            scope: DelegationScope,
        ) -> Result<DelegationScope> {
            Ok(scope)
        }

        async fn get_delegation_scope(
            &self,
            _scope_id: &DelegationScopeId,
        ) -> Result<Option<DelegationScope>> {
            Ok(None)
        }

        async fn list_delegation_scopes(
            &self,
            _workspace_id: &str,
            _state: Option<&str>,
            _limit: usize,
        ) -> Result<Vec<DelegationScope>> {
            Ok(vec![])
        }

        async fn list_active_delegations_for_goal(
            &self,
            _goal_id: &StewardshipGoalId,
            _now: OffsetDateTime,
        ) -> Result<Vec<DelegationScope>> {
            Ok(vec![])
        }

        async fn record_autonomy_audit_event(
            &self,
            event: AutonomyAuditEvent,
        ) -> Result<AutonomyAuditEvent> {
            Ok(event)
        }

        async fn get_autonomy_audit_event(
            &self,
            _event_id: &AutonomyAuditEventId,
        ) -> Result<Option<AutonomyAuditEvent>> {
            Ok(None)
        }

        async fn list_autonomy_audit_events(
            &self,
            _workspace_id: &str,
            _limit: usize,
        ) -> Result<Vec<AutonomyAuditEvent>> {
            Ok(vec![])
        }
    }

    fn assert_port<T: AutonomyStorePort>() {}
    assert_port::<PlaceholderStore>();

    let _scope_id = DelegationScopeId(Uuid::new_v4());
    Ok(())
}
