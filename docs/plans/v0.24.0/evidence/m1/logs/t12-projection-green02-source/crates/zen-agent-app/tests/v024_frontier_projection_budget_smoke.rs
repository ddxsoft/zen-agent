use anyhow::Result;
use serde_json::json;
use zen_agent_app::{context_candidates_from_sections_for_test, ContextCandidateSectionTestInput};
use zen_agent_domain::{
    ContextBudgetEnvelope, ContextBudgetPolicy, ContextCandidate, ContextPlanningError,
    ContextSectionBudget, ContextSectionPriority, FrontierProjectionPayloadV1,
    GlobalBudgetPlanInput,
};

fn projection() -> Result<String> {
    let payload: FrontierProjectionPayloadV1 = serde_json::from_value(json!({
        "schema_version":1,"source_first_sequence_no":1,"source_last_sequence_no":3,
        "source_event_count":3,"summary":{"schema_version":1,"goal":[],
            "constraints":[{"stable_key":"quoted.constraints.original-user",
                "value":"User quotation: 只改 workspace/a，禁止网络。EARLY_RULE_A_NET_OFF",
                "source_range":{"start":1,"end":1}}],
            "decisions":[],"completed_work":[],"remaining_work":[],
            "material_tool_outcomes":[],"errors_and_risks":[],"durable_references":[]}
    }))?;
    payload.validate()?;
    Ok(format!(
        "\n\nZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
        serde_json::to_string(&payload)?
    ))
}

fn candidates(text: String, policy: ContextBudgetPolicy) -> Vec<ContextCandidate> {
    context_candidates_from_sections_for_test(
        vec![ContextCandidateSectionTestInput {
            kind: "compression".into(),
            content: text,
            source_item_id: Some("projection:compression".into()),
            source_sequence_start: Some(1),
            source_sequence_end: Some(3),
        }],
        policy,
    )
}

fn plan(
    candidates: Vec<ContextCandidate>,
    capacity: u32,
) -> std::result::Result<zen_agent_domain::PromptAssemblyPlan, ContextPlanningError> {
    zen_agent_app::plan_context(GlobalBudgetPlanInput {
        candidates,
        envelope: ContextBudgetEnvelope {
            provider_window_units: 1000,
            effective_window_units: 1000,
            requested_output_units: 100,
            output_reserve_units: 100,
            provider_input_capacity_units: 900,
            tool_schema_reserve_units: 0,
            protocol_overhead_units: 0,
            safety_margin_units: 0,
            hard_input_limit_units: capacity,
            candidate_capacity_units: capacity,
            soft_trigger_units: 700,
            estimator_revision: 1,
            degraded_reason: None,
        },
    })
}

#[test]
fn v024_t12_persisted_frontier_budget_preserves_whole_grounded_payload() -> Result<()> {
    let text = projection()?;
    let candidates = candidates(text.clone(), ContextBudgetPolicy::default());
    let units = candidates[0].estimated_units;
    let complete = plan(candidates.clone(), units).expect("complete payload fits exact capacity");
    assert_eq!(complete.selected.len(), 1);
    assert_eq!(complete.selected[0].rendered_content, text);
    assert!(
        matches!(
            plan(candidates, units - 1),
            Err(ContextPlanningError::CriticalInputExceedsBudget { .. })
        ),
        "capacity pressure must reject instead of keeping only the Frontier header"
    );
    Ok(())
}

#[test]
fn v024_t12_frontier_explicit_cap_cannot_remove_original_rules() -> Result<()> {
    let mut policy = ContextBudgetPolicy::default();
    policy.section_budgets = vec![ContextSectionBudget {
        kind: "compression".into(),
        priority: ContextSectionPriority::High,
        max_rendered_bytes: Some(60),
        max_context_units: None,
    }];
    assert!(
        matches!(
            plan(candidates(projection()?, policy), 800),
            Err(ContextPlanningError::InvalidRequiredCandidate { .. })
        ),
        "section cap must fail closed before a partial checkpoint can reach the provider"
    );
    Ok(())
}

#[test]
fn v024_t12_plain_or_invalid_projection_is_not_promoted_to_required() {
    for text in [
        "plain legacy summary\noptional details",
        "ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{}",
    ] {
        let c = candidates(text.into(), ContextBudgetPolicy::default());
        assert!(!c[0].required);
        assert!(plan(c, 10).is_ok());
    }
}
