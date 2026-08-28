use anyhow::{anyhow, Result};
use zen_agent_domain::{
    FrontierCatchUpProgress, FrontierProductError, FrontierRuntimeMode,
    ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadSnapshot, ReplayLoadState,
    ReplayLoadTarget,
};
use zen_agent_ports::SessionRuntimeEventSummary;

use super::{
    replay_loader_contract::{ReplayWindowLoadOutput, ReplayWindowLoadRequest, ReplayWindowLoader},
    replay_projection::ReplayProjectionDecodeStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedFrontierInvocation {
    pub mode: FrontierRuntimeMode,
    pub session_id: zen_agent_domain::SessionId,
    pub snapshot: ReplayLoadSnapshot,
    pub projection: ReplayProjectionDecodeStatus,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PreparedBoundedReplay {
    pub invocation: ReplayInvocationLoadContext,
    pub request: ReplayWindowLoadRequest,
    pub output: ReplayWindowLoadOutput,
    pub progress: FrontierCatchUpProgress,
}

pub fn freeze_frontier_invocation(
    mode: FrontierRuntimeMode,
    session_id: zen_agent_domain::SessionId,
    summary: SessionRuntimeEventSummary,
    projection: ReplayProjectionDecodeStatus,
    budget: ReplayLoadBudget,
) -> Result<PreparedFrontierInvocation> {
    if (summary.event_count == 0) != summary.last_sequence_no.is_none() {
        return Err(anyhow!("runtime event summary count and target disagree"));
    }
    let initial_base_frontier =
        projection_token(&projection).map(|token| token.through_sequence_no);
    if projection_token(&projection).is_some_and(|token| token.session_id != session_id) {
        return Err(anyhow!("projection token belongs to another session"));
    }
    let target = match summary.last_sequence_no {
        Some(target) => ReplayLoadTarget::Through(target),
        None => ReplayLoadTarget::Empty,
    };
    let snapshot = ReplayLoadSnapshot::new(initial_base_frontier, target, budget)?;
    Ok(PreparedFrontierInvocation {
        mode,
        session_id,
        snapshot,
        projection,
    })
}

pub async fn load_frontier_catch_up(
    prepared: &PreparedFrontierInvocation,
    loader: &dyn ReplayWindowLoader,
    metadata_page_limit: usize,
    replay_high_water_violated: bool,
    has_blocking_protected_floor: bool,
) -> Result<PreparedBoundedReplay> {
    let resume_after = match &prepared.projection {
        ReplayProjectionDecodeStatus::Absent | ReplayProjectionDecodeStatus::Quarantined { .. } => {
            None
        }
        ReplayProjectionDecodeStatus::Decoded { token, .. } => Some(token.through_sequence_no),
    };
    let request = ReplayWindowLoadRequest::new(
        prepared.session_id.clone(),
        resume_after,
        metadata_page_limit,
    );
    let mut invocation = ReplayInvocationLoadContext::new(prepared.snapshot);
    let output = loader.load_window(&mut invocation, request.clone()).await?;
    let state = if output.state == ReplayLoadState::UnrepairableGap {
        ReplayLoadState::UnrepairableGap
    } else if output.state == ReplayLoadState::Deferred {
        ReplayLoadState::Deferred
    } else if matches!(
        prepared.projection,
        ReplayProjectionDecodeStatus::Quarantined { .. }
    ) {
        ReplayLoadState::Quarantined
    } else if replay_high_water_violated && has_blocking_protected_floor {
        ReplayLoadState::BlockedByProtectedFloor
    } else {
        ReplayLoadState::CaughtUp
    };
    let progress = FrontierCatchUpProgress {
        initial_base_frontier: prepared.snapshot.initial_base_frontier(),
        target: prepared.snapshot.target(),
        covered_range: output.loaded_range,
        batch_count: u16::from(!output.durable_events.is_empty()),
        state,
        replay_high_water_violated,
        has_blocking_protected_floor,
        bounded_steady_state_eligible: state == ReplayLoadState::CaughtUp
            && !replay_high_water_violated
            && !has_blocking_protected_floor,
    };
    progress.validate()?;
    Ok(PreparedBoundedReplay {
        invocation,
        request,
        output,
        progress,
    })
}

pub fn product_error_for_noneligible(
    mode: FrontierRuntimeMode,
    state: ReplayLoadState,
    irreducible_over_limit: bool,
) -> Option<FrontierProductError> {
    if mode != FrontierRuntimeMode::Bounded {
        return None;
    }
    if irreducible_over_limit {
        return Some(FrontierProductError::ContextExhausted);
    }
    match state {
        ReplayLoadState::Deferred => Some(FrontierProductError::ReplayCatchUpRequired),
        ReplayLoadState::Quarantined | ReplayLoadState::UnrepairableGap => {
            Some(FrontierProductError::ReplayIntegrityError)
        }
        ReplayLoadState::BlockedByProtectedFloor => {
            Some(FrontierProductError::ReplayProtectedFloorBlocked)
        }
        ReplayLoadState::CaughtUp => None,
    }
}

fn projection_token(
    projection: &ReplayProjectionDecodeStatus,
) -> Option<&zen_agent_ports::SessionProjectionRowToken> {
    match projection {
        ReplayProjectionDecodeStatus::Absent => None,
        ReplayProjectionDecodeStatus::Decoded { token, .. }
        | ReplayProjectionDecodeStatus::Quarantined { token, .. } => Some(token),
    }
}
