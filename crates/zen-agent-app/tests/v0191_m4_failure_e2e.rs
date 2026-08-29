use zen_agent_domain::{
    ContextBudgetEnvelope, FrontierProductError, FrontierRuntimeMode, FrontierRuntimePolicy,
    ReplayLoadState,
};

#[test]
fn bounded_replay_failures_map_to_typed_product_outcomes() {
    let cases = [
        (
            ReplayLoadState::Deferred,
            false,
            FrontierProductError::ReplayCatchUpRequired,
        ),
        (
            ReplayLoadState::Quarantined,
            false,
            FrontierProductError::ReplayIntegrityError,
        ),
        (
            ReplayLoadState::UnrepairableGap,
            false,
            FrontierProductError::ReplayIntegrityError,
        ),
        (
            ReplayLoadState::BlockedByProtectedFloor,
            false,
            FrontierProductError::ReplayProtectedFloorBlocked,
        ),
        (
            ReplayLoadState::CaughtUp,
            true,
            FrontierProductError::ContextExhausted,
        ),
    ];
    for (state, irreducible, expected) in cases {
        assert_eq!(
            zen_agent_app::product_error_for_noneligible_for_test(
                FrontierRuntimeMode::Bounded,
                state,
                irreducible,
            ),
            Some(expected)
        );
        assert_eq!(
            zen_agent_app::product_error_for_noneligible_for_test(
                FrontierRuntimeMode::Shadow,
                state,
                irreducible,
            ),
            None,
            "shadow preserves the legacy safe-message path"
        );
    }
}

#[test]
fn kill_switch_and_irreducible_overflow_still_require_the_final_guard() {
    let policy = FrontierRuntimePolicy::new(FrontierRuntimeMode::Bounded, true);
    assert_eq!(policy.effective_mode(), FrontierRuntimeMode::Legacy);
    assert!(policy.mandatory_final_guard_enabled());

    let guard = zen_agent_app::evaluate_final_hard_limit_for_test(101, envelope(100), 0, 0);
    assert_eq!(guard.state, "context_exhausted");
    assert_eq!(guard.reason, "final_hard_limit_exceeded");
}

#[test]
fn bounded_hot_path_adapters_do_not_call_provider_directly() {
    for source in [
        include_str!("../src/session/workflow/submit_prompt.rs"),
        include_str!("../src/app/services/model_loop_context.rs"),
    ] {
        let adapter = source
            .split("pub async fn run_bounded_frontier")
            .nth(1)
            .and_then(|tail| tail.split("\n}\n").next())
            .expect("bounded hot-path adapter");
        for forbidden in ["ChatModel", ".complete(", ".stream("] {
            assert!(!adapter.contains(forbidden), "provider bypass: {forbidden}");
        }
    }
    let turn_loop = include_str!("../src/app/services/model_turn_loop.rs");
    assert!(turn_loop.contains("refresh_seed_for_messages("));
    assert!(turn_loop.contains("ModelCompletionReliabilityService::execute("));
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
