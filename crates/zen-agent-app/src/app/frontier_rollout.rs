use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChatCompletionRequest, CompactionCheckpointId, FrontierBaseIdentity,
    FrontierMaterializationIdentity, FrontierMessageSelection, FrontierPlanningPolicy,
    FrontierProjectionInput, FrontierRuntimeMode, FrontierRuntimePolicySource,
    FrontierRuntimeResolutionInput, FrontierRuntimeResolutionReason, FrontierStoreAttemptId,
    MessageIndexSpan, ReplayFrame, ReplayFrameCoverage, ReplayFrameKind,
    ReplayInvocationLoadContext, ReplayProtection, ResolvedFrontierRuntimePolicy,
    SemanticFoldAttemptState, SemanticFoldRuntimeConfig, SessionContextProjectionId,
    SourceSequenceRange,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand, SemanticRendererPort,
    SessionProjectionRowToken, WorkspaceFrontierRuntimePolicyEnvelope,
    WorkspaceFrontierRuntimePolicyStorePort,
};

use crate::session::{
    cancellation::TurnExecutionContext,
    context_planning::{
        candidate::ContextPlanningSeed,
        preparation::{
            prepare_with_replans, LocalReplans, PreparedProviderAttempt,
            ProviderAttemptPreparationInput, ProviderAttemptReductionPort,
        },
    },
    workflow::{
        frontier::{fold_frontier_summary, project_semantic_fact_seeds, FrontierFoldInput},
        replay_projection::{decode_replay_projection, linked_frontier_checkpoint},
    },
};
use zen_agent_domain::{FrontierPlanDecision, ModelMessage, ModelMessageRole};

use super::composition::{RuntimeArchitecture, RuntimeOptions};
use crate::session::{
    context_planning::estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
    context_service::PromptContextSnapshot,
    workflow::{
        bounded_frontier::{
            run_mode_aware_frontier, select_frontier_messages, FrontierCandidateRegistry,
            ValidatedFrontierCandidate,
        },
        frontier::{
            materialize_frontier_candidate, plan_frontier_from_replay, FrontierPlanInput,
            SemanticFactProjectionError,
        },
        frontier_commit::{FrontierCommitAttempt, FrontierConflictRecomputeStep},
        replay::SessionPromptContext,
        replay_projection::{ReplayProjectionDecodeStatus, ReplayProjectionPayload},
        semantic_fold::{execute_semantic_fold_with_owner, SemanticAttemptRegistry},
        submit_prompt::PromptAssemblyTrace,
    },
};

#[derive(Clone)]
pub(crate) struct SemanticFoldRuntimeDependencies {
    pub token_owner: Option<zen_agent_domain::UserId>,
    pub config: SemanticFoldRuntimeConfig,
    pub renderer: Option<std::sync::Arc<dyn SemanticRendererPort>>,
    pub provider_cost_estimator: Option<crate::app::core_types::ProviderCostEstimator>,
}

pub(crate) async fn resolve_frontier_runtime_policy(
    options: &RuntimeOptions,
    store: &dyn WorkspaceFrontierRuntimePolicyStorePort,
    workspace_id: &str,
) -> anyhow::Result<ResolvedFrontierRuntimePolicy> {
    let envelope = match store
        .get_workspace_frontier_runtime_policy_override(workspace_id)
        .await
    {
        Ok(envelope) => envelope,
        Err(_) if options.frontier_kill_switch => {
            return zen_agent_domain::resolve_frontier_runtime_policy(
                FrontierRuntimeResolutionInput {
                    release_default: options.frontier_release_default,
                    workspace_override: None,
                    workspace_override_malformed: false,
                    workspace_override_unsupported: false,
                    kill_switch: true,
                },
            );
        }
        Err(_) => {
            let resolved = ResolvedFrontierRuntimePolicy {
                configured_mode: FrontierRuntimeMode::Legacy,
                effective_mode: FrontierRuntimeMode::Legacy,
                source: FrontierRuntimePolicySource::FailClosed,
                reason: FrontierRuntimeResolutionReason::PolicyStoreReadDegraded,
                mandatory_final_guard_enabled: true,
            };
            resolved.validate()?;
            return Ok(resolved);
        }
    };
    let (workspace_override, malformed, unsupported) = match envelope {
        Some(WorkspaceFrontierRuntimePolicyEnvelope::Decoded(record)) => {
            (Some(record.override_policy), false, false)
        }
        Some(WorkspaceFrontierRuntimePolicyEnvelope::Malformed { reason_code, .. }) => {
            let unsupported = reason_code == "unsupported_workspace_override";
            (None, !unsupported, unsupported)
        }
        None => (None, false, false),
    };
    zen_agent_domain::resolve_frontier_runtime_policy(FrontierRuntimeResolutionInput {
        release_default: options.frontier_release_default,
        workspace_override,
        workspace_override_malformed: malformed,
        workspace_override_unsupported: unsupported,
        kill_switch: options.frontier_kill_switch,
    })
}

