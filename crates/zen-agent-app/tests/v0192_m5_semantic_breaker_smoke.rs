use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    SemanticFoldBreakerReason, SemanticFoldBreakerRecord, SemanticFoldBreakerState,
    SemanticFoldPolicy,
};

fn record(route: &str, revision: u16) -> SemanticFoldBreakerRecord {
    SemanticFoldBreakerRecord::new(
        "workspace-a",
        route,
        "provider-a",
        "model-a",
        "policy-a",
        revision,
        true,
        OffsetDateTime::UNIX_EPOCH,
    )
}

#[test]
fn three_counted_failures_open_then_one_half_open_probe_resets_on_success() {
    let policy = SemanticFoldPolicy::v0192_canary();
    let mut current = record("primary", 1);
    for second in 1..=3 {
        current = zen_agent_app::apply_semantic_breaker_observation_for_test(
            &policy,
            &current,
            zen_agent_app::SemanticBreakerObservation::Failure(SemanticFoldBreakerReason::Timeout),
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(second),
        )
        .unwrap();
    }
    assert_eq!(current.state, SemanticFoldBreakerState::Open);
    assert!(
        !zen_agent_app::plan_semantic_breaker_attempt_for_test(
            &policy,
            Some(current.clone()),
            record("primary", 1),
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(59)
        )
        .unwrap()
        .permitted
    );
    let probe = zen_agent_app::plan_semantic_breaker_attempt_for_test(
        &policy,
        Some(current),
        record("primary", 1),
        OffsetDateTime::UNIX_EPOCH + Duration::seconds(63),
    )
    .unwrap();
    assert!(probe.permitted);
    assert_eq!(probe.breaker.state, SemanticFoldBreakerState::HalfOpen);
    let reset = zen_agent_app::apply_semantic_breaker_observation_for_test(
        &policy,
        &probe.breaker,
        zen_agent_app::SemanticBreakerObservation::Success,
        OffsetDateTime::UNIX_EPOCH + Duration::seconds(64),
    )
    .unwrap();
    assert_eq!(reset.state, SemanticFoldBreakerState::Closed);
    assert_eq!(reset.consecutive_failures, 0);
}

#[test]
fn neutral_outcomes_do_not_increment_and_identity_drift_fails_closed() {
    let policy = SemanticFoldPolicy::v0192_canary();
    let current = record("primary", 1);
    for observation in [
        zen_agent_app::SemanticBreakerObservation::PolicyDenied,
        zen_agent_app::SemanticBreakerObservation::DuplicateCandidate,
        zen_agent_app::SemanticBreakerObservation::NoMeasurableBenefit,
    ] {
        let next = zen_agent_app::apply_semantic_breaker_observation_for_test(
            &policy,
            &current,
            observation,
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(1),
        )
        .unwrap();
        assert_eq!(next.consecutive_failures, 0);
    }
    assert!(zen_agent_app::plan_semantic_breaker_attempt_for_test(
        &policy,
        Some(current),
        record("secondary", 1),
        OffsetDateTime::UNIX_EPOCH + Duration::seconds(1)
    )
    .is_err());
}
