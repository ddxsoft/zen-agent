use anyhow::{anyhow, Result};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    SemanticFoldBreakerReason, SemanticFoldBreakerRecord, SemanticFoldBreakerState,
    SemanticFoldPolicy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticBreakerObservation {
    Success,
    Failure(SemanticFoldBreakerReason),
    PolicyDenied,
    DuplicateCandidate,
    NoMeasurableBenefit,
    StoreFault,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticBreakerAttemptPlan {
    pub permitted: bool,
    pub breaker: SemanticFoldBreakerRecord,
}

pub fn plan_semantic_breaker_attempt(
    policy: &SemanticFoldPolicy,
    current: Option<SemanticFoldBreakerRecord>,
    identity: SemanticFoldBreakerRecord,
    now: OffsetDateTime,
) -> Result<SemanticBreakerAttemptPlan> {
    identity.validate()?;
    let mut breaker = current.unwrap_or(identity.clone());
    breaker.validate()?;
    if !breaker.same_identity(&identity) || now < breaker.updated_at {
        return Err(anyhow!("semantic breaker identity or timestamp is invalid"));
    }
    let permitted = match breaker.state {
        SemanticFoldBreakerState::Closed => true,
        SemanticFoldBreakerState::OperatorDisabled | SemanticFoldBreakerState::HalfOpen => false,
        SemanticFoldBreakerState::Open => {
            let opened_at = breaker.opened_at.expect("validated open breaker");
            let cooldown = Duration::seconds(i64::try_from(policy.breaker_cooldown_seconds)?);
            if now
                >= opened_at
                    .checked_add(cooldown)
                    .ok_or_else(|| anyhow!("semantic breaker cooldown overflow"))?
            {
                breaker.state = SemanticFoldBreakerState::HalfOpen;
                breaker.half_open_probe_started_at = Some(now);
                breaker.updated_at = now;
                true
            } else {
                false
            }
        }
    };
    breaker.validate()?;
    Ok(SemanticBreakerAttemptPlan { permitted, breaker })
}

pub fn apply_semantic_breaker_observation(
    policy: &SemanticFoldPolicy,
    current: &SemanticFoldBreakerRecord,
    observation: SemanticBreakerObservation,
    now: OffsetDateTime,
) -> Result<SemanticFoldBreakerRecord> {
    current.validate()?;
    if now < current.updated_at {
        return Err(anyhow!("semantic breaker observation timestamp is stale"));
    }
    if matches!(
        observation,
        SemanticBreakerObservation::PolicyDenied
            | SemanticBreakerObservation::DuplicateCandidate
            | SemanticBreakerObservation::NoMeasurableBenefit
            | SemanticBreakerObservation::StoreFault
    ) || current.state == SemanticFoldBreakerState::OperatorDisabled
    {
        return Ok(current.clone());
    }
    match observation {
        SemanticBreakerObservation::Success => Ok(SemanticFoldBreakerRecord::new(
            current.workspace_id.clone(),
            current.route_id.clone(),
            current.provider_id.clone(),
            current.model_id.clone(),
            current.data_processing_policy_id.clone(),
            current.data_processing_policy_revision,
            true,
            now,
        )),
        SemanticBreakerObservation::Failure(reason) => {
            if !matches!(
                reason,
                SemanticFoldBreakerReason::Timeout
                    | SemanticFoldBreakerReason::ProviderFailure
                    | SemanticFoldBreakerReason::UnsafeOutput
                    | SemanticFoldBreakerReason::OutputOversize
                    | SemanticFoldBreakerReason::UnexpectedToolCall
            ) {
                return Err(anyhow!("semantic breaker observation is not countable"));
            }
            let failures = current
                .consecutive_failures
                .checked_add(1)
                .ok_or_else(|| anyhow!("semantic breaker failure count overflow"))?;
            let open = current.state == SemanticFoldBreakerState::HalfOpen
                || failures >= policy.breaker_failure_threshold;
            let record = SemanticFoldBreakerRecord {
                workspace_id: current.workspace_id.clone(),
                route_id: current.route_id.clone(),
                provider_id: current.provider_id.clone(),
                model_id: current.model_id.clone(),
                data_processing_policy_id: current.data_processing_policy_id.clone(),
                data_processing_policy_revision: current.data_processing_policy_revision,
                state: if open {
                    SemanticFoldBreakerState::Open
                } else {
                    SemanticFoldBreakerState::Closed
                },
                reason: open.then_some(reason),
                consecutive_failures: failures,
                opened_at: open.then_some(now),
                half_open_probe_started_at: None,
                updated_at: now,
            };
            record.validate()?;
            Ok(record)
        }
        _ => unreachable!("neutral observations returned above"),
    }
}
