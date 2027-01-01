use std::cmp::Reverse;

use zen_agent_domain::{
    ContextCandidate, ContextCandidateDecision, ContextDecisionKind, ContextDecisionReason,
    ContextPlanningError, ContextSourceKind, ContextTrimStrategy, GlobalBudgetPlanInput,
    PlannedContextItem, PromptAssemblyPlan,
};

use super::{
    candidate::source_render_rank,
    estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
};

pub fn plan_context(
    input: GlobalBudgetPlanInput,
) -> Result<PromptAssemblyPlan, ContextPlanningError> {
    plan_context_with_estimator(input, &CharFallbackContextUnitEstimator)
}

pub fn plan_context_with_estimator(
    mut input: GlobalBudgetPlanInput,
    estimator: &dyn ContextUnitEstimator,
) -> Result<PromptAssemblyPlan, ContextPlanningError> {
    if input.envelope.estimator_revision != estimator.revision() {
        return Err(ContextPlanningError::UnsupportedEstimatorRevision {
            envelope_revision: input.envelope.estimator_revision,
            planner_revision: estimator.revision(),
        });
    }

    input
        .candidates
        .sort_by(|left, right| left.id.cmp(&right.id));
    for pair in input.candidates.windows(2) {
        if pair[0].id == pair[1].id {
            return Err(ContextPlanningError::DuplicateCandidateId {
                candidate_id: pair[0].id.clone(),
            });
        }
    }

    let mut decisions = Vec::new();
    let mut selected_candidates = Vec::new();
    let mut optional = Vec::new();
    for candidate in input.candidates {
        if let Some(reason) = validate_candidate(&candidate, estimator) {
            if candidate.required {
                return Err(ContextPlanningError::InvalidRequiredCandidate {
                    candidate_id: candidate.id,
                    reason: reason.to_owned(),
                });
            }
            decisions.push(ContextCandidateDecision {
                candidate_id: candidate.id,
                kind: ContextDecisionKind::Rejected,
                reason: ContextDecisionReason::MinimumAllocationUnsatisfied,
                before_units: candidate.estimated_units,
                after_units: 0,
            });
            continue;
        }

        let Some(candidate) = apply_explicit_caps(candidate, estimator, &mut decisions)? else {
            continue;
        };
        if candidate.estimated_units < candidate.min_units {
            if candidate.required {
                return Err(ContextPlanningError::InvalidRequiredCandidate {
                    candidate_id: candidate.id,
                    reason: ContextDecisionReason::MinimumAllocationUnsatisfied
                        .canonical_name()
                        .to_owned(),
                });
            }
            decisions.push(ContextCandidateDecision {
                candidate_id: candidate.id,
                kind: ContextDecisionKind::Rejected,
                reason: ContextDecisionReason::MinimumAllocationUnsatisfied,
                before_units: candidate.estimated_units,
                after_units: 0,
            });
            continue;
        }
        if candidate.required {
            decisions.push(ContextCandidateDecision {
                candidate_id: candidate.id.clone(),
                kind: ContextDecisionKind::Protected,
                reason: ContextDecisionReason::RequiredCandidate,
                before_units: candidate.estimated_units,
                after_units: candidate.estimated_units,
            });
            selected_candidates.push(candidate);
        } else {
            optional.push(candidate);
        }
    }

    let required_units_u64 = selected_candidates
        .iter()
        .try_fold(0_u64, |total, candidate| {
            total
                .checked_add(u64::from(candidate.estimated_units))
                .ok_or(ContextPlanningError::ArithmeticOverflow)
        })?;
    let required_units =
        u32::try_from(required_units_u64).map_err(|_| ContextPlanningError::ArithmeticOverflow)?;
    if required_units > input.envelope.candidate_capacity_units {
        return Err(ContextPlanningError::CriticalInputExceedsBudget {
            required_units,
            candidate_capacity_units: input.envelope.candidate_capacity_units,
        });
    }

    let mut remaining_units = input
        .envelope
        .candidate_capacity_units
        .checked_sub(required_units)
        .ok_or(ContextPlanningError::ArithmeticOverflow)?;
    optional.sort_by_key(|candidate| {
        (
            Reverse(priority_rank(candidate.priority)),
            Reverse(candidate.relevance_millis.unwrap_or(0)),
            Reverse(candidate.freshness.unwrap_or(i64::MIN)),
            candidate.id.clone(),
        )
    });
    let mut has_skill_header = false;
    for mut candidate in optional {
        let is_attachment = candidate.source == ContextSourceKind::Skill
            && crate::prompt_sections::skill_attachment_ordinal(candidate.id.as_str()).is_some();
        // The first section-level survivor carries the shared header. If it
        // cannot fit here, move that cost to the next whole attachment.
        if is_attachment && !has_skill_header {
            let header = crate::prompt_sections::LOADED_SKILL_BLOCKS_HEADER;
            if !candidate.content.starts_with(header) {
                let overhead = candidate
                    .estimated_units
                    .checked_sub(estimator.estimate_text(&candidate.content))
                    .ok_or(ContextPlanningError::ArithmeticOverflow)?;
                candidate.content.insert_str(0, header);
                candidate.rendered_bytes = candidate.content.len();
                candidate.estimated_units = overhead
                    .checked_add(estimator.estimate_text(&candidate.content))
                    .ok_or(ContextPlanningError::ArithmeticOverflow)?;
                let Some(admitted) = apply_explicit_caps(candidate, estimator, &mut decisions)?
                else {
                    continue;
                };
                candidate = admitted;
            }
        }
        if candidate.min_units > 0 && remaining_units < candidate.min_units {
            decisions.push(optional_drop_decision(
                candidate,
                ContextDecisionReason::MinimumAllocationUnsatisfied,
            ));
            continue;
        }
        if candidate.estimated_units <= remaining_units {
            has_skill_header |= is_attachment;
            remaining_units = remaining_units
                .checked_sub(candidate.estimated_units)
                .ok_or(ContextPlanningError::ArithmeticOverflow)?;
            selected_candidates.push(candidate);
            continue;
        }

        let before_units = candidate.estimated_units;
        let trimmed = trim_candidate(&candidate, estimator, |_, units| units <= remaining_units)?;
        match trimmed {
            Some((content, estimated_units)) if estimated_units >= candidate.min_units => {
                candidate.content = content;
                candidate.rendered_bytes = candidate.content.len();
                candidate.estimated_units = estimated_units;
                remaining_units = remaining_units
                    .checked_sub(estimated_units)
                    .ok_or(ContextPlanningError::ArithmeticOverflow)?;
                decisions.push(ContextCandidateDecision {
                    candidate_id: candidate.id.clone(),
                    kind: ContextDecisionKind::Trimmed,
                    reason: ContextDecisionReason::BudgetExhausted,
                    before_units,
                    after_units: estimated_units,
                });
                selected_candidates.push(candidate);
            }
            Some(_) => decisions.push(optional_drop_decision(
                candidate,
                ContextDecisionReason::MinimumAllocationUnsatisfied,
            )),
            None => decisions.push(optional_drop_decision(
                candidate,
                ContextDecisionReason::BudgetExhausted,
            )),
        }
    }

    selected_candidates.sort_by(|left, right| {
        (source_render_rank(left.source), &left.id)
            .cmp(&(source_render_rank(right.source), &right.id))
    });
    let selected = selected_candidates
        .into_iter()
        .enumerate()
        .map(|(index, candidate)| {
            let render_order =
                u16::try_from(index).map_err(|_| ContextPlanningError::ArithmeticOverflow)?;
            Ok(PlannedContextItem {
                candidate_id: candidate.id,
                source: candidate.source,
                rendered_content: candidate.content,
                selected_units: candidate.estimated_units,
                render_order,
            })
        })
        .collect::<Result<Vec<_>, ContextPlanningError>>()?;
    let selected_candidate_units = input
        .envelope
        .candidate_capacity_units
        .checked_sub(remaining_units)
        .ok_or(ContextPlanningError::ArithmeticOverflow)?;
    let estimated_input_units = selected_candidate_units
        .checked_add(input.envelope.protocol_overhead_units)
        .ok_or(ContextPlanningError::ArithmeticOverflow)?;

    Ok(PromptAssemblyPlan {
        selected,
        decisions,
        estimated_input_units,
        remaining_units,
        requires_reduction: estimated_input_units > input.envelope.soft_trigger_units,
    })
}