pub(crate) struct FrontierGuard<'a> {
    pub input: ProviderAttemptPreparationInput<'a>,
    pub reduction: &'a dyn ProviderAttemptReductionPort,
    pub replans: &'a mut LocalReplans,
    pub turn: &'a TurnExecutionContext,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FrontierDispatch {
    pub messages: Vec<ModelMessage>,
    pub seed: ContextPlanningSeed,
}

pub(crate) struct ReadyFrontier {
    pub dispatch: FrontierDispatch,
    pub prepared: PreparedProviderAttempt,
}

impl FrontierGuard<'_> {
    pub async fn prepare(
        &mut self,
        pending: &PendingFrontier,
        proposal: &[ModelMessage],
    ) -> Result<Option<ReadyFrontier>> {
        let mut messages = self.input.legacy_messages.to_vec();
        let mut seed = self.input.seed.clone();
        pending.apply(proposal, &mut messages, &mut seed)?;
        let prepared = Box::pin(prepare_with_replans(
            ProviderAttemptPreparationInput {
                seed: &seed,
                legacy_messages: &messages,
                ..self.input
            },
            self.reduction,
            self.replans,
        ))
        .await?;
        if prepared.guard_decision.state != zen_agent_domain::FinalGuardState::Safe
            || !pending.preserves_tail(proposal, &prepared.request, &prepared.tool_name_projection)
        {
            return Ok(None);
        }
        Ok(Some(ReadyFrontier {
            dispatch: FrontierDispatch { messages, seed },
            prepared,
        }))
    }
}

struct ConflictRecompute<'a, 'b> {
    pending: &'a PendingFrontier,
    store: &'a dyn ContextProjectionStorePort,
    guard: &'a mut FrontierGuard<'b>,
    candidates: &'a mut FrontierCandidateRegistry,
    ready: Option<ReadyFrontier>,
    range: SourceSequenceRange,
    winner_only: bool,
    blocked: Option<anyhow::Error>,
}

