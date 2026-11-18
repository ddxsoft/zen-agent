use anyhow::Result;
use zen_agent_domain::{
    FrontierCandidateDraft, FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFactSection,
    FrontierFactSeed, FrontierFactSourceKind, FrontierSkipReason, SemanticFoldFallbackReason,
    SemanticFoldPolicy, SemanticRenderInput, SemanticRenderOutput,
};

use crate::session::{
    context_planning::estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
    workflow::frontier::{
        deterministic_draft_digest, fold_frontier_summary, replace_selected_prefix,
        request_rendered_bytes, validate_frontier_candidate, FrontierCandidateValidationDecision,
        FrontierCandidateValidationInput, FrontierFoldInput, FrontierSemanticRebuildContext,
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticCandidateAssembly {
    Accepted(FrontierCandidateDraft),
    Fallback {
        deterministic: FrontierCandidateDraft,
        reason: SemanticFoldFallbackReason,
    },
}

pub fn assemble_semantic_candidate(
    rebuild: &FrontierSemanticRebuildContext,
    deterministic: FrontierCandidateDraft,
    input: &SemanticRenderInput,
    output: SemanticRenderOutput,
) -> Result<SemanticCandidateAssembly> {
    if !authority_is_intact(rebuild, &deterministic) {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::RangeDrift,
        ));
    }
    if input.source_range != rebuild.selected_range {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::RangeDrift,
        ));
    }
    if input.validate().is_err() {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::CandidateInvalid,
        ));
    }
    if output.schema_revision != 1 {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::InvalidSchema,
        ));
    }
    let summary = normalize_summary(&output.summary);
    if summary.is_empty() {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::EmptySummary,
        ));
    }
    if output
        .summary
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\r' | '\n' | '\t'))
    {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::CandidateInvalid,
        ));
    }
    if contains_secret_like(&summary) {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::SecretLikeOutput,
        ));
    }
    if is_payload_shaped(&summary) {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::PayloadShapedOutput,
        ));
    }
    let estimator = CharFallbackContextUnitEstimator;
    let semantic_policy = SemanticFoldPolicy::v0192_canary();
    if summary.len() > semantic_policy.summary_max_bytes
        || estimator.estimate_text(&summary) > semantic_policy.summary_max_units
    {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::OutputOversize,
        ));
    }
    if !retains_all_markers(input, &summary) {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::CandidateInvalid,
        ));
    }

    // A generated citation marker is not a replacement for its grounded body.
    // Reuse the validated deterministic delta, with its original keys/ranges;
    // the existing base is still merged by fold. These seeds are projections,
    // not newly trusted user instructions or newly shareable semantic input.
    let summary_facts = &deterministic.projection_payload.summary;
    let mut retained = [
        (FrontierFactSection::Goal, &summary_facts.goal),
        (FrontierFactSection::Constraints, &summary_facts.constraints),
        (FrontierFactSection::Decisions, &summary_facts.decisions),
        (
            FrontierFactSection::CompletedWork,
            &summary_facts.completed_work,
        ),
        (
            FrontierFactSection::RemainingWork,
            &summary_facts.remaining_work,
        ),
        (
            FrontierFactSection::MaterialToolOutcomes,
            &summary_facts.material_tool_outcomes,
        ),
        (
            FrontierFactSection::ErrorsAndRisks,
            &summary_facts.errors_and_risks,
        ),
        (
            FrontierFactSection::DurableReferences,
            &summary_facts.durable_references,
        ),
    ]
    .into_iter()
    .flat_map(|(section, facts)| {
        facts.iter().filter_map(move |fact| {
            (fact.source_range.start >= rebuild.selected_range.start
                && fact.source_range.end <= rebuild.selected_range.end)
                .then(|| FrontierFactSeed {
                    section,
                    stable_key: fact.stable_key.clone(),
                    value: fact.value.clone(),
                    source_range: fact.source_range,
                    source_kind: if fact.stable_key.starts_with("shareable.") {
                        FrontierFactSourceKind::RuntimeEventProjection
                    } else if section == FrontierFactSection::MaterialToolOutcomes {
                        FrontierFactSourceKind::MaterialToolOutcome
                    } else {
                        FrontierFactSourceKind::LegacyProjection
                    },
                })
        })
    })
    .collect::<Vec<_>>();
    retained.push(FrontierFactSeed {
        section: FrontierFactSection::DurableReferences,
        stable_key: "semantic_fold_summary.v1".into(),
        value: summary,
        source_range: rebuild.selected_range,
        source_kind: FrontierFactSourceKind::AssistantMessage,
    });
    let fold = match fold_frontier_summary(FrontierFoldInput {
        base_identity: rebuild.base.clone(),
        base: rebuild.projection.clone(),
        selected_range: rebuild.selected_range,
        selected_event_count: rebuild.selected_event_count,
        facts: retained,
        policy: rebuild.frontier_policy,
    }) {
        Ok(fold) => fold,
        Err(error) => {
            let reason = match error.reason {
                FrontierSkipReason::SummaryBudgetExceeded
                | FrontierSkipReason::ProjectionBudgetExceeded => {
                    SemanticFoldFallbackReason::OutputOversize
                }
                FrontierSkipReason::SecretLikeContent => {
                    SemanticFoldFallbackReason::SecretLikeOutput
                }
                _ => SemanticFoldFallbackReason::CandidateInvalid,
            };
            return Ok(fallback(deterministic, reason));
        }
    };
    let candidate_messages = match replace_selected_prefix(
        &rebuild.source_messages,
        rebuild.selected_message_span,
        &fold.encoded_projection,
    ) {
        Ok(messages) => messages,
        Err(_) => {
            return Ok(fallback(
                deterministic,
                SemanticFoldFallbackReason::RangeDrift,
            ));
        }
    };
    let Some(selected_messages) = rebuild
        .source_messages
        .get(rebuild.selected_message_span.start..rebuild.selected_message_span.end_exclusive)
    else {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::RangeDrift,
        ));
    };
    let selected_input_bytes = match serde_json::to_vec(selected_messages) {
        Ok(encoded) => encoded.len(),
        Err(_) => {
            return Ok(fallback(
                deterministic,
                SemanticFoldFallbackReason::CandidateInvalid,
            ));
        }
    };
    let before_request_bytes = match request_rendered_bytes(&rebuild.before_request) {
        Ok(bytes) => bytes,
        Err(_) => {
            return Ok(fallback(
                deterministic,
                SemanticFoldFallbackReason::CandidateInvalid,
            ));
        }
    };
    let checkpoint_delta = FrontierCheckpointDelta {
        source_range: rebuild.selected_range,
        source_event_count: rebuild.selected_event_count,
    };
    let evidence = FrontierDecisionEvidence {
        policy_revision: 1,
        persisted_frontier: deterministic.evidence.persisted_frontier,
        candidate_frontier: Some(rebuild.selected_range.end),
        selected_range: Some(rebuild.selected_range),
        protected_floor: deterministic.evidence.protected_floor,
        selected_frame_count: deterministic.evidence.selected_frame_count,
        selected_input_bytes,
        selected_input_units: deterministic.evidence.selected_input_units,
        before_request_bytes,
        before_request_units: deterministic.evidence.before_request_units,
        after_request_bytes: None,
        after_request_units: None,
        remaining_replay_units: rebuild.remaining_replay_units,
        summary_bytes: fold.delta_bytes,
        summary_units: fold.delta_units,
        projection_bytes: fold.projection_bytes,
        projection_units: fold.projection_units,
    };
    let semantic = FrontierCandidateDraft {
        base: rebuild.base.clone(),
        projection_payload: fold.payload,
        encoded_projection: fold.encoded_projection,
        checkpoint_delta,
        candidate_messages,
        evidence,
    };
    if semantic.validate().is_err() {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::CandidateInvalid,
        ));
    }
    let keep_recent = match rebuild
        .frontier_policy
        .keep_recent_target(rebuild.envelope.hard_input_limit_units)
    {
        Ok(value) => value,
        Err(_) => {
            return Ok(fallback(
                deterministic,
                SemanticFoldFallbackReason::CandidateInvalid,
            ));
        }
    };
    let validated = validate_frontier_candidate(FrontierCandidateValidationInput {
        draft: semantic,
        before_request: &rebuild.before_request,
        envelope: &rebuild.envelope,
        context_policy: &rebuild.context_policy,
        protected_messages: &rebuild.protected_messages,
        required_system_fragments: &rebuild.required_system_fragments,
        keep_recent_target_units: keep_recent,
    });
    match validated {
        Ok(FrontierCandidateValidationDecision::Valid(candidate))
            if accepted_authority_matches(rebuild, &deterministic, &candidate) =>
        {
            Ok(SemanticCandidateAssembly::Accepted(candidate))
        }
        Ok(FrontierCandidateValidationDecision::Skipped(
            FrontierSkipReason::NoMeasurableBenefit,
            _,
        )) => Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::NoMeasurableBenefit,
        )),
        _ => Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::CandidateInvalid,
        )),
    }
}