fn priority_rank(priority: zen_agent_domain::ContextSectionPriority) -> u8 {
    match priority {
        zen_agent_domain::ContextSectionPriority::Critical => 4,
        zen_agent_domain::ContextSectionPriority::High => 3,
        zen_agent_domain::ContextSectionPriority::Medium => 2,
        zen_agent_domain::ContextSectionPriority::Low => 1,
    }
}

fn optional_drop_decision(
    candidate: ContextCandidate,
    reason: ContextDecisionReason,
) -> ContextCandidateDecision {
    ContextCandidateDecision {
        candidate_id: candidate.id,
        kind: ContextDecisionKind::Dropped,
        reason,
        before_units: candidate.estimated_units,
        after_units: 0,
    }
}

fn validate_candidate(
    candidate: &ContextCandidate,
    estimator: &dyn ContextUnitEstimator,
) -> Option<&'static str> {
    let structured_message = is_structured_message_source(candidate.source);
    if candidate.content.is_empty() && !(structured_message && candidate.estimated_units > 0) {
        return Some("empty_content");
    }
    if candidate.rendered_bytes != candidate.content.len() {
        return Some("rendered_bytes_mismatch");
    }
    let content_units = estimator.estimate_text(&candidate.content);
    // Only structured messages have a fixed cost outside rendered content.
    if candidate.estimated_units < content_units
        || (!structured_message && candidate.estimated_units != content_units)
    {
        return Some("estimated_units_mismatch");
    }
    if candidate
        .max_units
        .is_some_and(|max_units| candidate.min_units > max_units)
    {
        return Some("minimum_exceeds_maximum");
    }
    match (
        candidate.origin.source_sequence_start,
        candidate.origin.source_sequence_end,
    ) {
        (None, None) => {}
        (Some(start), Some(end)) if start <= end => {}
        (Some(_), Some(_)) => return Some("origin_range_reversed"),
        _ => return Some("origin_range_incomplete"),
    }
    if candidate
        .relevance_millis
        .is_some_and(|relevance| relevance > 1_000)
    {
        return Some("relevance_out_of_range");
    }
    None
}