#[async_trait]
impl FrontierConflictRecomputeStep for ConflictRecompute<'_, '_> {
    async fn reload_and_recompute(
        &mut self,
        current: Option<SessionProjectionRowToken>,
        _: &mut ReplayInvocationLoadContext,
        _: u8,
    ) -> Result<Option<FrontierCommitAttempt>> {
        self.ready = None;
        let Some(current) = current else {
            return Ok(None);
        };
        let (session, workspace) = self.pending.base.session_workspace();
        if current.session_id != *session
            || current.workspace_id != workspace
            || current.through_sequence_no < self.range.start
            || current.through_sequence_no > self.range.end
        {
            return Ok(None);
        }
        let Some(row) = self
            .store
            .get_latest_session_projection_row_envelope(session)
            .await?
            .filter(|r| r.token == current)
        else {
            return Ok(None);
        };
        let record = zen_agent_domain::SessionContextProjectionRecord::from(row.clone());
        let status = decode_replay_projection(Some(row))?;
        let ReplayProjectionDecodeStatus::Decoded {
            payload: ReplayProjectionPayload::DeterministicFrontierJson(ref winner),
            ..
        } = status
        else {
            return Ok(None);
        };
        let checkpoint = linked_frontier_checkpoint(self.store, &record).await?;
        // Only the already loaded, authorized interval may participate. A
        // competing writer must have preserved the same protected prefix.
        let prefix =
            SourceSequenceRange::new(self.pending.range.start, current.through_sequence_no)?;
        let expected = fold_frontier_summary(FrontierFoldInput {
            base_identity: self.pending.base.clone(),
            base: self.pending.projection.clone(),
            selected_range: prefix,
            selected_event_count: usize::try_from(prefix.end - prefix.start + 1)?,
            facts: project_semantic_fact_seeds(&self.pending.events, prefix)?,
            policy: FrontierPlanningPolicy::v0191_default(),
        });
        let Ok(expected) = expected else {
            return Ok(None);
        };
        if winner.source_first_sequence_no != expected.payload.source_first_sequence_no
            || winner.summary.protected_facts() != expected.payload.summary.protected_facts()
        {
            return Ok(None);
        }
        let mut proposed = self
            .pending
            .choices
            .last()
            .expect("deterministic choice")
            .proposed
            .clone();
        let mut next = None;
        if prefix.end == self.range.end {
            // Another writer covered the whole frozen target. Reuse its actual
            // bytes after the same guard; there is no remaining CAS to issue.
            proposed[1].content = format!(
                "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
                record.compressed_transcript
            );
            self.range.start = checkpoint.evidence.source_sequence_start;
        } else {
            let Some(choice) = self.pending.suffix_choice(&status)? else {
                return Ok(None);
            };
            proposed = choice.proposed;
            self.range.start = choice
                .attempt
                .command
                .candidate_checkpoint
                .evidence
                .source_sequence_start;
            next = Some(choice.attempt);
        }
        match Box::pin(self.guard.prepare(self.pending, &proposed)).await {
            Ok(Some(ready)) => self.ready = Some(ready),
            Ok(None) => return Ok(None),
            Err(error) => {
                self.blocked = Some(error);
                return Ok(None);
            }
        }
        if let Err(error) = self.guard.turn.checkpoint() {
            self.blocked = Some(error);
            return Ok(None);
        }
        self.winner_only = next.is_none();
        if let Some(attempt) = &next {
            self.candidates.register(
                ValidatedFrontierCandidate {
                    attempt: attempt.clone(),
                    messages: proposed,
                    durable_range: self.range,
                    protected_digest: "planner_validated_protected_content_v1".to_owned(),
                },
                &self.pending.protected,
            )?;
        }
        Ok(next)
    }
}

impl RuntimeArchitecture {
    pub(crate) async fn apply_submit_frontier_rollout(
        &self,
        snapshot: &mut PromptContextSnapshot,
        allow_auxiliary_model_calls: bool,
    ) -> Result<()> {
        let token_owner = if let Some(invocation) =
            snapshot.session_prompt_context.frontier_invocation.as_ref()
        {
            self.session_service()
                .get_record(&invocation.session_id)
                .await?
                .map(|s| s.owner_id)
        } else {
            None
        };
        let mut config = self.options().semantic_fold_runtime_config.clone();
        config.enabled &= allow_auxiliary_model_calls;
        apply_frontier_rollout_to_messages(
            &mut snapshot.messages,
            &mut snapshot.prompt_trace,
            &snapshot.session_prompt_context,
            &snapshot.workspace_id,
            None,
            &self.options().context_budget_policy,
            self.context_projection_store(),
            &SemanticFoldRuntimeDependencies {
                token_owner,
                config,
                renderer: self.options().semantic_renderer.clone(),
                provider_cost_estimator: self.options().provider_cost_estimator.clone(),
            },
            &snapshot
                .session_prompt_context
                .frontier_invocation
                .as_ref()
                .map(|invocation| invocation.session_id.0.to_string())
                .unwrap_or_else(|| "submit-frontier".to_owned()),
        )
        .await
    }
}

