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
