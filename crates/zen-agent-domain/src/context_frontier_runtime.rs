use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

use crate::{ReplayLoadState, ReplayLoadTarget, SourceSequenceRange};

pub const BOUNDED_FRONTIER_EVIDENCE_SCHEMA_REVISION: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrontierRuntimeMode {
    Legacy,
    Shadow,
    Bounded,
}

impl FrontierRuntimeMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Shadow => "shadow",
            Self::Bounded => "bounded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierRuntimePolicy {
    pub configured_mode: FrontierRuntimeMode,
    pub kill_switch: bool,
}

impl FrontierRuntimePolicy {
    pub const fn new(configured_mode: FrontierRuntimeMode, kill_switch: bool) -> Self {
        Self {
            configured_mode,
            kill_switch,
        }
    }

    pub const fn effective_mode(self) -> FrontierRuntimeMode {
        if self.kill_switch {
            FrontierRuntimeMode::Legacy
        } else {
            self.configured_mode
        }
    }

    pub const fn mandatory_final_guard_enabled(self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrontierMessageSelection {
    Legacy,
    Committed,
    RecomputedCommitted,
    Ephemeral,
    PreFrontier,
}

impl FrontierMessageSelection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Committed => "committed",
            Self::RecomputedCommitted => "recomputed_committed",
            Self::Ephemeral => "ephemeral",
            Self::PreFrontier => "pre_frontier",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrontierProductError {
    ReplayCatchUpRequired,
    ReplayIntegrityError,
    ReplayProtectedFloorBlocked,
    ContextExhausted,
}

impl FrontierProductError {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReplayCatchUpRequired => "replay_catch_up_required",
            Self::ReplayIntegrityError => "replay_integrity_error",
            Self::ReplayProtectedFloorBlocked => "replay_protected_floor_blocked",
            Self::ContextExhausted => "context_exhausted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierCatchUpProgress {
    pub initial_base_frontier: Option<i64>,
    pub target: ReplayLoadTarget,
    pub covered_range: Option<SourceSequenceRange>,
    pub batch_count: u16,
    pub state: ReplayLoadState,
    pub replay_high_water_violated: bool,
    pub has_blocking_protected_floor: bool,
    pub bounded_steady_state_eligible: bool,
}

impl FrontierCatchUpProgress {
    pub fn caught_up(
        initial_base_frontier: Option<i64>,
        target: ReplayLoadTarget,
        covered_range: Option<SourceSequenceRange>,
        batch_count: u16,
        replay_high_water_violated: bool,
        has_blocking_protected_floor: bool,
    ) -> Result<Self> {
        let state = if replay_high_water_violated && has_blocking_protected_floor {
            ReplayLoadState::BlockedByProtectedFloor
        } else {
            ReplayLoadState::CaughtUp
        };
        let progress = Self {
            initial_base_frontier,
            target,
            covered_range,
            batch_count,
            state,
            replay_high_water_violated,
            has_blocking_protected_floor,
            bounded_steady_state_eligible: state == ReplayLoadState::CaughtUp
                && !replay_high_water_violated
                && !has_blocking_protected_floor,
        };
        progress.validate()?;
        Ok(progress)
    }

    pub fn validate(&self) -> Result<()> {
        if self
            .initial_base_frontier
            .is_some_and(|frontier| frontier < 1)
        {
            return Err(anyhow!("frontier progress base must be positive"));
        }
        if let Some(range) = self.covered_range {
            range.validate()?;
        }
        match self.target {
            ReplayLoadTarget::Empty => {
                if self.initial_base_frontier.is_some() || self.covered_range.is_some() {
                    return Err(anyhow!("empty frontier progress cannot declare coverage"));
                }
            }
            ReplayLoadTarget::Through(target) => {
                if target < 1 {
                    return Err(anyhow!("frontier progress target must be positive"));
                }
                if self
                    .initial_base_frontier
                    .is_some_and(|frontier| frontier > target)
                {
                    return Err(anyhow!("frontier progress base exceeds target"));
                }
                if self.covered_range.is_some_and(|range| range.end > target) {
                    return Err(anyhow!("frontier progress coverage exceeds target"));
                }
                if self.state == ReplayLoadState::CaughtUp {
                    let base_already_covers_target = self
                        .initial_base_frontier
                        .is_some_and(|frontier| frontier >= target);
                    let loaded_through_target =
                        self.covered_range.is_some_and(|range| range.end == target);
                    if !base_already_covers_target && !loaded_through_target {
                        return Err(anyhow!("caught-up frontier progress did not reach target"));
                    }
                }
            }
        }
        if self.state == ReplayLoadState::BlockedByProtectedFloor
            && (!self.has_blocking_protected_floor || !self.replay_high_water_violated)
        {
            return Err(anyhow!(
                "blocked frontier progress requires floor and high-water evidence"
            ));
        }
        let expected_eligible = self.state == ReplayLoadState::CaughtUp
            && !self.replay_high_water_violated
            && !self.has_blocking_protected_floor;
        if self.bounded_steady_state_eligible != expected_eligible {
            return Err(anyhow!("frontier progress eligibility is inconsistent"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundedFrontierEvidence {
    pub schema_revision: u16,
    pub mode: FrontierRuntimeMode,
    pub selection: FrontierMessageSelection,
    pub progress: FrontierCatchUpProgress,
    pub final_observed_frontier: Option<i64>,
    pub consumed_events: usize,
    pub consumed_pages: usize,
    pub consumed_payload_bytes: usize,
    pub consumed_estimated_units: u32,
    pub cas_attempt_count: u8,
    pub recompute_count: u8,
    pub protected_message_count: usize,
    pub active_chain_estimated_units: u32,
    pub final_guard_observed: bool,
    pub provider_call_allowed: Option<bool>,
}

impl BoundedFrontierEvidence {
    pub fn validate(&self) -> Result<()> {
        if self.schema_revision != BOUNDED_FRONTIER_EVIDENCE_SCHEMA_REVISION {
            return Err(anyhow!("unsupported bounded frontier evidence revision"));
        }
        self.progress.validate()?;
        if self
            .final_observed_frontier
            .is_some_and(|frontier| frontier < 1)
        {
            return Err(anyhow!("final observed frontier must be positive"));
        }
        if self.cas_attempt_count > 3
            || self.recompute_count > 2
            || self.recompute_count > self.cas_attempt_count
        {
            return Err(anyhow!("frontier attempt evidence exceeds bounds"));
        }
        match self.selection {
            FrontierMessageSelection::Committed
                if self.cas_attempt_count == 0 || self.final_observed_frontier.is_none() =>
            {
                return Err(anyhow!("committed selection requires committed evidence"));
            }
            FrontierMessageSelection::RecomputedCommitted
                if self.recompute_count == 0 || self.final_observed_frontier.is_none() =>
            {
                return Err(anyhow!(
                    "recomputed selection requires recompute and committed evidence"
                ));
            }
            _ => {}
        }
        if !self.final_guard_observed && self.provider_call_allowed.is_some() {
            return Err(anyhow!(
                "provider decision cannot precede mandatory final guard"
            ));
        }
        Ok(())
    }
}