fn authority_is_intact(
    rebuild: &FrontierSemanticRebuildContext,
    deterministic: &FrontierCandidateDraft,
) -> bool {
    deterministic.validate().is_ok()
        && deterministic_draft_digest(deterministic)
            .is_ok_and(|digest| digest == rebuild.deterministic_draft_digest_sha256)
        && deterministic.base == rebuild.base
        && deterministic.checkpoint_delta.source_range == rebuild.selected_range
        && deterministic.checkpoint_delta.source_event_count == rebuild.selected_event_count
        && deterministic.evidence.selected_range == Some(rebuild.selected_range)
        && deterministic.evidence.candidate_frontier == Some(rebuild.selected_range.end)
        && rebuild.selected_range.validate().is_ok()
        && rebuild.selected_message_span.validate().is_ok()
        && rebuild.selected_message_span.end_exclusive <= rebuild.source_messages.len()
        && rebuild.source_messages == rebuild.before_request.messages
}

fn accepted_authority_matches(
    rebuild: &FrontierSemanticRebuildContext,
    deterministic: &FrontierCandidateDraft,
    candidate: &FrontierCandidateDraft,
) -> bool {
    candidate.base == deterministic.base
        && candidate.base == rebuild.base
        && candidate.checkpoint_delta == deterministic.checkpoint_delta
        && candidate.evidence.selected_range == deterministic.evidence.selected_range
        && candidate.evidence.candidate_frontier == deterministic.evidence.candidate_frontier
}

