#[path = "support/context_trim_allocations.rs"]
mod context_trim_allocations;

use zen_agent_context::context_planning::{
    estimator::{
        CalibratedContextUnitEstimator, CharFallbackContextUnitEstimator, ContextUnitEstimate,
        ContextUnitEstimator,
    },
    planner::plan_context_with_estimator,
};
use zen_agent_domain::{
    ContextBudgetEnvelope, ContextCandidate, ContextCandidateId, ContextDecisionKind,
    ContextDecisionReason, ContextOrigin, ContextPlanningError, ContextSectionPriority,
    ContextSourceKind, ContextTrimStrategy, GlobalBudgetPlanInput,
};

use std::collections::BTreeSet;

fn envelope(candidate_capacity_units: u32, protocol_overhead_units: u32) -> ContextBudgetEnvelope {
    ContextBudgetEnvelope {
        provider_window_units: 1_000,
        effective_window_units: 1_000,
        requested_output_units: 100,
        output_reserve_units: 100,
        provider_input_capacity_units: 900,
        tool_schema_reserve_units: 0,
        protocol_overhead_units,
        safety_margin_units: 0,
        hard_input_limit_units: candidate_capacity_units + protocol_overhead_units,
        candidate_capacity_units,
        soft_trigger_units: 700,
        estimator_revision: 1,
        degraded_reason: None,
    }
}

fn candidate(
    id: &str,
    content: &str,
    source: ContextSourceKind,
    required: bool,
    trim_strategy: ContextTrimStrategy,
) -> ContextCandidate {
    ContextCandidate {
        id: ContextCandidateId::new(id).expect("fixture ID"),
        source,
        content: content.to_owned(),
        estimated_units: content.chars().count().div_ceil(4) as u32,
        rendered_bytes: content.len(),
        priority: ContextSectionPriority::Medium,
        min_units: 0,
        max_units: None,
        max_rendered_bytes: None,
        required,
        freshness: None,
        relevance_millis: None,
        origin: ContextOrigin {
            source_item_id: Some(format!("origin:{id}")),
            source_sequence_start: None,
            source_sequence_end: None,
        },
        trim_strategy,
    }
}

fn plan(
    candidates: Vec<ContextCandidate>,
    candidate_capacity_units: u32,
    protocol_overhead_units: u32,
) -> Result<zen_agent_domain::PromptAssemblyPlan, ContextPlanningError> {
    zen_agent_app::plan_context(GlobalBudgetPlanInput {
        envelope: envelope(candidate_capacity_units, protocol_overhead_units),
        candidates,
    })
}

