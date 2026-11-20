use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    FrontierStoreBreakerPolicy, FrontierStoreBreakerRecord, FrontierStoreBreakerState,
    FrontierStoreFailureKind, SessionId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrontierStoreObservation {
    Success,
    Conflict,
    Rejected,
    Failure(FrontierStoreFailureKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontierStoreAttemptPlan {
    pub permitted: bool,
    pub breaker: FrontierStoreBreakerRecord,
}

pub fn plan_frontier_store_attempt(
    policy: &FrontierStoreBreakerPolicy,
    current: Option<FrontierStoreBreakerRecord>,
    session_id: SessionId,
    enabled: bool,
    now: OffsetDateTime,
) -> Result<FrontierStoreAttemptPlan> {
    policy.validate()?;
    if !enabled {
        return Ok(FrontierStoreAttemptPlan {
            permitted: false,
            breaker: FrontierStoreBreakerRecord::new(session_id, false, now),
        });
    }
    let mut breaker =
        current.unwrap_or_else(|| FrontierStoreBreakerRecord::new(session_id.clone(), true, now));
    breaker.validate()?;
    if breaker.session_id != session_id || now < breaker.updated_at {
        anyhow::bail!("frontier store breaker identity or timestamp is invalid");
    }
    let permitted = match breaker.state {
        FrontierStoreBreakerState::Closed => true,
        FrontierStoreBreakerState::OperatorDisabled => false,
        FrontierStoreBreakerState::HalfOpen => false,
        FrontierStoreBreakerState::Open => {
            let opened_at = breaker.opened_at.expect("validated open breaker");
            let cooldown = Duration::seconds(i64::try_from(policy.open_cooldown_seconds)?);
            if now
                >= opened_at.checked_add(cooldown).ok_or_else(|| {
                    anyhow::anyhow!("frontier store breaker cooldown timestamp overflow")
                })?
            {
                breaker.state = FrontierStoreBreakerState::HalfOpen;
                breaker.half_open_probe_started_at = Some(now);
                breaker.updated_at = now;
                true
            } else {
                false
            }
        }
    };
    breaker.validate()?;
    Ok(FrontierStoreAttemptPlan { permitted, breaker })
}

pub fn apply_frontier_store_observation(
    policy: &FrontierStoreBreakerPolicy,
    current: &FrontierStoreBreakerRecord,
    observation: FrontierStoreObservation,
    now: OffsetDateTime,
) -> Result<FrontierStoreBreakerRecord> {
    policy.validate()?;
    current.validate()?;
    if now < current.updated_at {
        anyhow::bail!("frontier store breaker observation timestamp is stale");
    }
    if matches!(
        observation,
        FrontierStoreObservation::Conflict | FrontierStoreObservation::Rejected
    ) {
        return Ok(current.clone());
    }
    if current.state == FrontierStoreBreakerState::OperatorDisabled {
        return Ok(current.clone());
    }
    match observation {
        FrontierStoreObservation::Success => Ok(FrontierStoreBreakerRecord::new(
            current.session_id.clone(),
            true,
            now,
        )),
        FrontierStoreObservation::Failure(reason) => {
            let consecutive_failures = current
                .consecutive_failures
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("frontier store breaker failure count overflow"))?;
            let should_open = current.state == FrontierStoreBreakerState::HalfOpen
                || consecutive_failures >= policy.failure_threshold;
            let record = FrontierStoreBreakerRecord {
                session_id: current.session_id.clone(),
                state: if should_open {
                    FrontierStoreBreakerState::Open
                } else {
                    FrontierStoreBreakerState::Closed
                },
                reason: if should_open { Some(reason) } else { None },
                consecutive_failures,
                opened_at: if should_open { Some(now) } else { None },
                half_open_probe_started_at: None,
                updated_at: now,
            };
            record.validate()?;
            Ok(record)
        }
        FrontierStoreObservation::Conflict | FrontierStoreObservation::Rejected => {
            unreachable!("neutral observations returned above")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        apply_frontier_store_observation, plan_frontier_store_attempt, FrontierStoreObservation,
    };
    use anyhow::Result;
    use time::OffsetDateTime;
    use uuid::Uuid;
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
            apply_frontier_store_observation(
                &policy,
                &closed,
                FrontierStoreObservation::Conflict,
                now
            )?,
            closed
        );
        assert_eq!(
            apply_frontier_store_observation(
                &policy,
                &closed,
                FrontierStoreObservation::Rejected,
                now
            )?,
            closed
        );
        let one = apply_frontier_store_observation(
            &policy,
            &closed,
            FrontierStoreObservation::Failure(FrontierStoreFailureKind::TransactionFailed),
            now,
        )?;
        let two = apply_frontier_store_observation(
            &policy,
            &one,
            FrontierStoreObservation::Failure(FrontierStoreFailureKind::CommitFailed),
            now,
        )?;
        let open = apply_frontier_store_observation(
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
            current = apply_frontier_store_observation(
                &policy,
                &current,
                FrontierStoreObservation::Failure(FrontierStoreFailureKind::TransactionFailed),
                now,
            )?;
        }
        assert!(
            !plan_frontier_store_attempt(
                &policy,
                Some(current.clone()),
                session_id.clone(),
                true,
                now + time::Duration::seconds(59)
            )?
            .permitted
        );
        let probe = plan_frontier_store_attempt(
            &policy,
            Some(current),
            session_id,
            true,
            now + time::Duration::seconds(60),
        )?;
        assert!(probe.permitted);
        assert_eq!(probe.breaker.state, FrontierStoreBreakerState::HalfOpen);
        let closed = apply_frontier_store_observation(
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
        let plan = plan_frontier_store_attempt(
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
}
