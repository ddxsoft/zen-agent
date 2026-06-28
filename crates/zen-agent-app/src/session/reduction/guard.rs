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