pub(crate) async fn apply_frontier_rollout_to_messages(
    messages: &mut Vec<zen_agent_domain::ModelMessage>,
    trace: &mut PromptAssemblyTrace,
    session_context: &SessionPromptContext,
    workspace_id: &str,
    active_turn_id: Option<&str>,
    context_policy: &zen_agent_domain::ContextBudgetPolicy,
    store: &dyn ContextProjectionStorePort,
    semantic: &SemanticFoldRuntimeDependencies,
    invocation_id: &str,
) -> Result<()> {
    let Some(resolved) = session_context.frontier_policy else {
        return Ok(());
    };
    if resolved.effective_mode == FrontierRuntimeMode::Legacy {
        return Ok(());
    }
    let Some(prepared) = session_context.frontier_invocation.as_ref() else {
        return Err(anyhow!("non-legacy frontier invocation was not frozen"));
    };
    let Some(envelope) = trace.budget_envelope.clone() else {
        return Err(anyhow!(
            "frontier rollout requires a resolved budget envelope"
        ));
    };
    if trace.checkpoint_source_range.is_none() {
        // The assembly signal precedes CAS and describes only the loaded base.
        trace.checkpoint_source_range = session_context
            .source_first_sequence_no
            .zip(trace.projection_through_sequence_no);
    }
    // Legacy counts transcript items, not intervening control events.
    // Preserve the loaded text without promoting a sparse range to a V1 fact.
    if let ReplayProjectionDecodeStatus::Decoded {
        token,
        payload: ReplayProjectionPayload::LegacyTranscript(_),
        source_first_sequence_no,
        source_event_count,
    } = &prepared.projection
    {
        if usize::try_from(token.through_sequence_no - source_first_sequence_no + 1).ok()
            != Some(*source_event_count)
        {
            return Ok(());
        }
    }
    // During a tool loop the active prompt and *all* of its exchanges are
    // still needed. The durable checkpoint must honor the same boundary.
    let protected_start = messages
        .iter()
        .rposition(|message| message.role == zen_agent_domain::ModelMessageRole::User)
        .unwrap_or(0);
    if protected_start <= 1 {
        return Ok(());
    }
    let mut target = match prepared.snapshot.target() {
        zen_agent_domain::ReplayLoadTarget::Empty => return Ok(()),
        zen_agent_domain::ReplayLoadTarget::Through(target) => target,
    };
    if let Some(turn_id) = active_turn_id {
        let Some(prompt) = session_context.replay_events.iter().rev().find(|event| {
            event.event_kind == zen_agent_domain::RuntimeEventKind::UserPromptSubmitted
        }) else {
            return Ok(());
        };
        let Ok(submitted) = serde_json::from_str::<zen_agent_domain::UserPromptSubmittedPayload>(
            &prompt.payload_json,
        ) else {
            return Ok(());
        };
        if turn_id.is_empty() || submitted.turn_id != turn_id {
            return Ok(());
        }
        target = target.min(prompt.sequence_no.saturating_sub(1));
    }
    let (base, projection, expected_start, expected) = projection_inputs(
        &prepared.projection,
        prepared.session_id.clone(),
        workspace_id.to_owned(),
    )?;
    if expected_start > target {
        return Ok(());
    }

    let previous = match &projection {
        FrontierProjectionInput::DeterministicV1(payload) => Some(format!(
            "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
            serde_json::to_string(payload)?
        )),
        FrontierProjectionInput::LegacyTranscript(value) => Some(value.clone()),
        FrontierProjectionInput::Absent => None,
    };
    let mut source = messages.clone();
    if let Some(block) = &previous {
        if source[0].content.matches(block).count() != 1 {
            return Ok(());
        }
        source[0].content = source[0].content.replacen(block, "", 1);
    }
    if source[1..protected_start]
        .iter()
        .any(|m| m.role == zen_agent_domain::ModelMessageRole::System)
    {
        return Ok(());
    }
    let durable_range = SourceSequenceRange::new(expected_start, target)?;
    let frames = [historical_frame(&source, protected_start, durable_range)?];
    let before_request = ChatCompletionRequest {
        messages: source.clone(),
        tools: Vec::new(),
    };
    let plan = FrontierPlanInput {
        base: base.clone(),
        projection: projection.clone(),
        frames: &frames,
        messages: &source,
        fact_seeds: &[],
        before_request: &before_request,
        envelope: &envelope,
        context_policy,
        frontier_policy: FrontierPlanningPolicy::v0191_default(),
    };
    let (planned, facts) = match plan_frontier_from_replay(plan, &session_context.replay_events) {
        Ok(planned) => planned,
        Err(error)
            if error.downcast_ref::<SemanticFactProjectionError>()
                == Some(&SemanticFactProjectionError::UnsafeConstraint) =>
        {
            // Reject only this candidate. The unmodified replay remains
            // required at the provider boundary, with no renderer or CAS.
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let zen_agent_domain::FrontierPlanDecision::Candidate(deterministic) = planned.decision else {
        if let zen_agent_domain::FrontierPlanDecision::Terminal { reason, .. } = planned.decision {
            anyhow::ensure!(
                reason != zen_agent_domain::FrontierTerminalReason::ProtectedMessageLost,
                "frontier protected message lost"
            );
        }
        return Ok(());
    };
    let identity = fresh_identity();
    let candidate_source_range = deterministic.checkpoint_delta.source_range;
    // Both alternatives describe one logical checkpoint. Check the persisted
    // representation before the provider guard or any CAS.
    let Ok(fallback) =
        materialize_choice(deterministic.clone(), expected.clone(), identity.clone())
    else {
        return Ok(());
    };
    let mut choices = Vec::with_capacity(2);
    if resolved.effective_mode == FrontierRuntimeMode::Bounded {
        let rebuild = planned
            .rebuild
            .as_ref()
            .ok_or_else(|| anyhow!("semantic rebuild context missing for candidate"))?;
        let mut registry = SemanticAttemptRegistry::default();
        let mut execution = execute_semantic_fold_with_owner(
            &semantic.config,
            semantic.renderer.as_deref(),
            store,
            semantic.provider_cost_estimator.as_ref(),
            workspace_id,
            invocation_id,
            rebuild,
            deterministic.clone(),
            &facts,
            &mut registry,
            semantic.token_owner,
        )
        .await?;
        if execution.selected_draft != deterministic {
            // E.g. reply receipts can coalesce into one key. Never persist a
            // ranked index pointing at keys absent from the final payload.
            match materialize_choice(execution.selected_draft.clone(), expected, identity) {
                Ok(choice) => choices.push(choice),
                Err(_) => {
                    execution.selected_draft = deterministic;
                    execution.attempt_state = SemanticFoldAttemptState::FellBack;
                    execution.fallback_reason =
                        Some(zen_agent_domain::SemanticFoldFallbackReason::CandidateInvalid);
                }
            }
        }
        trace.semantic_fold_attempt_state = execution.attempt_state.as_str().to_owned();
        trace.semantic_fold_fallback_reason = execution
            .fallback_reason
            .map(|reason| reason.as_str().to_owned());
        trace.semantic_fold_provider_call_count = execution.semantic_provider_call_count;
        trace.semantic_fold_evaluation =
            crate::session::context_evidence::semantic_fold_evaluation_from_execution_result(
                &execution,
            );
    } else {
        trace.semantic_fold_attempt_state =
            SemanticFoldAttemptState::NotEvaluated.as_str().to_owned();
    }
    choices.push(fallback);
    let protected = messages[protected_start..].to_vec();
    if resolved.effective_mode == FrontierRuntimeMode::Shadow {
        trace.frontier_selection = "shadow".to_owned();
        return Ok(());
    }
    trace.pending_frontier = Some(std::sync::Arc::new(PendingFrontier {
        snapshot: prepared.snapshot,
        base,
        projection,
        envelope,
        context_policy: context_policy.clone(),
        events: session_context
            .replay_events
            .iter()
            .filter(|event| event.sequence_no <= target)
            .cloned()
            .collect(),
        choices,
        original: messages.clone(),
        previous,
        protected,
        range: candidate_source_range,
        resolution: std::sync::OnceLock::new(),
    }));
    Ok(())
}

fn historical_frame(
    source: &[ModelMessage],
    protected_start: usize,
    durable_range: SourceSequenceRange,
) -> Result<ReplayFrame> {
    let historical = &source[1..protected_start];
    let estimator = CharFallbackContextUnitEstimator;
    let estimated_units = estimator
        .estimate_request(
            &ChatCompletionRequest {
                messages: historical.to_vec(),
                tools: Vec::new(),
            },
            0,
        )
        .total_input_units;
    Ok(ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(durable_range),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units,
        protection: ReplayProtection::Foldable,
        message_span: Some(MessageIndexSpan::new(1, protected_start)?),
    })
}

fn fresh_identity() -> FrontierMaterializationIdentity {
    FrontierMaterializationIdentity {
        projection_id: SessionContextProjectionId(Uuid::new_v4()),
        checkpoint_id: CompactionCheckpointId(Uuid::new_v4()),
        observed_at: OffsetDateTime::now_utc(),
    }
}

fn materialize_choice(
    draft: zen_agent_domain::FrontierCandidateDraft,
    expected: ExpectedFrontier,
    identity: FrontierMaterializationIdentity,
) -> Result<FrontierChoice> {
    let observed_at = identity.observed_at;
    let materialized = materialize_frontier_candidate(draft.clone(), identity)?;
    zen_agent_domain::FrontierProjectionPayloadV1::validate_checkpoint(
        &materialized.projection,
        &materialized.checkpoint,
    )?;
    let attempt = FrontierCommitAttempt {
        command: FrontierCommitCommand {
            expected,
            candidate_projection: materialized.projection,
            candidate_checkpoint: materialized.checkpoint,
        },
        attempt_id: FrontierStoreAttemptId(Uuid::new_v4()),
        observed_at,
    };
    Ok(FrontierChoice {
        attempt,
        proposed: draft.candidate_messages,
    })
}

/// Never serialize the invocation's messages or checkpoint into diagnostics.
#[derive(PartialEq, Eq)]
pub(crate) struct PendingFrontier {
    snapshot: zen_agent_domain::ReplayLoadSnapshot,
    base: FrontierBaseIdentity,
    projection: FrontierProjectionInput,
    events: Vec<zen_agent_domain::RuntimeEventRecord>,
    envelope: zen_agent_domain::ContextBudgetEnvelope,
    context_policy: zen_agent_domain::ContextBudgetPolicy,
    pub(crate) choices: Vec<FrontierChoice>,
    original: Vec<zen_agent_domain::ModelMessage>,
    previous: Option<String>,
    protected: Vec<zen_agent_domain::ModelMessage>,
    range: SourceSequenceRange,
    pub(crate) resolution: std::sync::OnceLock<(
        Option<FrontierDispatch>,
        Option<zen_agent_domain::FrontierEvidence>,
    )>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct FrontierChoice {
    attempt: FrontierCommitAttempt,
    pub(crate) proposed: Vec<zen_agent_domain::ModelMessage>,
}

impl std::fmt::Debug for PendingFrontier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingFrontier").finish_non_exhaustive()
    }
}