fn fallback(
    deterministic: FrontierCandidateDraft,
    reason: SemanticFoldFallbackReason,
) -> SemanticCandidateAssembly {
    SemanticCandidateAssembly::Fallback {
        deterministic,
        reason,
    }
}

fn normalize_summary(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn retains_all_markers(input: &SemanticRenderInput, summary: &str) -> bool {
    let fact_sections = [
        input.constraints.as_slice(),
        input.decisions.as_slice(),
        input.completed_work.as_slice(),
        input.remaining_work.as_slice(),
        input.material_outcomes.as_slice(),
        input.errors_and_risks.as_slice(),
    ];
    input
        .goal
        .iter()
        .all(|fact| contains_marker(summary, &fact.stable_key))
        && fact_sections
            .into_iter()
            .flatten()
            .all(|fact| contains_marker(summary, &fact.stable_key))
        && input
            .durable_references
            .iter()
            .all(|reference| contains_marker(summary, &reference.stable_key))
}

fn contains_marker(summary: &str, stable_key: &str) -> bool {
    summary.contains(&format!("[fact:{stable_key}]"))
}

fn contains_secret_like(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "authorization:",
        "bearer ",
        "api_key",
        "api-key",
        "secret=",
        "token=",
        "password=",
        "client_secret",
        "private_key",
        "sk-",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn is_payload_shaped(value: &str) -> bool {
    (value.starts_with('{') && value.ends_with('}'))
        || (value.starts_with('[') && value.ends_with(']'))
}
