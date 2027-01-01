use std::collections::BTreeMap;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FrontierBaseIdentity,
    FrontierCatchUpProgress, FrontierFactSeed, FrontierMaterializationIdentity,
    FrontierMessageSelection, FrontierPlanDecision, FrontierPlanningPolicy, FrontierProductError,
    FrontierProjectionInput, FrontierRuntimeMode, FrontierStoreAttemptId,
    FrontierStoreFailureEvidence, ModelMessage, ProjectionRepairEvidenceRecord, ReplayFrame,
    ReplayInvocationLoadContext, ReplayLoadBudget, ReplayLoadSnapshot, ReplayLoadState,
    ReplayLoadTarget, SessionContextProjectionId, SessionContextProjectionRecord,
    SourceSequenceRange,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, ProjectionRepairCommand, ProjectionRepairOutcome,
    ProjectionRepairRejectionReason, SessionProjectionRowToken, SessionRuntimeEventSummary,
};

use super::{
    frontier::{materialize_frontier_candidate, plan_frontier, FrontierPlanInput},
    frontier_commit::{
        commit_frontier_with_recompute, FrontierCommitAttempt, FrontierCommitCoordinatorDecision,
        FrontierCommitCoordinatorInput, FrontierConflictRecomputeStep,
    },
    replay_loader_contract::{ReplayWindowLoadOutput, ReplayWindowLoadRequest, ReplayWindowLoader},
    replay_projection::ReplayProjectionDecodeStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedFrontierCandidate {
    pub attempt: FrontierCommitAttempt,
    pub messages: Vec<ModelMessage>,
    pub durable_range: SourceSequenceRange,
    pub protected_digest: String,
}

#[derive(Debug, Default)]
pub struct FrontierCandidateRegistry {
    candidates: BTreeMap<String, ValidatedFrontierCandidate>,
}

#[derive(Debug, Clone)]
pub struct FrontierOwnedPlanInput {
    pub base: FrontierBaseIdentity,
    pub projection: FrontierProjectionInput,
    pub frames: Vec<ReplayFrame>,
    pub messages: Vec<ModelMessage>,
    pub fact_seeds: Vec<FrontierFactSeed>,
    pub before_request: ChatCompletionRequest,
    pub envelope: ContextBudgetEnvelope,
    pub context_policy: ContextBudgetPolicy,
    pub frontier_policy: FrontierPlanningPolicy,
}

impl FrontierOwnedPlanInput {
    pub fn borrowed(&self) -> FrontierPlanInput<'_> {
        FrontierPlanInput {
            base: self.base.clone(),
            projection: self.projection.clone(),
            frames: &self.frames,
            messages: &self.messages,
            fact_seeds: &self.fact_seeds,
            before_request: &self.before_request,
            envelope: &self.envelope,
            context_policy: &self.context_policy,
            frontier_policy: self.frontier_policy,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FrontierAttemptIdentity {
    pub materialization: FrontierMaterializationIdentity,
    pub store_attempt_id: FrontierStoreAttemptId,
}

#[async_trait]
pub trait FrontierRecomputePlanSource: Send {
    async fn build_recompute_plan(
        &mut self,
        winner: Option<&SessionProjectionRowToken>,
        replay: &ReplayWindowLoadOutput,
    ) -> Result<Option<FrontierOwnedPlanInput>>;
}

pub struct BoundedFrontierRecomputeStep<'a> {
    pub frozen: &'a PreparedFrontierInvocation,
    pub loader: &'a dyn ReplayWindowLoader,
    pub source: &'a mut dyn FrontierRecomputePlanSource,
    pub identities: &'a [FrontierAttemptIdentity],
    pub candidates: &'a mut FrontierCandidateRegistry,
    pub protected_messages: &'a [ModelMessage],
    pub metadata_page_limit: usize,
}

#[async_trait]
impl FrontierConflictRecomputeStep for BoundedFrontierRecomputeStep<'_> {
    async fn reload_and_recompute(
        &mut self,
        current: Option<SessionProjectionRowToken>,
        load_context: &mut ReplayInvocationLoadContext,
        recompute_ordinal: u8,
    ) -> Result<Option<FrontierCommitAttempt>> {
        let target = match self.frozen.snapshot.target() {
            ReplayLoadTarget::Empty => return Ok(None),
            ReplayLoadTarget::Through(target) => target,
        };
        if current
            .as_ref()
            .is_some_and(|winner| winner.through_sequence_no >= target)
        {
            return Ok(None);
        }
        let request = ReplayWindowLoadRequest::new(
            self.frozen.session_id.clone(),
            current.as_ref().map(|winner| winner.through_sequence_no),
            self.metadata_page_limit,
        );
        let replay = self.loader.load_window(load_context, request).await?;
        if replay.state != ReplayLoadState::CaughtUp {
            return Ok(None);
        }
        let Some(plan) = self
            .source
            .build_recompute_plan(current.as_ref(), &replay)
            .await?
        else {
            return Ok(None);
        };
        let identity = self
            .identities
            .get(usize::from(recompute_ordinal))
            .ok_or_else(|| anyhow!("frontier recompute identity is missing"))?
            .clone();
        let Some((draft, materialized)) =
            materialize_planned_frontier(plan.borrowed(), identity.materialization.clone())?
        else {
            return Ok(None);
        };
        let expected = match current {
            Some(winner) => ExpectedFrontier::from(winner),
            None => {
                let (session_id, workspace_id) = draft.base.session_workspace();
                ExpectedFrontier::Absent {
                    session_id: session_id.clone(),
                    workspace_id: workspace_id.to_owned(),
                }
            }
        };
        let attempt = FrontierCommitAttempt {
            command: zen_agent_ports::FrontierCommitCommand {
                expected,
                candidate_projection: materialized.projection,
                candidate_checkpoint: materialized.checkpoint,
            },
            attempt_id: identity.store_attempt_id,
            observed_at: identity.materialization.observed_at,
        };
        self.candidates.register(
            ValidatedFrontierCandidate {
                attempt: attempt.clone(),
                messages: draft.candidate_messages,
                durable_range: draft.checkpoint_delta.source_range,
                protected_digest: "planner_validated_protected_content_v1".to_owned(),
            },
            self.protected_messages,
        )?;
        Ok(Some(attempt))
    }
}

impl FrontierCandidateRegistry {
    pub fn register(
        &mut self,
        candidate: ValidatedFrontierCandidate,
        protected_messages: &[ModelMessage],
    ) -> Result<()> {
        candidate.durable_range.validate()?;
        if candidate.protected_digest.trim().is_empty() {
            return Err(anyhow!("frontier protected digest must not be blank"));
        }
        let mut remaining = candidate.messages.iter();
        if protected_messages
            .iter()
            .any(|protected| !remaining.by_ref().any(|message| message == protected))
        {
            return Err(anyhow!("frontier candidate dropped protected messages"));
        }
        let projection_id = candidate
            .attempt
            .command
            .candidate_projection
            .projection_id
            .0
            .to_string();
        if self.candidates.contains_key(&projection_id) {
            return Err(anyhow!("duplicate frontier candidate projection id"));
        }
        self.candidates.insert(projection_id, candidate);
        Ok(())
    }

    fn get(
        &self,
        projection_id: &SessionContextProjectionId,
    ) -> Option<&ValidatedFrontierCandidate> {
        self.candidates.get(&projection_id.0.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EphemeralFrontierValidation {
    pub messages: Vec<ModelMessage>,
    pub independently_validated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedFrontierMessages {
    pub messages: Vec<ModelMessage>,
    pub selection: FrontierMessageSelection,
    pub persisted_projection_id: Option<SessionContextProjectionId>,
    pub candidate_projection_id: Option<SessionContextProjectionId>,
}

pub fn select_frontier_messages(
    decision: &FrontierCommitCoordinatorDecision,
    candidates: &FrontierCandidateRegistry,
    pre_frontier: &[ModelMessage],
    ephemeral: Option<&EphemeralFrontierValidation>,
) -> Result<SelectedFrontierMessages> {
    if let FrontierCommitCoordinatorDecision::Advanced {
        projection_id,
        evidence,
        ..
    } = decision
    {
        let candidate = candidates
            .get(projection_id)
            .ok_or_else(|| anyhow!("committed candidate is missing from invocation registry"))?;
        return Ok(SelectedFrontierMessages {
            messages: candidate.messages.clone(),
            selection: if evidence.recompute_count == 0 {
                FrontierMessageSelection::Committed
            } else {
                FrontierMessageSelection::RecomputedCommitted
            },
            persisted_projection_id: Some(projection_id.clone()),
            candidate_projection_id: Some(
                candidate
                    .attempt
                    .command
                    .candidate_projection
                    .projection_id
                    .clone(),
            ),
        });
    }
    if matches!(
        decision,
        FrontierCommitCoordinatorDecision::StoreCommitDegraded { .. }
    ) && ephemeral.is_some_and(|validation| validation.independently_validated)
    {
        return Ok(SelectedFrontierMessages {
            messages: ephemeral.expect("validated above").messages.clone(),
            selection: FrontierMessageSelection::Ephemeral,
            persisted_projection_id: None,
            candidate_projection_id: None,
        });
    }
    Ok(SelectedFrontierMessages {
        messages: pre_frontier.to_vec(),
        selection: FrontierMessageSelection::PreFrontier,
        persisted_projection_id: None,
        candidate_projection_id: None,
    })
}

#[derive(Debug, Clone)]
pub struct QuarantinedProjectionRepairInput {
    pub trusted_token: bool,
    pub sequence_gap: bool,
    pub token: SessionProjectionRowToken,
    pub rebuilt_projection: SessionContextProjectionRecord,
    pub repair_evidence: ProjectionRepairEvidenceRecord,
    pub failure_evidence: Option<FrontierStoreFailureEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantinedProjectionRepairResult {
    Repaired {
        projection_id: SessionContextProjectionId,
        through_sequence_no: i64,
    },
    Conflict {
        current: Option<SessionProjectionRowToken>,
    },
    Rejected(ProjectionRepairRejectionReason),
    AdvanceRequired,
    Deferred,
    IntegrityError,
    StoreDegraded,
}

pub async fn repair_quarantined_projection(
    store: &dyn ContextProjectionStorePort,
    input: QuarantinedProjectionRepairInput,
) -> Result<QuarantinedProjectionRepairResult> {
    if !input.trusted_token || input.sequence_gap {
        return Ok(QuarantinedProjectionRepairResult::IntegrityError);
    }
    let rebuilt_frontier = input.rebuilt_projection.through_sequence_no;
    if rebuilt_frontier > input.token.through_sequence_no {
        return Ok(QuarantinedProjectionRepairResult::AdvanceRequired);
    }
    if rebuilt_frontier < input.token.through_sequence_no {
        return Ok(QuarantinedProjectionRepairResult::Deferred);
    }
    let identity_matches = input.rebuilt_projection.session_id == input.token.session_id
        && input.rebuilt_projection.workspace_id == input.token.workspace_id
        && input.rebuilt_projection.projection_id == input.token.projection_id
        && input.rebuilt_projection.source_last_sequence_no == input.token.through_sequence_no
        && input.repair_evidence.session_id == input.token.session_id
        && input.repair_evidence.workspace_id == input.token.workspace_id
        && input.repair_evidence.projection_id == input.token.projection_id
        && input.repair_evidence.through_sequence_no == input.token.through_sequence_no;
    if !identity_matches
        || input.rebuilt_projection.validate().is_err()
        || input.repair_evidence.validate().is_err()
    {
        return Ok(QuarantinedProjectionRepairResult::IntegrityError);
    }
    let command = ProjectionRepairCommand {
        expected: ExpectedFrontier::from(input.token),
        repaired_projection: input.rebuilt_projection,
        repair_evidence: input.repair_evidence,
    };
    match store.compare_and_repair_session_projection(command).await {
        Ok(ProjectionRepairOutcome::Repaired {
            projection_id,
            through_sequence_no,
            ..
        }) => Ok(QuarantinedProjectionRepairResult::Repaired {
            projection_id,
            through_sequence_no,
        }),
        Ok(ProjectionRepairOutcome::Conflict { current }) => {
            Ok(QuarantinedProjectionRepairResult::Conflict { current })
        }
        Ok(ProjectionRepairOutcome::Rejected { reason }) => {
            Ok(QuarantinedProjectionRepairResult::Rejected(reason))
        }
        Err(_) => {
            if let Some(evidence) = input.failure_evidence {
                let _ = store.insert_frontier_store_failure(evidence).await;
            }
            Ok(QuarantinedProjectionRepairResult::StoreDegraded)
        }
    }
}

pub fn materialize_planned_frontier(
    input: FrontierPlanInput<'_>,
    identity: FrontierMaterializationIdentity,
) -> Result<
    Option<(
        zen_agent_domain::FrontierCandidateDraft,
        super::frontier::MaterializedFrontierCandidate,
    )>,
> {
    match plan_frontier(input)? {
        FrontierPlanDecision::Candidate(draft) => {
            let materialized = materialize_frontier_candidate(draft.clone(), identity)?;
            Ok(Some((draft, materialized)))
        }
        FrontierPlanDecision::Skipped { .. } | FrontierPlanDecision::Terminal { .. } => Ok(None),
    }
}

pub async fn run_bounded_frontier(
    store: &dyn ContextProjectionStorePort,
    load_context: &mut ReplayInvocationLoadContext,
    recompute_step: &mut dyn FrontierConflictRecomputeStep,
    breaker_policy: &zen_agent_domain::FrontierStoreBreakerPolicy,
    breaker_enabled: bool,
    initial_attempt: FrontierCommitAttempt,
) -> Result<FrontierCommitCoordinatorDecision> {
    commit_frontier_with_recompute(FrontierCommitCoordinatorInput {
        store,
        load_context,
        recompute_step,
        breaker_policy,
        breaker_enabled,
        initial_attempt,
    })
    .await
}

/// The single product write barrier for frontier rollout. Legacy and shadow may
/// plan and validate candidates, but only bounded mode can cross into the M4
/// compare-and-advance coordinator.
pub async fn run_mode_aware_frontier(
    mode: FrontierRuntimeMode,
    store: &dyn ContextProjectionStorePort,
    load_context: &mut ReplayInvocationLoadContext,
    recompute_step: &mut dyn FrontierConflictRecomputeStep,
    breaker_policy: &zen_agent_domain::FrontierStoreBreakerPolicy,
    breaker_enabled: bool,
    initial_attempt: FrontierCommitAttempt,
) -> Result<Option<FrontierCommitCoordinatorDecision>> {
    if mode != FrontierRuntimeMode::Bounded {
        return Ok(None);
    }
    run_bounded_frontier(
        store,
        load_context,
        recompute_step,
        breaker_policy,
        breaker_enabled,
        initial_attempt,
    )
    .await
    .map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedFrontierInvocation {
    pub mode: FrontierRuntimeMode,
    pub session_id: zen_agent_domain::SessionId,
    pub snapshot: ReplayLoadSnapshot,
    pub projection: ReplayProjectionDecodeStatus,
}

impl PreparedFrontierInvocation {
    pub(crate) fn high_water(&self) -> i64 {
        match self.snapshot.target() {
            ReplayLoadTarget::Empty => 0,
            ReplayLoadTarget::Through(end) => end,
        }
    }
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
