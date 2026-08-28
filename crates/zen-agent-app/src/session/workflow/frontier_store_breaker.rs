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
