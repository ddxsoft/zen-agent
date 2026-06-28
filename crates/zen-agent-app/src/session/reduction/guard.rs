use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    ContextGuardState, ContextReductionPolicy, LlmCompactionBreakerReason,
    LlmCompactionBreakerRecord, LlmCompactionBreakerState, SessionId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextGuardBridgeOutcome {
    pub compaction_disabled: bool,
    pub consecutive_compaction_failures: u8,
    pub last_utilization_pct: Option<u8>,
    pub last_failure_reason: Option<String>,
    pub breaker_state: String,
    pub breaker_reason: Option<String>,
}

pub fn bridge_guard_state_to_llm_breaker(
    state: &ContextGuardState,
    now: OffsetDateTime,
) -> Result<LlmCompactionBreakerRecord> {
    let mut breaker = LlmCompactionBreakerRecord::new(state.session_id.clone(), true, now);
    breaker.consecutive_failures = u32::from(state.consecutive_compaction_failures);
    breaker.updated_at = state.updated_at;
    if state.compaction_disabled {
        breaker.state = LlmCompactionBreakerState::Open;
        breaker.reason = Some(LlmCompactionBreakerReason::ConsecutiveFailures);
        breaker.opened_at = Some(state.updated_at);
    }
    breaker.validate()?;
    Ok(breaker)
}

pub fn apply_context_guard_failures_for_test(
    session_id: SessionId,
    policy: ContextReductionPolicy,
    utilizations: impl IntoIterator<Item = u8>,
) -> Result<ContextGuardBridgeOutcome> {
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;
    let mut state = ContextGuardState::new(session_id, now);
    for utilization in utilizations {
        state =
            state.record_compaction_failure(&policy, utilization, "consecutive_failures", now);
    }
    let breaker = bridge_guard_state_to_llm_breaker(&state, now)?;
    Ok(ContextGuardBridgeOutcome {
        compaction_disabled: state.compaction_disabled,
        consecutive_compaction_failures: state.consecutive_compaction_failures,
        last_utilization_pct: state.last_utilization_pct,
        last_failure_reason: state.last_failure_reason,
        breaker_state: breaker.state.as_str().to_owned(),
        breaker_reason: breaker.reason.map(|reason| reason.as_str().to_owned()),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContextGuardDecision {
    pub outcome: zen_agent_domain::ReductionOutcome,
    pub compaction_disabled: bool,
    pub utilization_pct: u8,
    pub reason: String,
}

pub(crate) fn evaluate_context_guard(
    state: Option<&zen_agent_domain::ContextGuardState>,
    policy: &zen_agent_domain::ContextReductionPolicy,
    used_units: u32,
    max_units: u32,
) -> ContextGuardDecision {
    let utilization_pct = if max_units == 0 {
        0
    } else {
        ((used_units.saturating_mul(100)) / max_units).min(100) as u8
    };
    let compaction_disabled = state
        .map(|state| state.compaction_disabled)
        .unwrap_or(false);

    if compaction_disabled && utilization_pct >= policy.hard_limit_percent {
        return ContextGuardDecision {
            outcome: zen_agent_domain::ReductionOutcome::ContextExhausted {
                utilization_pct,
                reason: "compaction_disabled_hard_limit".to_owned(),
            },
            compaction_disabled,
            utilization_pct,
            reason: "compaction_disabled_hard_limit".to_owned(),
        };
    }

    ContextGuardDecision {
        outcome: zen_agent_domain::ReductionOutcome::NoOp,
        compaction_disabled,
        utilization_pct,
        reason: "guard_observed".to_owned(),
    }
}

pub(crate) fn apply_context_exhausted_trace(
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    utilization_pct: u8,
    reason: &str,
    invocation: zen_agent_domain::ReductionInvocation,
) {
    trace.reduction_outcome = zen_agent_domain::ReductionOutcome::ContextExhausted {
        utilization_pct,
        reason: reason.to_owned(),
    }
    .canonical_name()
    .to_owned();
    trace.reduction_stage = "guard".to_owned();
    trace.reduction_bytes_freed = 0;
    trace.reduction_invocation = invocation.canonical_name().to_owned();
    trace.recovery_note = format!(
        "guard_utilization_pct={utilization_pct} compaction_disabled=true reason={reason}"
    );
}
