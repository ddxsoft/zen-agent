use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ReplayInvocationLoadContext, ReplayLoadChargeError, ReplayLoadSnapshot, ReplayLoadState,
    ReplayLoadTarget, RuntimeEventId, RuntimeEventRecord, SessionId, SourceSequenceRange,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayWindowLoadRequest {
    pub session_id: SessionId,
    pub resume_after: Option<i64>,
    pub metadata_page_limit: usize,
}

impl ReplayWindowLoadRequest {
    pub fn new(
        session_id: SessionId,
        resume_after: Option<i64>,
        metadata_page_limit: usize,
    ) -> Self {
        Self {
            session_id,
            resume_after,
            metadata_page_limit,
        }
    }

    pub fn validate(&self, invocation: &ReplayInvocationLoadContext) -> Result<()> {
        if self.metadata_page_limit == 0 {
            return Err(anyhow!("replay metadata page limit must be positive"));
        }
        if self.resume_after.is_some_and(|sequence| sequence < 1) {
            return Err(anyhow!("replay resume cursor must be positive"));
        }
        match invocation.snapshot().target() {
            ReplayLoadTarget::Empty if self.resume_after.is_some() => {
                return Err(anyhow!("empty replay target cannot have a resume cursor"));
            }
            ReplayLoadTarget::Empty => return Ok(()),
            ReplayLoadTarget::Through(target)
                if self.resume_after.is_some_and(|cursor| cursor >= target) =>
            {
                return Ok(());
            }
            ReplayLoadTarget::Through(_) => {}
        }
        if self.metadata_page_limit > invocation.ledger().remaining_events() {
            return Err(anyhow!(
                "replay metadata page exceeds remaining event budget"
            ));
        }
        if invocation.ledger().remaining_pages() == 0 {
            return Err(anyhow!("replay metadata page budget exhausted"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplaySequenceGap {
    pub expected_next: i64,
    pub observed_next: i64,
}

impl ReplaySequenceGap {
    pub fn new(expected_next: i64, observed_next: i64) -> Result<Self> {
        if expected_next < 1 || observed_next <= expected_next {
            return Err(anyhow!("invalid replay sequence gap"));
        }
        Ok(Self {
            expected_next,
            observed_next,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayLoadStopReason {
    ReplayLoadBudgetExhausted(ReplayLoadChargeError),
    OversizedReplayEvent {
        event_id: RuntimeEventId,
        payload_utf8_bytes: usize,
        estimated_units: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayWindowLoadOutput {
    pub durable_events: Vec<RuntimeEventRecord>,
    pub loaded_range: Option<SourceSequenceRange>,
    pub gap: Option<ReplaySequenceGap>,
    pub truncated: bool,
    pub stop_reason: Option<ReplayLoadStopReason>,
    pub state: ReplayLoadState,
    pub replay_high_water_violated: bool,
    pub has_blocking_protected_floor: bool,
    bounded_steady_state_eligible: bool,
}

impl ReplayWindowLoadOutput {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        durable_events: Vec<RuntimeEventRecord>,
        loaded_range: Option<SourceSequenceRange>,
        gap: Option<ReplaySequenceGap>,
        truncated: bool,
        stop_reason: Option<ReplayLoadStopReason>,
        state: ReplayLoadState,
        replay_high_water_violated: bool,
        has_blocking_protected_floor: bool,
        request: &ReplayWindowLoadRequest,
        snapshot: ReplayLoadSnapshot,
    ) -> Result<Self> {
        let bounded_steady_state_eligible = state == ReplayLoadState::CaughtUp
            && !replay_high_water_violated
            && !has_blocking_protected_floor;
        let output = Self {
            durable_events,
            loaded_range,
            gap,
            truncated,
            stop_reason,
            state,
            replay_high_water_violated,
            has_blocking_protected_floor,
            bounded_steady_state_eligible,
        };
        output.validate(request, snapshot)?;
        Ok(output)
    }

    pub fn bounded_steady_state_eligible(&self) -> bool {
        self.bounded_steady_state_eligible
    }

    pub fn validate(
        &self,
        request: &ReplayWindowLoadRequest,
        snapshot: ReplayLoadSnapshot,
    ) -> Result<()> {
        self.validate_event_coverage(request)?;

        match snapshot.target() {
            ReplayLoadTarget::Empty
                if !self.durable_events.is_empty() || self.loaded_range.is_some() =>
            {
                return Err(anyhow!("empty replay target loaded durable events"));
            }
            ReplayLoadTarget::Through(target)
                if self
                    .loaded_range
                    .is_some_and(|loaded_range| loaded_range.end > target) =>
            {
                return Err(anyhow!("replay load crossed the frozen target"));
            }
            _ => {}
        }

        if snapshot.target() == ReplayLoadTarget::Empty && self.state != ReplayLoadState::CaughtUp {
            return Err(anyhow!("empty replay target must be caught up"));
        }
        if self.gap.is_some() && self.state != ReplayLoadState::UnrepairableGap {
            return Err(anyhow!("replay sequence gap has an inconsistent state"));
        }
        if self.stop_reason.is_some() && self.state != ReplayLoadState::Deferred {
            return Err(anyhow!("replay stop reason has an inconsistent state"));
        }
        if let Some(ReplayLoadStopReason::OversizedReplayEvent {
            payload_utf8_bytes,
            estimated_units,
            ..
        }) = self.stop_reason.as_ref()
        {
            let budget = snapshot.budget();
            if *payload_utf8_bytes <= budget.max_payload_bytes()
                && *estimated_units <= budget.max_estimated_units()
            {
                return Err(anyhow!(
                    "oversized replay event does not exceed a per-invocation limit"
                ));
            }
        }

        match self.state {
            ReplayLoadState::CaughtUp => {
                if self.truncated || self.gap.is_some() || self.stop_reason.is_some() {
                    return Err(anyhow!(
                        "caught-up replay output cannot be truncated or stopped"
                    ));
                }
                match snapshot.target() {
                    ReplayLoadTarget::Empty => {
                        debug_assert!(self.durable_events.is_empty());
                        debug_assert!(self.loaded_range.is_none());
                    }
                    ReplayLoadTarget::Through(target) => {
                        let cursor_already_covered =
                            request.resume_after.is_some_and(|cursor| cursor >= target);
                        let loaded_to_target = self
                            .loaded_range
                            .is_some_and(|loaded_range| loaded_range.end == target);
                        if !cursor_already_covered && !loaded_to_target {
                            return Err(anyhow!(
                                "caught-up replay output did not reach frozen target"
                            ));
                        }
                    }
                }
            }
            ReplayLoadState::Deferred => {
                if !self.truncated || self.stop_reason.is_none() || self.gap.is_some() {
                    return Err(anyhow!(
                        "deferred replay output requires a typed stop reason"
                    ));
                }
            }
            ReplayLoadState::UnrepairableGap => {
                if self.gap.is_none() || self.stop_reason.is_some() {
                    return Err(anyhow!(
                        "unrepairable replay output requires a sequence gap"
                    ));
                }
            }
            ReplayLoadState::BlockedByProtectedFloor => {
                if !self.has_blocking_protected_floor {
                    return Err(anyhow!(
                        "protected-floor state requires protected floor evidence"
                    ));
                }
            }
            ReplayLoadState::Quarantined => {}
        }

        let expected_eligible = self.state == ReplayLoadState::CaughtUp
            && !self.replay_high_water_violated
            && !self.has_blocking_protected_floor;
        if self.bounded_steady_state_eligible != expected_eligible {
            return Err(anyhow!("replay steady-state eligibility is inconsistent"));
        }
        Ok(())
    }

    fn validate_event_coverage(&self, request: &ReplayWindowLoadRequest) -> Result<()> {
        if self.durable_events.is_empty() {
            if self.loaded_range.is_some() {
                return Err(anyhow!("empty replay events cannot declare a loaded range"));
            }
            return Ok(());
        }

        let range = self
            .loaded_range
            .ok_or_else(|| anyhow!("loaded replay events require a source range"))?;
        range.validate()?;
        let first = self.durable_events.first().expect("events are not empty");
        let last = self.durable_events.last().expect("events are not empty");
        if first.sequence_no != range.start || last.sequence_no != range.end {
            return Err(anyhow!("replay event coverage does not match loaded range"));
        }
        let expected_start = match request.resume_after {
            Some(cursor) => Some(
                cursor
                    .checked_add(1)
                    .ok_or_else(|| anyhow!("replay resume cursor overflow"))?,
            ),
            None => None,
        };
        if expected_start.is_some_and(|expected| expected != range.start) {
            return Err(anyhow!("replay loaded range does not follow resume cursor"));
        }
        for (index, event) in self.durable_events.iter().enumerate() {
            if event.session_id != request.session_id {
                return Err(anyhow!("replay event belongs to another session"));
            }
            let offset = i64::try_from(index)?;
            let expected = range
                .start
                .checked_add(offset)
                .ok_or_else(|| anyhow!("replay sequence arithmetic overflow"))?;
            if event.sequence_no != expected {
                return Err(anyhow!("replay events are not contiguous"));
            }
        }
        Ok(())
    }
}

#[async_trait]
pub trait ReplayWindowLoader: Send + Sync {
    async fn load_window(
        &self,
        invocation: &mut ReplayInvocationLoadContext,
        request: ReplayWindowLoadRequest,
    ) -> Result<ReplayWindowLoadOutput>;
}
