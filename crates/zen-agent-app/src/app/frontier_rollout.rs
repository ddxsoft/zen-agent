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

struct NoConflictRecompute;

#[async_trait]
impl FrontierConflictRecomputeStep for NoConflictRecompute {
    async fn reload_and_recompute(
        &mut self,
        _current: Option<SessionProjectionRowToken>,
        _load_context: &mut ReplayInvocationLoadContext,
        _recompute_ordinal: u8,
    ) -> Result<Option<FrontierCommitAttempt>> {
        Ok(None)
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

    let historical = &messages[1..protected_start];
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
    let durable_range = SourceSequenceRange::new(expected_start, target)?;
    let frames = vec![ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(durable_range),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units,
        protection: ReplayProtection::Foldable,
        message_span: Some(MessageIndexSpan::new(1, protected_start)?),
    }];
    let before_request = ChatCompletionRequest {
        messages: messages.clone(),
        tools: Vec::new(),
    };
    let plan = FrontierPlanInput {
        base,
        projection,
        frames: &frames,
        messages,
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
        tracing::debug!(decision = ?planned.decision, "frontier planning did not produce a candidate");
        return Ok(());
    };
    let identity = FrontierMaterializationIdentity {
        projection_id: SessionContextProjectionId(Uuid::new_v4()),
        checkpoint_id: CompactionCheckpointId(Uuid::new_v4()),
        observed_at: OffsetDateTime::now_utc(),
    };
    let mut draft = deterministic.clone();
    if resolved.effective_mode == FrontierRuntimeMode::Bounded {
        let rebuild = planned
            .rebuild
            .as_ref()
            .ok_or_else(|| anyhow!("semantic rebuild context missing for candidate"))?;
        let mut registry = SemanticAttemptRegistry::default();
        let execution = execute_semantic_fold_with_owner(
            &semantic.config,
            semantic.renderer.as_deref(),
            store,
            semantic.provider_cost_estimator.as_ref(),
            workspace_id,
            invocation_id,
            rebuild,
            deterministic,
            &facts,
            &mut registry,
            semantic.token_owner,
        )
        .await?;
        trace.semantic_fold_attempt_state = execution.attempt_state.as_str().to_owned();
        trace.semantic_fold_fallback_reason = execution
            .fallback_reason
            .map(|reason| reason.as_str().to_owned());
        trace.semantic_fold_provider_call_count = execution.semantic_provider_call_count;
        trace.semantic_fold_evaluation =
            crate::session::context_evidence::semantic_fold_evaluation_from_execution_result(
                &execution,
            );
        draft = execution.selected_draft;
    } else {
        trace.semantic_fold_attempt_state =
            SemanticFoldAttemptState::NotEvaluated.as_str().to_owned();
    }
    let candidate_source_range = draft.checkpoint_delta.source_range;
    let materialized = materialize_frontier_candidate(draft.clone(), identity.clone())?;
    let attempt = FrontierCommitAttempt {
        command: FrontierCommitCommand {
            expected,
            candidate_projection: materialized.projection,
            candidate_checkpoint: materialized.checkpoint,
        },
        attempt_id: FrontierStoreAttemptId(Uuid::new_v4()),
        observed_at: identity.observed_at,
    };
    let protected = messages[protected_start..].to_vec();
    let mut candidates = FrontierCandidateRegistry::default();
    candidates.register(
        ValidatedFrontierCandidate {
            attempt: attempt.clone(),
            messages: draft.candidate_messages,
            durable_range: draft.checkpoint_delta.source_range,
            protected_digest: "planner_validated_protected_content_v1".to_owned(),
        },
        &protected,
    )?;

    let mut invocation = ReplayInvocationLoadContext::new(prepared.snapshot);
    let mut recompute = NoConflictRecompute;
    let decision = run_mode_aware_frontier(
        resolved.effective_mode,
        store,
        &mut invocation,
        &mut recompute,
        &zen_agent_domain::FrontierStoreBreakerPolicy::default(),
        true,
        attempt,
    )
    .await?;
    let Some(decision) = decision else {
        // Shadow deliberately stops at the write barrier after full planning.
        trace.frontier_selection = "shadow".to_owned();
        return Ok(());
    };
    let selected = select_frontier_messages(&decision, &candidates, messages, None)?;
    if selected.selection != FrontierMessageSelection::PreFrontier {
        trace.checkpoint_source_range =
            Some((candidate_source_range.start, candidate_source_range.end));
    }
    *messages = selected.messages;
    trace.frontier_selection = selected.selection.as_str().to_owned();
    trace.frontier_cas_count = match decision {
        crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::Advanced {
            evidence,
            ..
        }
        | crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::Rejected {
            evidence,
            ..
        }
        | crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::ConflictExhausted {
            evidence,
            ..
        }
        | crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::NoCandidateAfterRecompute {
            evidence,
        }
        | crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::BreakerOpen {
            evidence,
            ..
        }
        | crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::StoreReadDegraded {
            evidence,
        }
        | crate::session::workflow::frontier_commit::FrontierCommitCoordinatorDecision::StoreCommitDegraded {
            evidence,
            ..
        } => evidence.attempt_count,
    };
    Ok(())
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
