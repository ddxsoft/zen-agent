use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventKind, AutonomyDecision,
    AutonomyDecisionKind, AutonomyLevel, DelegationScope, DelegationScopeId, DelegationScopeState,
    StewardshipGoalId,
};

#[test]
fn autonomy_domain_validates_levels_delegations_decisions_and_audit_events() {
    let now = OffsetDateTime::now_utc();
    assert_eq!(AutonomyLevel::ObserveOnly.as_str(), "OBSERVE_ONLY");
    assert_eq!(
        AutonomyLevel::ScopedAutoAction.as_str(),
        "SCOPED_AUTO_ACTION"
    );

    let scope = DelegationScope::new(
        DelegationScopeId(Uuid::new_v4()),
        "default",
        StewardshipGoalId(Uuid::new_v4()),
        AutonomyLevel::ScopedAutoAction,
        vec![
            AutonomyActionKind::DraftResponse,
            AutonomyActionKind::ToolExecution,
        ],
        vec!["stub.safe_tool".to_owned()],
        vec!["email".to_owned()],
        now,
        now + Duration::hours(2),
        "Draft and run safe local preparation only.",
    );
    assert_eq!(scope.state, DelegationScopeState::Active);
    assert!(scope.covers_action(
        &AutonomyActionKind::DraftResponse,
        Some("email"),
        Some("stub.safe_tool"),
        now
    ));
    assert!(scope.validate().is_ok());

    let decision = AutonomyDecision::requires_approval(
        AutonomyActionKind::ChannelSend,
        "external send requires operator approval",
        now,
    );
    assert_eq!(decision.kind, AutonomyDecisionKind::RequiresApproval);
    assert!(decision.validate().is_ok());

    let audit = AutonomyAuditEvent::new(
        Uuid::new_v4(),
        AutonomyAuditEventKind::DecisionRecorded,
        Some(scope.delegation_scope_id.clone()),
        Some(decision.clone()),
        "channel=email; goal delegated",
        now,
    );
    assert!(audit.validate().is_ok());
}
