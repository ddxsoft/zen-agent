use zen_agent_domain::{
    ContextBudgetEnvelope, ContextCandidate, ContextCandidateId, ContextDecisionKind,
    ContextDecisionReason, ContextOrigin, ContextPlanningError, ContextSectionPriority,
    ContextSourceKind, ContextTrimStrategy, GlobalBudgetPlanInput,
};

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
    estimate_mismatch.estimated_units = 3;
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
