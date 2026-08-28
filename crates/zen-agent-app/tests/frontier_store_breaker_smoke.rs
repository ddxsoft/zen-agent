use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    apply_frontier_store_observation_for_test, plan_frontier_store_attempt_for_test,
    FrontierStoreObservation,
};
use zen_agent_domain::{
    FrontierStoreBreakerPolicy, FrontierStoreBreakerRecord, FrontierStoreBreakerState,
    FrontierStoreFailureKind, SessionId,
};

#[test]
fn conflicts_and_rejections_are_neutral_but_store_failures_open_breaker() -> Result<()> {
    let policy = FrontierStoreBreakerPolicy::default();
    let now = OffsetDateTime::UNIX_EPOCH;
    let closed = FrontierStoreBreakerRecord::new(SessionId(Uuid::from_u128(1)), true, now);
    assert_eq!(
        apply_frontier_store_observation_for_test(
            &policy,
            &closed,
            FrontierStoreObservation::Conflict,
            now
        )?,
        closed
    );
    assert_eq!(
        apply_frontier_store_observation_for_test(
            &policy,
            &closed,
            FrontierStoreObservation::Rejected,
            now
        )?,
        closed
    );
    let one = apply_frontier_store_observation_for_test(
        &policy,
        &closed,
        FrontierStoreObservation::Failure(FrontierStoreFailureKind::TransactionFailed),
        now,
    )?;
    let two = apply_frontier_store_observation_for_test(
        &policy,
        &one,
        FrontierStoreObservation::Failure(FrontierStoreFailureKind::CommitFailed),
        now,
    )?;
    let open = apply_frontier_store_observation_for_test(
        &policy,
        &two,
        FrontierStoreObservation::Failure(FrontierStoreFailureKind::RepairFailed),
        now,
    )?;
    assert_eq!(open.state, FrontierStoreBreakerState::Open);
    assert_eq!(open.consecutive_failures, 3);
    Ok(())
}

#[test]
fn cooldown_allows_one_half_open_probe_and_success_resets() -> Result<()> {
    let policy = FrontierStoreBreakerPolicy::default();
    let session_id = SessionId(Uuid::from_u128(2));
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut current = FrontierStoreBreakerRecord::new(session_id.clone(), true, now);
    for _ in 0..3 {
        current = apply_frontier_store_observation_for_test(
            &policy,
            &current,
            FrontierStoreObservation::Failure(FrontierStoreFailureKind::TransactionFailed),
            now,
        )?;
    }
    assert!(
        !plan_frontier_store_attempt_for_test(
            &policy,
            Some(current.clone()),
            session_id.clone(),
            true,
            now + time::Duration::seconds(59)
        )?
        .permitted
    );
    let probe = plan_frontier_store_attempt_for_test(
        &policy,
        Some(current),
        session_id,
        true,
        now + time::Duration::seconds(60),
    )?;
    assert!(probe.permitted);
    assert_eq!(probe.breaker.state, FrontierStoreBreakerState::HalfOpen);
    let closed = apply_frontier_store_observation_for_test(
        &policy,
        &probe.breaker,
        FrontierStoreObservation::Success,
        now + time::Duration::seconds(61),
    )?;
    assert_eq!(closed.state, FrontierStoreBreakerState::Closed);
    assert_eq!(closed.consecutive_failures, 0);
    Ok(())
}

#[test]
fn operator_disabled_never_masquerades_as_failure() -> Result<()> {
    let policy = FrontierStoreBreakerPolicy::default();
    let session_id = SessionId(Uuid::from_u128(3));
    let plan = plan_frontier_store_attempt_for_test(
        &policy,
        None,
        session_id,
        false,
        OffsetDateTime::UNIX_EPOCH,
    )?;
    assert!(!plan.permitted);
    assert_eq!(
        plan.breaker.state,
        FrontierStoreBreakerState::OperatorDisabled
    );
    assert!(plan.breaker.reason.is_none());
    Ok(())
}
