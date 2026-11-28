use anyhow::{anyhow, Result};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    SemanticFoldBreakerReason, SemanticFoldBreakerRecord, SemanticFoldBreakerState,
    SemanticFoldPolicy,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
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

#[cfg(test)]
mod tests {
    use super::{
        apply_semantic_breaker_observation, plan_semantic_breaker_attempt,
        SemanticBreakerObservation,
    };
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
            current = apply_semantic_breaker_observation(
                &policy,
                &current,
                SemanticBreakerObservation::Failure(SemanticFoldBreakerReason::Timeout),
                OffsetDateTime::UNIX_EPOCH + Duration::seconds(second),
            )
            .unwrap();
        }
        assert_eq!(current.state, SemanticFoldBreakerState::Open);
        assert!(
            !plan_semantic_breaker_attempt(
                &policy,
                Some(current.clone()),
                record("primary", 1),
                OffsetDateTime::UNIX_EPOCH + Duration::seconds(59)
            )
            .unwrap()
            .permitted
        );
        let probe = plan_semantic_breaker_attempt(
            &policy,
            Some(current),
            record("primary", 1),
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(63),
        )
        .unwrap();
        assert!(probe.permitted);
        assert_eq!(probe.breaker.state, SemanticFoldBreakerState::HalfOpen);
        let reset = apply_semantic_breaker_observation(
            &policy,
            &probe.breaker,
            SemanticBreakerObservation::Success,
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
            SemanticBreakerObservation::PolicyDenied,
            SemanticBreakerObservation::DuplicateCandidate,
            SemanticBreakerObservation::NoMeasurableBenefit,
        ] {
            let next = apply_semantic_breaker_observation(
                &policy,
                &current,
                observation,
                OffsetDateTime::UNIX_EPOCH + Duration::seconds(1),
            )
            .unwrap();
            assert_eq!(next.consecutive_failures, 0);
        }
        assert!(plan_semantic_breaker_attempt(
            &policy,
            Some(current),
            record("secondary", 1),
            OffsetDateTime::UNIX_EPOCH + Duration::seconds(1)
        )
        .is_err());
    }
}