impl PendingFrontier {
    fn suffix_choice(
        &self,
        status: &ReplayProjectionDecodeStatus,
    ) -> Result<Option<FrontierChoice>> {
        let (session, workspace) = self.base.session_workspace();
        let (base, projection, start, expected) =
            projection_inputs(status, session.clone(), workspace.to_owned())?;
        let range = SourceSequenceRange::new(start, self.range.end)?;
        // Find the first remaining complete turn in the frozen message list.
        // Never infer a boundary inside an assistant/tool exchange.
        let mut users = self.events.iter().filter(|e| {
            e.sequence_no >= start
                && e.sequence_no <= range.end
                && e.event_kind == zen_agent_domain::RuntimeEventKind::UserPromptSubmitted
        });
        let Some(first) = users.next() else {
            return Ok(None);
        };
        let prompt: zen_agent_domain::UserPromptSubmittedPayload =
            serde_json::from_str(&first.payload_json)?;
        let end = self.original.len() - self.protected.len();
        let Some((pos, msg)) = self.original[..end]
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, m)| m.role == ModelMessageRole::User)
            .nth(users.count())
        else {
            return Ok(None);
        };
        if msg.content != prompt.prompt_text {
            return Ok(None);
        }
        let mut source = vec![self.choices[0].proposed[0].clone()];
        source.extend_from_slice(&self.original[pos..]);
        let protected_start = source.len() - self.protected.len();
        let frames = [historical_frame(&source, protected_start, range)?];
        let before_request = ChatCompletionRequest {
            messages: source.clone(),
            tools: Vec::new(),
        };
        let (plan, _) = plan_frontier_from_replay(
            FrontierPlanInput {
                base,
                projection,
                frames: &frames,
                messages: &source,
                fact_seeds: &[],
                before_request: &before_request,
                envelope: &self.envelope,
                context_policy: &self.context_policy,
                frontier_policy: FrontierPlanningPolicy::v0191_default(),
            },
            &self.events,
        )?;
        let FrontierPlanDecision::Candidate(draft) = plan.decision else {
            return Ok(None);
        };
        if draft.checkpoint_delta.source_range != range {
            return Ok(None);
        }
        Ok(Some(materialize_choice(draft, expected, fresh_identity())?))
    }

    fn apply(
        &self,
        proposal: &[ModelMessage],
        messages: &mut Vec<zen_agent_domain::ModelMessage>,
        seed: &mut crate::session::context_planning::candidate::ContextPlanningSeed,
    ) -> Result<()> {
        // Wakeups can be inserted immediately after the first system message.
        let extra = messages
            .len()
            .checked_sub(self.original.len())
            .ok_or_else(|| anyhow!("frontier input changed"))?;
        anyhow::ensure!(
            messages[0] == self.original[0]
                && messages[1 + extra..] == self.original[1..]
                && messages[1..1 + extra]
                    .iter()
                    .all(|m| m.role == zen_agent_domain::ModelMessageRole::System),
            "frontier input changed"
        );
        let mut next = proposal.to_vec();
        next.splice(1..1, messages[1..1 + extra].iter().cloned());
        if let Some(previous) = &self.previous {
            // Keep the identity and required status of skill sections while
            // replacing only the frozen compression block.
            seed.candidates.retain(|c| {
                !(c.id.as_str() == "section:compression" && c.content.trim() == previous.trim())
            });
            if let Some(system) = seed.tail_messages.first_mut() {
                system.content = system.content.replacen(previous, "", 1);
            }
        }
        *messages = next;
        *seed = crate::session::context_planning::candidate::refresh_seed_for_messages(
            seed,
            messages,
            &CharFallbackContextUnitEstimator,
        );
        Ok(())
    }

    fn preserves_tail(
        &self,
        proposal: &[ModelMessage],
        rendered: &ChatCompletionRequest,
        projection: &zen_agent_domain::ToolNameProjectionSnapshot,
    ) -> bool {
        use zen_agent_domain::ModelMessageRole;
        let marker = &proposal[1].content;
        let system = rendered
            .messages
            .iter()
            .filter(|m| m.role == ModelMessageRole::System)
            .map(|m| m.content.as_str())
            .collect::<String>();
        let mut protected = self.protected.clone();
        for m in &mut protected {
            for name in m
                .tool_calls
                .iter_mut()
                .map(|call| &mut call.tool_name)
                .chain(&mut m.tool_name)
            {
                *name = projection.wire_for_history(name);
            }
        }
        system.contains(marker)
            && system
                .matches("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n")
                .count()
                == 1
            && rendered.messages.ends_with(&protected)
    }

    pub(crate) async fn commit(
        &self,
        choice: &FrontierChoice,
        store: &dyn ContextProjectionStorePort,
        control: Option<&mut zen_agent_domain::ContextControlEvidenceV2>,
        guard: &mut FrontierGuard<'_>,
        ready: ReadyFrontier,
    ) -> Result<Option<ReadyFrontier>> {
        use crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision as Decision;
        use zen_agent_domain::FrontierCasOutcome as Cas;
        let mut candidates = FrontierCandidateRegistry::default();
        candidates.register(
            ValidatedFrontierCandidate {
                attempt: choice.attempt.clone(),
                messages: choice.proposed.clone(),
                durable_range: self.range,
                protected_digest: "planner_validated_protected_content_v1".to_owned(),
            },
            &self.protected,
        )?;
        let mut invocation = ReplayInvocationLoadContext::new(self.snapshot);
        guard.turn.checkpoint()?;
        let mut recompute = ConflictRecompute {
            pending: self,
            store,
            guard,
            candidates: &mut candidates,
            ready: Some(ready),
            range: self.range,
            winner_only: false,
            blocked: None,
        };
        let decision = run_mode_aware_frontier(
            FrontierRuntimeMode::Bounded,
            store,
            &mut invocation,
            &mut recompute,
            &zen_agent_domain::FrontierStoreBreakerPolicy::default(),
            true,
            choice.attempt.clone(),
        )
        .await?
        .ok_or_else(|| anyhow!("missing frontier decision"))?;
        let ConflictRecompute {
            ready,
            range,
            winner_only,
            blocked,
            ..
        } = recompute;
        let selected = select_frontier_messages(&decision, &candidates, &self.original, None)?;
        let committed = selected.selection != FrontierMessageSelection::PreFrontier;
        let (cas, evidence) = match decision {
            Decision::Advanced { evidence, .. } => (Cas::Advanced, evidence),
            Decision::Rejected { evidence, .. } => (Cas::Rejected, evidence),
            Decision::ConflictExhausted { evidence, .. } => (Cas::ConflictExhausted, evidence),
            Decision::NoCandidateAfterRecompute { evidence } => {
                (Cas::NoCandidateAfterRecompute, evidence)
            }
            Decision::BreakerOpen { evidence, .. } => (Cas::BreakerOpen, evidence),
            Decision::StoreReadDegraded { evidence } => (Cas::StoreReadDegraded, evidence),
            Decision::StoreCommitDegraded { evidence, .. } => (Cas::StoreCommitDegraded, evidence),
        };
        if let Some(control) = control {
            let frontier = &mut control.frontier;
            if evidence.recompute_count > 0 {
                if let zen_agent_domain::SemanticFoldEvaluation::Evaluated {
                    attempt_state,
                    fallback_reason,
                    summary_bytes,
                    summary_units,
                    ..
                } = &mut frontier.semantic_fold
                {
                    if *attempt_state == SemanticFoldAttemptState::Succeeded {
                        *attempt_state = SemanticFoldAttemptState::FellBack;
                        *fallback_reason =
                            Some(zen_agent_domain::SemanticFoldFallbackReason::CandidateInvalid);
                        *summary_bytes = None;
                        *summary_units = None;
                    }
                }
            }
            frontier.cas_count = evidence.attempt_count;
            frontier.cas_outcome = cas;
            frontier.selection = selected.selection;
            if committed || winner_only {
                frontier.source_sequence_start = Some(range.start);
                frontier.source_sequence_end = Some(self.range.end);
                frontier.projection_through_sequence_no = Some(self.range.end);
                frontier.skip_reason = None;
            }
        }
        if let Some(error) = blocked {
            return Err(error);
        }
        if committed || winner_only {
            return Ok(ready);
        }
        // The frozen input can no longer be assumed current after a conflict.
        anyhow::ensure!(
            evidence.recompute_count == 0,
            "frontier changed during preparation"
        );
        Ok(None)
    }
}