fn apply_explicit_caps(
    mut candidate: ContextCandidate,
    estimator: &dyn ContextUnitEstimator,
    decisions: &mut Vec<ContextCandidateDecision>,
) -> Result<Option<ContextCandidate>, ContextPlanningError> {
    if let Some(max_bytes) = candidate.max_rendered_bytes {
        if candidate.rendered_bytes > max_bytes {
            let before_units = candidate.estimated_units;
            let Some((content, estimated_units)) =
                trim_candidate(&candidate, estimator, |content, _| {
                    content.len() <= max_bytes
                })?
            else {
                return reject_indivisible(
                    candidate,
                    ContextDecisionReason::ExplicitByteCap,
                    decisions,
                );
            };
            candidate.content = content;
            candidate.rendered_bytes = candidate.content.len();
            candidate.estimated_units = estimated_units;
            decisions.push(ContextCandidateDecision {
                candidate_id: candidate.id.clone(),
                kind: ContextDecisionKind::Trimmed,
                reason: ContextDecisionReason::ExplicitByteCap,
                before_units,
                after_units: candidate.estimated_units,
            });
        }
    }
    if let Some(max_units) = candidate.max_units {
        if candidate.estimated_units > max_units {
            let before_units = candidate.estimated_units;
            let Some((content, estimated_units)) =
                trim_candidate(&candidate, estimator, |_, units| units <= max_units)?
            else {
                return reject_indivisible(
                    candidate,
                    ContextDecisionReason::ExplicitUnitCap,
                    decisions,
                );
            };
            candidate.content = content;
            candidate.rendered_bytes = candidate.content.len();
            candidate.estimated_units = estimated_units;
            decisions.push(ContextCandidateDecision {
                candidate_id: candidate.id.clone(),
                kind: ContextDecisionKind::Trimmed,
                reason: ContextDecisionReason::ExplicitUnitCap,
                before_units,
                after_units: candidate.estimated_units,
            });
        }
    }
    Ok(Some(candidate))
}

fn reject_indivisible(
    candidate: ContextCandidate,
    reason: ContextDecisionReason,
    decisions: &mut Vec<ContextCandidateDecision>,
) -> Result<Option<ContextCandidate>, ContextPlanningError> {
    if candidate.required {
        return Err(ContextPlanningError::InvalidRequiredCandidate {
            candidate_id: candidate.id,
            reason: reason.canonical_name().to_owned(),
        });
    }
    let kind = if candidate.trim_strategy == ContextTrimStrategy::DropUnusedToolsThenReject {
        ContextDecisionKind::Dropped
    } else {
        ContextDecisionKind::Rejected
    };
    decisions.push(ContextCandidateDecision {
        candidate_id: candidate.id,
        kind,
        reason,
        before_units: candidate.estimated_units,
        after_units: 0,
    });
    Ok(None)
}

