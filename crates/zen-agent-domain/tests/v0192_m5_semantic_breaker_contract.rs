use time::OffsetDateTime;
use zen_agent_domain::{
    SemanticFoldBreakerReason, SemanticFoldBreakerRecord, SemanticFoldBreakerState,
};

fn record() -> SemanticFoldBreakerRecord {
    SemanticFoldBreakerRecord::new(
        "workspace-a",
        "primary",
        "provider-a",
        "model-a",
        "policy-a",
        1,
        true,
        OffsetDateTime::UNIX_EPOCH,
    )
}

#[test]
fn semantic_breaker_identity_includes_route_and_policy_revision() {
    let record = record();
    record.validate().unwrap();
    assert_eq!(record.route_id, "primary");
    assert_eq!(record.data_processing_policy_revision, 1);
    let mut invalid = record.clone();
    invalid.route_id.clear();
    assert!(invalid.validate().is_err());
}

#[test]
fn breaker_states_and_reasons_have_canonical_names() {
    for state in SemanticFoldBreakerState::ALL {
        assert_eq!(
            SemanticFoldBreakerState::parse_canonical(state.as_str()),
            Some(state)
        );
    }
    for reason in SemanticFoldBreakerReason::ALL {
        assert_eq!(
            SemanticFoldBreakerReason::parse_canonical(reason.as_str()),
            Some(reason)
        );
    }
}
