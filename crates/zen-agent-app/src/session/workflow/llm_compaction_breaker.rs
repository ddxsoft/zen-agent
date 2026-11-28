use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    LlmCompactionAttemptRecord, LlmCompactionAttemptState, LlmCompactionBreakerPolicy,
    LlmCompactionBreakerReason, LlmCompactionBreakerRecord, LlmCompactionBreakerState,
    LlmCompactionPolicy, LlmCompactionValidationFailure, SessionId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmCompactionAttemptDisposition {
    SkipDisabled,
    SkipOpen,
    AttemptClosed,
    ProbeHalfOpen,
}

impl LlmCompactionAttemptDisposition {
    #[allow(dead_code)]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SkipDisabled => "skip_disabled",
            Self::SkipOpen => "skip_open",
            Self::AttemptClosed => "attempt_closed",
            Self::ProbeHalfOpen => "probe_half_open",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmCompactionAttemptPlan {
    pub disposition: LlmCompactionAttemptDisposition,
    pub breaker: LlmCompactionBreakerRecord,
    pub fallback_reason: Option<String>,
}

pub fn plan_llm_compaction_attempt(
    llm_policy: &LlmCompactionPolicy,
    breaker_policy: &LlmCompactionBreakerPolicy,
    current: Option<&LlmCompactionBreakerRecord>,
    session_id: SessionId,
    now: OffsetDateTime,
) -> Result<LlmCompactionAttemptPlan> {
    llm_policy.validate()?;
    breaker_policy.validate()?;
    if !llm_policy.enabled {
        return Ok(LlmCompactionAttemptPlan {
            disposition: LlmCompactionAttemptDisposition::SkipDisabled,
            breaker: LlmCompactionBreakerRecord::new(session_id, false, now),
            fallback_reason: Some("operator_disabled".to_owned()),
        });
    }

    let mut breaker = current
        .cloned()
        .unwrap_or_else(|| LlmCompactionBreakerRecord::new(session_id, true, now));
    match breaker.state {
        LlmCompactionBreakerState::Closed => Ok(LlmCompactionAttemptPlan {
            disposition: LlmCompactionAttemptDisposition::AttemptClosed,
            breaker,
            fallback_reason: None,
        }),
        LlmCompactionBreakerState::OperatorDisabled => {
            breaker.updated_at = now;
            Ok(LlmCompactionAttemptPlan {
                disposition: LlmCompactionAttemptDisposition::SkipDisabled,
                breaker,
                fallback_reason: Some("operator_disabled".to_owned()),
            })
        }
        LlmCompactionBreakerState::HalfOpen => Ok(LlmCompactionAttemptPlan {
            disposition: LlmCompactionAttemptDisposition::SkipOpen,
            breaker,
            fallback_reason: Some("half_open_probe_in_progress".to_owned()),
        }),
        LlmCompactionBreakerState::Open => {
            let cooldown = Duration::seconds(i64::try_from(breaker_policy.open_cooldown_seconds)?);
            let eligible = breaker
                .opened_at
                .is_some_and(|opened_at| now >= opened_at + cooldown);
            if !eligible {
                return Ok(LlmCompactionAttemptPlan {
                    disposition: LlmCompactionAttemptDisposition::SkipOpen,
                    breaker,
                    fallback_reason: Some("breaker_open".to_owned()),
                });
            }
            breaker.state = LlmCompactionBreakerState::HalfOpen;
            breaker.half_open_probe_started_at = Some(now);
            breaker.updated_at = now;
            Ok(LlmCompactionAttemptPlan {
                disposition: LlmCompactionAttemptDisposition::ProbeHalfOpen,
                breaker,
                fallback_reason: None,
            })
        }
    }
}

pub fn apply_llm_compaction_attempt(
    breaker_policy: &LlmCompactionBreakerPolicy,
    current: &LlmCompactionBreakerRecord,
    attempt: &LlmCompactionAttemptRecord,
    now: OffsetDateTime,
) -> Result<LlmCompactionBreakerRecord> {
    breaker_policy.validate()?;
    current.validate()?;
    attempt.validate()?;
    let mut next = current.clone();
    next.latest_attempt_id = Some(attempt.attempt_id.clone());
    next.updated_at = now;

    if attempt.result_state == LlmCompactionAttemptState::Succeeded {
        next.state = LlmCompactionBreakerState::Closed;
        next.reason = None;
        next.consecutive_failures = 0;
        next.opened_at = None;
        next.half_open_probe_started_at = None;
        return Ok(next);
    }

    let reason = attempt_reason(breaker_policy, attempt)
        .unwrap_or(LlmCompactionBreakerReason::ProviderUnavailable);
    let was_half_open = current.state == LlmCompactionBreakerState::HalfOpen;
    let transient = matches!(
        reason,
        LlmCompactionBreakerReason::ProviderTimeout
            | LlmCompactionBreakerReason::ProviderUnavailable
    );
    next.consecutive_failures = next.consecutive_failures.saturating_add(1);
    let threshold_reached = next.consecutive_failures >= breaker_policy.failure_threshold;
    if was_half_open || !transient || threshold_reached {
        next.state = LlmCompactionBreakerState::Open;
        next.reason = Some(if transient && threshold_reached && !was_half_open {
            LlmCompactionBreakerReason::ConsecutiveFailures
        } else {
            reason
        });
        next.opened_at = Some(now);
        next.half_open_probe_started_at = None;
    } else {
        next.state = LlmCompactionBreakerState::Closed;
        next.reason = Some(reason);
    }
    next.validate()?;
    Ok(next)
}

#[allow(dead_code)]
pub fn run_planned_llm_compaction_attempt<T>(
    plan: &LlmCompactionAttemptPlan,
    attempt: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    match plan.disposition {
        LlmCompactionAttemptDisposition::AttemptClosed
        | LlmCompactionAttemptDisposition::ProbeHalfOpen => attempt().map(Some),
        LlmCompactionAttemptDisposition::SkipDisabled
        | LlmCompactionAttemptDisposition::SkipOpen => Ok(None),
    }
}

fn attempt_reason(
    breaker_policy: &LlmCompactionBreakerPolicy,
    attempt: &LlmCompactionAttemptRecord,
) -> Option<LlmCompactionBreakerReason> {
    if breaker_policy
        .max_attempt_cost_micros
        .zip(attempt.cost_micros)
        .is_some_and(|(maximum, actual)| actual > maximum)
    {
        return Some(LlmCompactionBreakerReason::CostOverrun);
    }
    attempt.breaker_reason.or_else(|| {
        attempt.validation_failure.map(|failure| match failure {
            LlmCompactionValidationFailure::OutputOversize => {
                LlmCompactionBreakerReason::OutputOversize
            }
            LlmCompactionValidationFailure::EmptySummary
            | LlmCompactionValidationFailure::UnsafeSecretLikeOutput
            | LlmCompactionValidationFailure::ToolCallRequested => {
                LlmCompactionBreakerReason::UnsafeOutput
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use uuid::Uuid;
    use zen_agent_domain::{CompressionLayer, LlmCompactionMode};

    #[test]
    fn llm_compaction_breaker_skips_disabled_and_open_attempts() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let disabled = plan_llm_compaction_attempt(
            &LlmCompactionPolicy::default(),
            &LlmCompactionBreakerPolicy::default(),
            None,
            session_id.clone(),
            now,
        )?;
        assert_eq!(disabled.disposition.as_str(), "skip_disabled");
        assert_eq!(
            disabled.breaker.state,
            LlmCompactionBreakerState::OperatorDisabled
        );

        let mut enabled_policy = LlmCompactionPolicy::default();
        enabled_policy.enabled = true;
        enabled_policy.mode = LlmCompactionMode::LlmAssisted;
        let mut open = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
        open.state = LlmCompactionBreakerState::Open;
        open.reason = Some(LlmCompactionBreakerReason::ConsecutiveFailures);
        open.opened_at = Some(now);
        open.consecutive_failures = 3;
        let plan = plan_llm_compaction_attempt(
            &enabled_policy,
            &LlmCompactionBreakerPolicy::default(),
            Some(&open),
            session_id,
            now + Duration::seconds(30),
        )?;
        assert_eq!(plan.disposition.as_str(), "skip_open");
        let calls = AtomicUsize::new(0);
        let result = run_planned_llm_compaction_attempt(&plan, || {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, anyhow::Error>("unexpected")
        })?;
        assert_eq!(result, None);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn llm_compaction_breaker_opens_after_consecutive_transient_failures() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let policy = LlmCompactionBreakerPolicy {
            failure_threshold: 2,
            ..LlmCompactionBreakerPolicy::default()
        };
        let current = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
        let first = breaker_attempt(
            session_id.clone(),
            LlmCompactionAttemptState::FellBack,
            Some(LlmCompactionBreakerReason::ProviderTimeout),
        )?;
        let after_first = apply_llm_compaction_attempt(&policy, &current, &first, now)?;
        assert_eq!(after_first.state, LlmCompactionBreakerState::Closed);
        assert_eq!(after_first.consecutive_failures, 1);

        let second = breaker_attempt(
            session_id,
            LlmCompactionAttemptState::FellBack,
            Some(LlmCompactionBreakerReason::ProviderUnavailable),
        )?;
        let opened = apply_llm_compaction_attempt(
            &policy,
            &after_first,
            &second,
            now + Duration::seconds(1),
        )?;
        assert_eq!(opened.state, LlmCompactionBreakerState::Open);
        assert_eq!(
            opened.reason,
            Some(LlmCompactionBreakerReason::ConsecutiveFailures)
        );
        assert_eq!(opened.consecutive_failures, 2);
        Ok(())
    }

    #[test]
    fn llm_compaction_breaker_half_open_probe_closes_on_success_and_reopens_on_failure(
    ) -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let mut enabled_policy = LlmCompactionPolicy::default();
        enabled_policy.enabled = true;
        enabled_policy.mode = LlmCompactionMode::LlmAssisted;
        let breaker_policy = LlmCompactionBreakerPolicy::default();
        let mut open = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
        open.state = LlmCompactionBreakerState::Open;
        open.reason = Some(LlmCompactionBreakerReason::ProviderUnavailable);
        open.opened_at = Some(now);
        open.consecutive_failures = 3;

        let probe = plan_llm_compaction_attempt(
            &enabled_policy,
            &breaker_policy,
            Some(&open),
            session_id.clone(),
            now + Duration::seconds(61),
        )?;
        assert_eq!(probe.disposition.as_str(), "probe_half_open");
        assert_eq!(probe.breaker.state, LlmCompactionBreakerState::HalfOpen);

        let success = breaker_attempt(
            session_id.clone(),
            LlmCompactionAttemptState::Succeeded,
            None,
        )?;
        let closed = apply_llm_compaction_attempt(
            &breaker_policy,
            &probe.breaker,
            &success,
            now + Duration::seconds(62),
        )?;
        assert_eq!(closed.state, LlmCompactionBreakerState::Closed);
        assert_eq!(closed.consecutive_failures, 0);

        let failure = breaker_attempt(
            session_id,
            LlmCompactionAttemptState::FellBack,
            Some(LlmCompactionBreakerReason::ProviderTimeout),
        )?;
        let reopened = apply_llm_compaction_attempt(
            &breaker_policy,
            &probe.breaker,
            &failure,
            now + Duration::seconds(63),
        )?;
        assert_eq!(reopened.state, LlmCompactionBreakerState::Open);
        assert_eq!(
            reopened.reason,
            Some(LlmCompactionBreakerReason::ProviderTimeout)
        );
        Ok(())
    }

    #[test]
    fn llm_compaction_breaker_opens_immediately_for_unsafe_and_cost_failures() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let now = OffsetDateTime::now_utc();
        let current = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
        for reason in [
            LlmCompactionBreakerReason::ProviderAuthFailed,
            LlmCompactionBreakerReason::ProviderPromptTooLong,
            LlmCompactionBreakerReason::UnsafeOutput,
            LlmCompactionBreakerReason::OutputOversize,
            LlmCompactionBreakerReason::CostOverrun,
        ] {
            let attempt = breaker_attempt(
                session_id.clone(),
                LlmCompactionAttemptState::FellBack,
                Some(reason),
            )?;
            let opened = apply_llm_compaction_attempt(
                &LlmCompactionBreakerPolicy::default(),
                &current,
                &attempt,
                now,
            )?;
            assert_eq!(opened.state, LlmCompactionBreakerState::Open);
            assert_eq!(opened.reason, Some(reason));
        }
        Ok(())
    }

    fn breaker_attempt(
        session_id: SessionId,
        result_state: LlmCompactionAttemptState,
        breaker_reason: Option<LlmCompactionBreakerReason>,
    ) -> Result<LlmCompactionAttemptRecord> {
        LlmCompactionAttemptRecord::new(
            session_id,
            CompressionLayer::Microcompact,
            if result_state == LlmCompactionAttemptState::Succeeded {
                LlmCompactionMode::LlmAssisted
            } else {
                LlmCompactionMode::Fallback
            },
            Some("stub".to_owned()),
            Some("stub-model".to_owned()),
            1000,
            100,
            result_state,
            breaker_reason.map(|reason| reason.as_str().to_owned()),
            None,
            breaker_reason,
            None,
            None,
        )
    }
}
