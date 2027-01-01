use anyhow::Result;
use zen_agent_domain::{
    FrontierCandidateDraft, FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFactSection,
    FrontierFactSeed, FrontierFactSourceKind, FrontierSkipReason, SemanticFoldFallbackReason,
    SemanticFoldPolicy, SemanticRenderInput, SemanticRenderOutput,
};

use crate::session::{
    context_planning::estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
    workflow::frontier::{
        contains_secret_like, deterministic_draft_digest, fold_frontier_summary,
        replace_selected_prefix, request_rendered_bytes, validate_frontier_candidate,
        FrontierCandidateValidationDecision, FrontierCandidateValidationInput, FrontierFoldInput,
        FrontierSemanticRebuildContext,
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
    if !retains_all_markers(input, &summary)
        || super::extract_semantic_render_input(
            rebuild.selected_range,
            rebuild.selected_facts(),
            &semantic_policy,
        )
        .as_ref()
            != Ok(input)
    {
        return Ok(fallback(
            deterministic,
            SemanticFoldFallbackReason::CandidateInvalid,
        ));
    }

    // Replay the frozen seeds, including transitions that are no longer
    // visible as individual facts in the merged deterministic projection.
    let mut retained = rebuild.selected_facts().to_vec();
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
    rebuild.verifies(deterministic)
        && deterministic.validate().is_ok()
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
    let mut payload = candidate.projection_payload.clone();
    payload
        .summary
        .durable_references
        .retain(|fact| fact.stable_key != "semantic_fold_summary.v1");
    payload == deterministic.projection_payload
        && candidate.base == deterministic.base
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
    let expected = input
        .goal
        .iter()
        .chain(fact_sections.into_iter().flatten())
        .map(|fact| fact.stable_key.as_str())
        .chain(
            input
                .durable_references
                .iter()
                .map(|reference| reference.stable_key.as_str()),
        )
        .collect::<std::collections::BTreeSet<_>>();
    // A ranked index may reorder authorized citations. All assertions and
    // source ranges remain exclusively in the deterministic sections.
    let Some(citations) = summary.strip_prefix("References ") else {
        return false;
    };
    let mut seen = std::collections::BTreeSet::new();
    for token in citations.split_whitespace() {
        let Some(key) = token
            .strip_prefix("[fact:")
            .and_then(|s| s.strip_suffix(']'))
        else {
            return false;
        };
        if !expected.contains(key) || !seen.insert(key) {
            return false;
        }
    }
    !seen.is_empty() && seen == expected
}

fn is_payload_shaped(value: &str) -> bool {
    (value.starts_with('{') && value.ends_with('}'))
        || (value.starts_with('[') && value.ends_with(']'))
}
