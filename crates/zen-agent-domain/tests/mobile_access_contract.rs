use zen_agent_domain::mobile_access::{OwnerKey, PageQuery, PublicTurnStatus};

#[test]
fn owner_identity_requires_all_three_nonempty_components() {
    assert!(OwnerKey::new("", "member", "instance").is_err());
    assert!(OwnerKey::new("https://issuer.example", " ", "instance").is_err());
    let a = OwnerKey::new("https://issuer.example", "member", "a").unwrap();
    let b = OwnerKey::new("https://issuer.example", "member", "b").unwrap();
    assert_ne!(a, b);
}

#[test]
fn cancelling_is_active_and_unconfirmed_interruption_remains_blocked() {
    assert!(PublicTurnStatus::Cancelling.is_active());
    assert!(!PublicTurnStatus::Succeeded.is_active());
    assert!(!PublicTurnStatus::Interrupted.is_active());
    assert!(PublicTurnStatus::Running.can_transition_to(PublicTurnStatus::Cancelling));
    assert!(!PublicTurnStatus::Succeeded.can_transition_to(PublicTurnStatus::Running));
    assert!(!PublicTurnStatus::Cancelled.can_transition_to(PublicTurnStatus::Succeeded));
}

#[test]
fn pagination_rejects_unbounded_queries() {
    assert!(PageQuery::new(0, None, None).is_err());
    assert!(PageQuery::new(101, None, None).is_err());
    assert!(PageQuery::new(20, None, None).is_ok());
}
