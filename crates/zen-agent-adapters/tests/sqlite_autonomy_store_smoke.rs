use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventKind, AutonomyDecision,
    AutonomyLevel, DelegationScope, DelegationScopeId, StewardshipGoalId,
};
use zen_agent_ports::AutonomyStorePort;

#[tokio::test]
async fn sqlite_autonomy_store_persists_level_scope_revocation_and_audit() -> Result<()> {
    let db_url = temp_sqlite_database_url("autonomy-store");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;

    first
        .set_workspace_autonomy_level("default", AutonomyLevel::ScopedAutoAction)
        .await?;
    let goal_id = StewardshipGoalId(Uuid::new_v4());
    let mut scope = DelegationScope::new(
        DelegationScopeId(Uuid::new_v4()),
        "default",
        goal_id.clone(),
        AutonomyLevel::ScopedAutoAction,
        vec![AutonomyActionKind::DraftResponse],
        vec!["stub.safe_tool".to_owned()],
        vec!["email".to_owned()],
        now,
        now + Duration::hours(1),
        "Draft only.",
    );
    scope = first.upsert_delegation_scope(scope).await?;
    first
        .record_autonomy_audit_event(AutonomyAuditEvent::new(
            Uuid::new_v4(),
            "default",
            AutonomyAuditEventKind::DelegationGranted,
            Some(scope.delegation_scope_id.clone()),
            Some(AutonomyDecision::allowed(
                AutonomyActionKind::DraftResponse,
                "scope granted",
                now,
            )),
            "operator granted scope",
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened.get_workspace_autonomy_level("default").await?,
        AutonomyLevel::ScopedAutoAction
    );
    assert!(reopened
        .get_delegation_scope(&scope.delegation_scope_id)
        .await?
        .is_some());
    assert_eq!(
        reopened
            .list_active_delegations_for_goal(&goal_id, now)
            .await?
            .len(),
        1
    );
    assert_eq!(
        reopened
            .list_autonomy_audit_events("default", 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
