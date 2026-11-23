use zen_agent_domain::ContextBudgetEnvelope;

#[test]
fn final_guard_units_only_matrix_is_deterministic() {
    let cases = [
        (99, 100, 0, 0, "safe", "within_hard_limit"),
        (100, 100, 7, 0, "safe", "within_hard_limit"),
        (
            101,
            100,
            1,
            0,
            "continue_reduction",
            "reduction_still_available",
        ),
        (
            101,
            100,
            0,
            0,
            "context_exhausted",
            "final_hard_limit_exceeded",
        ),
        (
            101,
            100,
            0,
            3,
            "context_exhausted",
            "final_hard_limit_exceeded",
        ),
        (
            101,
            100,
            0,
            1,
            "context_exhausted",
            "final_hard_limit_exceeded",
        ),
        (
            u32::MAX,
            u32::MAX,
            u32::MAX,
            u32::MAX,
            "safe",
            "within_hard_limit",
        ),
        (
            u32::MAX,
            u32::MAX - 1,
            0,
            u32::MAX,
            "context_exhausted",
            "final_hard_limit_exceeded",
        ),
    ];

    for (used, hard, remaining, degraded, state, reason) in cases {
        let decision = zen_agent_app::evaluate_final_hard_limit_for_test(
            used,
            envelope(hard),
            remaining,
            degraded,
        );
        assert_eq!(decision.state, state);
        assert_eq!(decision.reason, reason);
        assert_eq!(decision.estimated_input_units, used);
        assert_eq!(decision.hard_input_limit_units, hard);
        assert_eq!(decision.remaining_reducible_stage_count, remaining);
        assert_eq!(decision.degraded_stage_count, degraded);
    }
}

#[test]
fn final_guard_source_does_not_use_percent_thresholds() {
    let source = include_str!("../../zen-agent-context/src/final_guard.rs");
    let final_guard = source
        .split("pub fn evaluate_final_hard_limit")
        .nth(1)
        .and_then(|tail| tail.split("pub struct FinalGuardTestOutcome").next())
        .expect("pure final hard-limit guard function");
    for forbidden in [
        "hard_limit_percent",
        "compaction_trigger_percent",
        "utilization_percent",
    ] {
        assert!(
            !final_guard.contains(forbidden),
            "final hard-limit guard must be units-only: {forbidden}"
        );
    }
}

fn envelope(hard_input_limit_units: u32) -> ContextBudgetEnvelope {
    ContextBudgetEnvelope {
        provider_window_units: u32::MAX,
        effective_window_units: u32::MAX,
        requested_output_units: 0,
        output_reserve_units: 0,
        provider_input_capacity_units: u32::MAX,
        tool_schema_reserve_units: 0,
        protocol_overhead_units: 0,
        safety_margin_units: 0,
        hard_input_limit_units,
        candidate_capacity_units: hard_input_limit_units,
        soft_trigger_units: hard_input_limit_units.saturating_sub(1),
        estimator_revision: 1,
        degraded_reason: None,
    }
}