#[test]
fn planner_rejects_duplicate_ids_and_unsupported_estimator_revision() {
    let duplicate = candidate(
        "duplicate",
        "abcd",
        ContextSourceKind::System,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    assert_eq!(
        plan(vec![duplicate.clone(), duplicate], 20, 1),
        Err(ContextPlanningError::DuplicateCandidateId {
            candidate_id: ContextCandidateId::new("duplicate").unwrap(),
        })
    );

    let mut input = GlobalBudgetPlanInput {
        envelope: envelope(20, 1),
        candidates: Vec::new(),
    };
    input.envelope.estimator_revision = 2;
    assert_eq!(
        zen_agent_app::plan_context(input),
        Err(ContextPlanningError::UnsupportedEstimatorRevision {
            envelope_revision: 2,
            planner_revision: 1,
        })
    );
}

#[test]
fn planner_rejects_invalid_required_and_traces_all_invalid_optional_shapes() {
    let required = candidate(
        "required-empty",
        "",
        ContextSourceKind::System,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    assert_eq!(
        plan(vec![required], 20, 1),
        Err(ContextPlanningError::InvalidRequiredCandidate {
            candidate_id: ContextCandidateId::new("required-empty").unwrap(),
            reason: "empty_content".to_owned(),
        })
    );

    let mut invalid = Vec::new();
    invalid.push(candidate(
        "optional-empty",
        "",
        ContextSourceKind::Memory,
        false,
        ContextTrimStrategy::LowestValueFirst,
    ));
    let mut rendered_mismatch = candidate(
        "rendered-mismatch",
        "abcd",
        ContextSourceKind::Knowledge,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    rendered_mismatch.rendered_bytes = 3;
    invalid.push(rendered_mismatch);
    let mut estimate_mismatch = candidate(
        "estimate-mismatch",
        "abcdefgh",
        ContextSourceKind::Profile,
        false,
        ContextTrimStrategy::TailOrItemTrim,
    );
    estimate_mismatch.estimated_units = 1;
    invalid.push(estimate_mismatch);
    let mut structured_too_small = candidate(
        "structured-too-small",
        "abcdefgh",
        ContextSourceKind::Replay,
        false,
        ContextTrimStrategy::OldestFrameFirst,
    );
    structured_too_small.estimated_units = 1;
    invalid.push(structured_too_small);
    let mut min_above_max = candidate(
        "min-above-max",
        "abcdefgh",
        ContextSourceKind::Skill,
        false,
        ContextTrimStrategy::TailOrItemTrim,
    );
    min_above_max.min_units = 3;
    min_above_max.max_units = Some(2);
    invalid.push(min_above_max);
    let mut incomplete_origin = candidate(
        "incomplete-origin",
        "abcd",
        ContextSourceKind::Memory,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    incomplete_origin.origin.source_sequence_start = Some(1);
    invalid.push(incomplete_origin);
    let mut reversed_origin = candidate(
        "reversed-origin",
        "abcd",
        ContextSourceKind::Memory,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    reversed_origin.origin.source_sequence_start = Some(2);
    reversed_origin.origin.source_sequence_end = Some(1);
    invalid.push(reversed_origin);
    let mut invalid_relevance = candidate(
        "invalid-relevance",
        "abcd",
        ContextSourceKind::Knowledge,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    invalid_relevance.relevance_millis = Some(1_001);
    invalid.push(invalid_relevance);

    let plan = plan(invalid, 100, 3).expect("optional validation failures are traced");
    assert!(plan.selected.is_empty());
    assert_eq!(plan.decisions.len(), 8);
    assert!(plan
        .decisions
        .iter()
        .all(|decision| decision.kind == ContextDecisionKind::Rejected));
}

#[test]
fn planner_applies_explicit_byte_then_unit_caps_and_reestimates_utf8_safely() {
    let mut required = candidate(
        "capped",
        "abcd\nefgh\nijkl",
        ContextSourceKind::SessionProjection,
        true,
        ContextTrimStrategy::StructuredTrim,
    );
    required.max_rendered_bytes = Some(10);
    required.max_units = Some(2);

    let plan = plan(vec![required], 20, 1).expect("trimmable required candidate fits caps");
    assert_eq!(plan.selected.len(), 1);
    assert_eq!(plan.selected[0].rendered_content, "abcd\n");
    assert_eq!(plan.selected[0].selected_units, 2);
    assert_eq!(
        plan.decisions
            .iter()
            .map(|decision| (decision.kind, decision.reason))
            .collect::<Vec<_>>(),
        vec![
            (
                ContextDecisionKind::Trimmed,
                ContextDecisionReason::ExplicitByteCap
            ),
            (
                ContextDecisionKind::Trimmed,
                ContextDecisionReason::ExplicitUnitCap
            ),
            (
                ContextDecisionKind::Protected,
                ContextDecisionReason::RequiredCandidate
            ),
        ]
    );
}

#[test]
fn planner_applies_indivisible_cap_semantics_for_optional_and_required_candidates() {
    let mut optional = candidate(
        "optional-tool",
        "tool-schema",
        ContextSourceKind::ToolSchema,
        false,
        ContextTrimStrategy::DropUnusedToolsThenReject,
    );
    optional.max_units = Some(1);
    let optional_plan = plan(vec![optional], 20, 1).expect("optional indivisible item is dropped");
    assert!(optional_plan.selected.is_empty());
    assert_eq!(
        optional_plan.decisions[0].kind,
        ContextDecisionKind::Dropped
    );
    assert_eq!(
        optional_plan.decisions[0].reason,
        ContextDecisionReason::ExplicitUnitCap
    );

    let mut required = candidate(
        "required-user",
        "current user payload",
        ContextSourceKind::CurrentUser,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    required.max_rendered_bytes = Some(4);
    assert_eq!(
        plan(vec![required], 20, 1),
        Err(ContextPlanningError::InvalidRequiredCandidate {
            candidate_id: ContextCandidateId::new("required-user").unwrap(),
            reason: "explicit_byte_cap".to_owned(),
        })
    );
}

#[test]
fn planner_protects_required_candidates_and_counts_protocol_overhead_once() {
    let first = candidate(
        "system",
        "abcdefgh",
        ContextSourceKind::System,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    let second = candidate(
        "current-user",
        "ijklmnop",
        ContextSourceKind::CurrentUser,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    let plan = plan(vec![second, first], 10, 3).expect("required candidates fit");

    assert_eq!(plan.selected.len(), 2);
    assert_eq!(plan.estimated_input_units, 7);
    assert_eq!(plan.remaining_units, 6);
    assert_eq!(
        plan.decisions
            .iter()
            .filter(|decision| decision.reason == ContextDecisionReason::RequiredCandidate)
            .count(),
        2
    );
}

#[test]
fn planner_protects_candidate_capacity_even_when_required_total_is_below_hard_limit() {
    let required = candidate(
        "required",
        "abcdefghijkl",
        ContextSourceKind::System,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    let mut constrained = envelope(2, 98);
    constrained.hard_input_limit_units = 100;
    assert_eq!(
        zen_agent_app::plan_context(GlobalBudgetPlanInput {
            envelope: constrained,
            candidates: vec![required],
        }),
        Err(ContextPlanningError::CriticalInputExceedsBudget {
            required_units: 3,
            candidate_capacity_units: 2,
        })
    );
}

// Keep the old eager algorithm strictly on short, synthetic fixtures.
fn reference_trims(text: &str, strategy: ContextTrimStrategy) -> Vec<String> {
    use ContextTrimStrategy::*;
    let lines: Vec<_> = text.split_inclusive('\n').collect();
    assert!(lines.len() <= 8);
    match strategy {
        OldestFrameFirst => (1..lines.len()).map(|i| lines[i..].concat()).collect(),
        StructuredTrim | TailOrItemTrim | LowestValueFirst => (1..lines.len())
            .rev()
            .map(|i| lines[..i].concat())
            .collect(),
        RejectIfOversized | DropUnusedToolsThenReject => vec![],
    }
}

struct NonMonotonic;

impl ContextUnitEstimator for NonMonotonic {
    fn revision(&self) -> u16 {
        1
    }

    fn estimate_text(&self, text: &str) -> u32 {
        if text.len() == 8 {
            1
        } else {
            text.len() as u32
        }
    }

    fn upper_bound_for_bytes(&self, bytes: usize) -> u32 {
        bytes as u32
    }

    fn estimate_request(
        &self,
        _: &zen_agent_domain::ChatCompletionRequest,
        _: u32,
    ) -> ContextUnitEstimate {
        unreachable!("the planner only measures text")
    }
}

fn compare_short_trims() {
    use ContextTrimStrategy::*;
    let base = CharFallbackContextUnitEstimator;
    let custom = CalibratedContextUnitEstimator::new(NonMonotonic, 1_500);
    for strategy in [
        OldestFrameFirst,
        StructuredTrim,
        TailOrItemTrim,
        LowestValueFirst,
        RejectIfOversized,
        DropUnusedToolsThenReject,
    ] {
        for text in [
            "\n\n甲\r\n尾",
            "中\r\n\n文\n",
            "one line\n",
            "a\nb\nc\nd\ne\n",
        ] {
            let trims = reference_trims(text, strategy);
            for estimator in [&base as &dyn ContextUnitEstimator, &custom] {
                let item = candidate("trim", text, ContextSourceKind::Memory, false, strategy);
                let before = estimator.estimate_text(text);
                for cap in 0..before {
                    let expected = trims.iter().find(|s| estimator.estimate_text(s) <= cap);
                    let mut item = item.clone();
                    item.estimated_units = before;
                    let actual = plan_context_with_estimator(
                        GlobalBudgetPlanInput {
                            envelope: envelope(cap, 0),
                            candidates: vec![item],
                        },
                        estimator,
                    )
                    .unwrap();
                    let after = expected.map_or(0, |s| estimator.estimate_text(s));
                    let kind = if expected.is_some() {
                        ContextDecisionKind::Trimmed
                    } else {
                        ContextDecisionKind::Dropped
                    };
                    assert_eq!(
                        actual.selected.first().map(|s| &s.rendered_content),
                        expected
                    );
                    assert_eq!(actual.estimated_input_units, after);
                    assert_eq!(actual.decisions.len(), 1);
                    let decision = &actual.decisions[0];
                    assert_eq!(
                        (decision.kind, decision.reason),
                        (kind, ContextDecisionReason::BudgetExhausted)
                    );
                    assert_eq!(
                        (decision.before_units, decision.after_units),
                        (before, after)
                    );
                }
            }
        }
    }
}

fn compare_fixed_costs() {
    use zen_agent_context::prompt_sections::LOADED_SKILL_BLOCKS_HEADER as HEADER;
    use ContextTrimStrategy::*;

    // One raw unit of tool metadata must survive all three trims, before calibration.
    let estimator = CalibratedContextUnitEstimator::new(CharFallbackContextUnitEstimator, 1_500);
    let mut tool = candidate(
        "tool",
        "aaaa\nbbbb\ncccc\ndddd",
        ContextSourceKind::Replay,
        false,
        OldestFrameFirst,
    );
    tool.estimated_units = estimator.effective_units(tool.estimated_units + 1);
    tool.max_rendered_bytes = Some(14);
    tool.max_units = Some(6);
    let actual = plan_context_with_estimator(
        GlobalBudgetPlanInput {
            envelope: envelope(3, 0),
            candidates: vec![tool],
        },
        &estimator,
    )
    .unwrap();
    assert_eq!(actual.selected[0].rendered_content, "dddd");
    assert_eq!(
        actual
            .decisions
            .iter()
            .map(|d| (d.before_units, d.after_units))
            .collect::<Vec<_>>(),
        [(9, 8), (8, 6), (6, 3)]
    );

    // A legacy skill body is indivisible. A later attachment inherits the shared header.
    let skill =
        |id: &str, body: &str| candidate(id, body, ContextSourceKind::Skill, false, TailOrItemTrim);
    let legacy = skill("section:skill", &format!("{HEADER}- body\n- keep whole\n"));
    let next = skill("section:skill:attachment:00000001", "- next\n");
    let expected = format!("{HEADER}{}", next.content);
    let units = CharFallbackContextUnitEstimator.estimate_text(&expected);
    let actual = plan(vec![legacy, next], units, 0).unwrap();
    assert_eq!(actual.selected.len(), 1);
    assert_eq!(actual.selected[0].rendered_content, expected);
    assert_eq!(actual.remaining_units, 0);
}

fn trim_peak(lines: usize) -> u64 {
    let row = format!("{}\n", "x".repeat(99));
    let item = candidate(
        "long",
        &row.repeat(lines),
        ContextSourceKind::Memory,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    // Fixed 100-byte output. Allocate the input outside the measured interval.
    let input = GlobalBudgetPlanInput {
        envelope: envelope(25, 0),
        candidates: vec![item],
    };
    let start = std::time::Instant::now();
    let (actual, peak) =
        context_trim_allocations::peak_growth(|| zen_agent_app::plan_context(input).unwrap());
    let elapsed = start.elapsed();
    assert_eq!(actual.selected[0].rendered_content, row);
    let rss = context_trim_allocations::process_peak_bytes();
    println!("lines={lines} planner_peak_growth_bytes={peak} elapsed={elapsed:?} process_peak_bytes={rss:?}");
    peak
}

#[test]
fn lazy_trim_matches_reference() {
    compare_short_trims();
    compare_fixed_costs();
    // Stop before allocating gigabytes if eager candidate materialization returns.
    let guard = trim_peak(128);
    assert!(guard < 128 * 100, "eager trim allocations: {guard} bytes");
    let [small, medium, large] = [1_000, 5_000, 10_000].map(trim_peak);
    assert!(small > 0 && medium > 0);
    assert!(u128::from(large) * 2 <= u128::from(medium) * 5);
}

fn optional_candidate(id: &str, units: u32, priority: ContextSectionPriority) -> ContextCandidate {
    let mut candidate = candidate(
        id,
        &"x".repeat(units as usize * 4),
        ContextSourceKind::Memory,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    candidate.priority = priority;
    candidate
}

fn permutations<T: Clone>(values: &[T]) -> Vec<Vec<T>> {
    if values.is_empty() {
        return vec![Vec::new()];
    }
    let mut output = Vec::new();
    for index in 0..values.len() {
        let mut rest = values.to_vec();
        let head = rest.remove(index);
        for mut tail in permutations(&rest) {
            let mut permutation = vec![head.clone()];
            permutation.append(&mut tail);
            output.push(permutation);
        }
    }
    output
}

fn selected_ids(plan: &zen_agent_domain::PromptAssemblyPlan) -> BTreeSet<String> {
    plan.selected
        .iter()
        .map(|item| item.candidate_id.as_str().to_owned())
        .collect()
}

#[test]
fn planner_optional_selection_is_permutation_and_repeat_deterministic() {
    let fixture = vec![
        optional_candidate("d", 1, ContextSectionPriority::Medium),
        optional_candidate("b", 1, ContextSectionPriority::Medium),
        optional_candidate("a", 1, ContextSectionPriority::Medium),
        optional_candidate("c", 1, ContextSectionPriority::Medium),
    ];
    let expected = plan(fixture.clone(), 2, 0).expect("baseline optional plan");
    assert_eq!(
        selected_ids(&expected),
        BTreeSet::from(["a".to_owned(), "b".to_owned()])
    );
    let expected_bytes = serde_json::to_vec(&expected).expect("serialize baseline plan");

    for permutation in permutations(&fixture) {
        let actual = plan(permutation, 2, 0).expect("permutation plan");
        assert_eq!(actual, expected);
        assert_eq!(serde_json::to_vec(&actual).unwrap(), expected_bytes);
    }
    for _ in 0..100 {
        let actual = plan(fixture.clone(), 2, 0).expect("repeat plan");
        assert_eq!(serde_json::to_vec(&actual).unwrap(), expected_bytes);
    }
}

#[test]
fn planner_optional_selection_uses_priority_relevance_freshness_then_id() {
    let mut critical = optional_candidate("critical", 1, ContextSectionPriority::Critical);
    critical.relevance_millis = Some(1);
    let mut high = optional_candidate("high", 1, ContextSectionPriority::High);
    high.relevance_millis = Some(1);
    let mut medium = optional_candidate("medium", 1, ContextSectionPriority::Medium);
    medium.relevance_millis = Some(1_000);
    let low = optional_candidate("low", 1, ContextSectionPriority::Low);
    let priority_plan = plan(vec![low, medium, high, critical], 2, 0).unwrap();
    assert_eq!(
        selected_ids(&priority_plan),
        BTreeSet::from(["critical".to_owned(), "high".to_owned()])
    );

    let mut relevance_winner = optional_candidate("relevance", 1, ContextSectionPriority::High);
    relevance_winner.relevance_millis = Some(900);
    relevance_winner.freshness = Some(1);
    let mut freshness_loser =
        optional_candidate("freshness-loser", 1, ContextSectionPriority::High);
    freshness_loser.relevance_millis = Some(800);
    freshness_loser.freshness = Some(100);
    assert_eq!(
        selected_ids(&plan(vec![freshness_loser, relevance_winner], 1, 0).unwrap()),
        BTreeSet::from(["relevance".to_owned()])
    );

    let mut fresh = optional_candidate("fresh", 1, ContextSectionPriority::High);
    fresh.relevance_millis = Some(500);
    fresh.freshness = Some(2);
    let mut stale = optional_candidate("stale", 1, ContextSectionPriority::High);
    stale.relevance_millis = Some(500);
    stale.freshness = Some(1);
    assert_eq!(
        selected_ids(&plan(vec![stale, fresh], 1, 0).unwrap()),
        BTreeSet::from(["fresh".to_owned()])
    );
}

#[test]
fn planner_optional_budget_growth_is_monotonic_and_never_silently_drops_required() {
    let required = candidate(
        "required",
        "xxxx",
        ContextSourceKind::System,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    let fixture = vec![
        required,
        optional_candidate("high", 1, ContextSectionPriority::High),
        optional_candidate("medium", 1, ContextSectionPriority::Medium),
        optional_candidate("low", 1, ContextSectionPriority::Low),
    ];
    let mut previous_optional = BTreeSet::new();
    for budget in 0..=12 {
        match plan(fixture.clone(), budget, 0) {
            Err(ContextPlanningError::CriticalInputExceedsBudget { .. }) if budget == 0 => {}
            Ok(plan) => {
                let ids = selected_ids(&plan);
                assert!(ids.contains("required"));
                let current_optional = ids
                    .into_iter()
                    .filter(|id| id != "required")
                    .collect::<BTreeSet<_>>();
                assert!(previous_optional.is_subset(&current_optional));
                previous_optional = current_optional;
            }
            other => panic!("unexpected result for budget {budget}: {other:?}"),
        }
    }
    assert_eq!(
        previous_optional,
        BTreeSet::from(["high".to_owned(), "medium".to_owned(), "low".to_owned()])
    );
}

#[test]
fn planner_optional_minima_are_whole_item_and_permutation_insensitive() {
    let mut trimmable = candidate(
        "trimmable",
        "aaaa\nbbbb\n",
        ContextSourceKind::Memory,
        false,
        ContextTrimStrategy::LowestValueFirst,
    );
    trimmable.min_units = 2;
    let dropped = plan(vec![trimmable.clone()], 1, 0).unwrap();
    assert!(dropped.selected.is_empty());
    assert_eq!(
        dropped.decisions[0].reason,
        ContextDecisionReason::MinimumAllocationUnsatisfied
    );
    let trimmed = plan(vec![trimmable], 2, 0).unwrap();
    assert_eq!(trimmed.selected[0].selected_units, 2);
    assert_eq!(trimmed.selected[0].rendered_content, "aaaa\n");

    let mut first = optional_candidate("a", 2, ContextSectionPriority::High);
    first.min_units = 2;
    let mut second = optional_candidate("b", 2, ContextSectionPriority::High);
    second.min_units = 2;
    let expected = plan(vec![first.clone(), second.clone()], 3, 0).unwrap();
    let permuted = plan(vec![second, first], 3, 0).unwrap();
    assert_eq!(expected, permuted);
    assert_eq!(selected_ids(&expected), BTreeSet::from(["a".to_owned()]));
    assert!(expected.decisions.iter().all(|decision| {
        !decision.reason.canonical_name().is_empty()
            && decision.reason == ContextDecisionReason::MinimumAllocationUnsatisfied
    }));
}

#[test]
fn planner_optional_render_order_uses_source_rank_not_value_order() {
    let mut knowledge = optional_candidate("knowledge", 1, ContextSectionPriority::Critical);
    knowledge.source = ContextSourceKind::Knowledge;
    let mut profile = optional_candidate("profile", 1, ContextSectionPriority::Low);
    profile.source = ContextSourceKind::Profile;

    let plan = plan(vec![knowledge, profile], 2, 0).unwrap();
    assert_eq!(
        plan.selected
            .iter()
            .map(|item| item.candidate_id.as_str())
            .collect::<Vec<_>>(),
        vec!["profile", "knowledge"]
    );
    assert!(plan
        .decisions
        .iter()
        .all(|decision| !decision.reason.canonical_name().is_empty()));
}

#[test]
fn planner_drops_unused_tool_schemas_that_do_not_fit_remaining_capacity() {
    let required = candidate(
        "message:current-user:000000",
        "abcd",
        ContextSourceKind::CurrentUser,
        true,
        ContextTrimStrategy::RejectIfOversized,
    );
    let mut alpha = candidate(
        "tool-schema:alpha",
        "abcdefgh",
        ContextSourceKind::ToolSchema,
        false,
        ContextTrimStrategy::DropUnusedToolsThenReject,
    );
    alpha.priority = ContextSectionPriority::Critical;
    let mut zeta = candidate(
        "tool-schema:zeta",
        "ijklmnop",
        ContextSourceKind::ToolSchema,
        false,
        ContextTrimStrategy::DropUnusedToolsThenReject,
    );
    zeta.priority = ContextSectionPriority::Critical;

    let plan = plan(vec![required, zeta, alpha], 3, 0)
        .expect("unused tool schemas must drop instead of fail closed");
    assert_eq!(
        plan.selected
            .iter()
            .map(|item| item.candidate_id.as_str())
            .collect::<Vec<_>>(),
        vec!["message:current-user:000000", "tool-schema:alpha"]
    );
    assert!(plan.decisions.iter().any(|decision| {
        decision.candidate_id.as_str() == "tool-schema:zeta"
            && decision.kind == ContextDecisionKind::Dropped
            && decision.reason == ContextDecisionReason::BudgetExhausted
    }));
}

#[test]
fn planner_rejects_when_in_use_tool_schema_alone_exceeds_capacity() {
    let in_use = candidate(
        "tool-schema:in-use",
        "abcdefghijkl",
        ContextSourceKind::ToolSchema,
        true,
        ContextTrimStrategy::DropUnusedToolsThenReject,
    );
    assert_eq!(
        plan(vec![in_use], 2, 0),
        Err(ContextPlanningError::CriticalInputExceedsBudget {
            required_units: 3,
            candidate_capacity_units: 2,
        })
    );
}