fn trim_candidate(
    candidate: &ContextCandidate,
    estimator: &dyn ContextUnitEstimator,
    fits: impl Fn(&str, u32) -> bool,
) -> Result<Option<(String, u32)>, ContextPlanningError> {
    let keep_tail = match candidate.trim_strategy {
        ContextTrimStrategy::OldestFrameFirst => true,
        ContextTrimStrategy::StructuredTrim
        | ContextTrimStrategy::TailOrItemTrim
        | ContextTrimStrategy::LowestValueFirst => false,
        ContextTrimStrategy::RejectIfOversized | ContextTrimStrategy::DropUnusedToolsThenReject => {
            return Ok(None);
        }
    };
    // Legacy callers can still request line trimming for indivisible skills.
    if candidate.source == ContextSourceKind::Skill
        && !crate::prompt_sections::is_skill_index_section(candidate.id.as_str())
    {
        return Ok(None);
    }
    // The ratio is >= 1, so floor(ceil(raw * ratio) / ratio) recovers
    // the exact raw total unless saturated. Subtracting two rounded costs
    // would change the metadata charge when a trimmed line changes parity.
    let (base, total) = match estimator.calibration() {
        Some((base, ratio @ 1_000..)) => {
            let total = (u64::from(candidate.estimated_units) * 1_000 / u64::from(ratio)) as u32;
            if candidate.estimated_units == u32::MAX
                || estimator.effective_units(total) != candidate.estimated_units
            {
                return Err(ContextPlanningError::ArithmeticOverflow);
            }
            (base, total)
        }
        Some(_) => return Err(ContextPlanningError::ArithmeticOverflow),
        None => (estimator, candidate.estimated_units),
    };
    let fixed_metadata_units = if is_structured_message_source(candidate.source) {
        total
            .checked_sub(base.estimate_text(&candidate.content))
            .ok_or(ContextPlanningError::ArithmeticOverflow)?
    } else {
        0
    };
    // A cut follows a complete line, never the final byte. This preserves
    // CRLF, blank lines and an unterminated last line without rebuilding text.
    let text = candidate.content.as_str();
    let mut cuts = text
        .match_indices('\n')
        .map(|(offset, _)| offset + 1)
        .filter(|&cut| cut < text.len())
        .collect::<Vec<_>>();
    if !keep_tail {
        cuts.reverse();
    }

    // Search from longest to shortest. For unknown estimators probe in that
    // exact order. A monotonic estimate lets us bisect the remaining range.
    let monotonic = estimator.is_monotonic_for_trimming();
    let mut search = 0..cuts.len();
    let mut best = None;
    while !search.is_empty() {
        let index = if monotonic {
            search.start + search.len() / 2
        } else {
            search.start
        };
        let cut = cuts[index];
        let content = if keep_tail {
            &text[cut..]
        } else {
            &text[..cut]
        };
        let raw_units = fixed_metadata_units
            .checked_add(base.estimate_text(content))
            .ok_or(ContextPlanningError::ArithmeticOverflow)?;
        let estimated_units = estimator.effective_units(raw_units);
        if fits(content, estimated_units) {
            best = Some((content, estimated_units));
            search.end = index;
        } else {
            search.start = index + 1;
        }
    }
    Ok(best.map(|(content, units)| (content.to_owned(), units)))
}

fn is_structured_message_source(source: ContextSourceKind) -> bool {
    matches!(
        source,
        ContextSourceKind::Replay
            | ContextSourceKind::CurrentUser
            | ContextSourceKind::ActiveToolChain
    )
}

#[test]
fn legacy_skill_trim_strategy_preserves_whole_instructions_but_trims_index() {
    use super::candidate::{
        context_candidates_from_sections_for_test, ContextCandidateSectionTestInput,
    };
    use zen_agent_domain::{ContextBudgetEnvelope, ContextBudgetPolicy};

    let section = |kind: &str, content: &str| ContextCandidateSectionTestInput {
        kind: kind.into(),
        content: content.into(),
        source_item_id: None,
        source_sequence_start: None,
        source_sequence_end: None,
    };
    let mut candidates = context_candidates_from_sections_for_test(
        vec![
            section("skill", "- build\n- never publish"),
            section("skill_index", "- check\n- deploy"),
        ],
        ContextBudgetPolicy::default(),
    );
    // A legacy caller supplies a line-based strategy even for the body.
    candidates[0].trim_strategy = ContextTrimStrategy::TailOrItemTrim;
    let plan = plan_context(GlobalBudgetPlanInput {
        candidates,
        envelope: ContextBudgetEnvelope {
            provider_window_units: 10,
            effective_window_units: 10,
            requested_output_units: 8,
            output_reserve_units: 8,
            provider_input_capacity_units: 2,
            tool_schema_reserve_units: 0,
            protocol_overhead_units: 0,
            safety_margin_units: 0,
            hard_input_limit_units: 2,
            candidate_capacity_units: 2,
            soft_trigger_units: 1,
            estimator_revision: CharFallbackContextUnitEstimator.revision(),
            degraded_reason: None,
        },
    })
    .unwrap();
    assert_eq!(plan.selected.len(), 1);
    assert_eq!(
        plan.selected[0].candidate_id.as_str(),
        "section:skill_index"
    );
    assert_eq!(plan.selected[0].rendered_content, "- check\n");
}