fn projection_inputs(
    status: &ReplayProjectionDecodeStatus,
    session_id: zen_agent_domain::SessionId,
    workspace_id: String,
) -> Result<(
    FrontierBaseIdentity,
    FrontierProjectionInput,
    i64,
    ExpectedFrontier,
)> {
    match status {
        ReplayProjectionDecodeStatus::Absent => Ok((
            FrontierBaseIdentity::Absent {
                session_id: session_id.clone(),
                workspace_id: workspace_id.clone(),
                bootstrap_start_sequence_no: 1,
            },
            FrontierProjectionInput::Absent,
            1,
            ExpectedFrontier::Absent {
                session_id,
                workspace_id,
            },
        )),
        ReplayProjectionDecodeStatus::Decoded {
            token,
            payload,
            source_first_sequence_no,
            source_event_count,
        } => {
            let (first, count, projection) = match payload {
                ReplayProjectionPayload::LegacyTranscript(value) => (
                    *source_first_sequence_no,
                    *source_event_count,
                    FrontierProjectionInput::LegacyTranscript(value.clone()),
                ),
                ReplayProjectionPayload::DeterministicFrontierJson(payload) => (
                    payload.source_first_sequence_no,
                    payload.source_event_count,
                    FrontierProjectionInput::DeterministicV1(payload.clone()),
                ),
            };
            Ok((
                FrontierBaseIdentity::Present {
                    session_id,
                    workspace_id,
                    projection_id: token.projection_id.clone(),
                    through_sequence_no: token.through_sequence_no,
                    source_first_sequence_no: first,
                    source_event_count: count,
                },
                projection,
                token.through_sequence_no + 1,
                ExpectedFrontier::from(token.clone()),
            ))
        }
        ReplayProjectionDecodeStatus::Quarantined { .. } => Err(anyhow!(
            "quarantined frontier cannot be used as a planning base"
        )),
    }
}
