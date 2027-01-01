use zen_agent_domain::ContextBudgetEnvelope;

#[tokio::test]
async fn final_guard_replans_with_real_measurements() {
    use zen_agent_app::{prepare_provider_attempt_for_test, ProviderAttemptPreparationTestInput};
    use zen_agent_domain::{ContextPlanningRuntimeMode, EffectiveToolNamePolicy, ModelMessage};
    use zen_agent_ports::ModelRouteDescriptor;

    // The otherwise full plan still costs one extra unit for the empty tool array.
    let input = |messages, mode| ProviderAttemptPreparationTestInput {
        messages,
        tools: vec![],
        route: ModelRouteDescriptor::from_provider_status(
            "primary",
            "provider",
            "model",
            true,
            false,
            Some(7_026),
            Default::default(),
            Default::default(),
        ),
        tool_name_policy: EffectiveToolNamePolicy::ProviderSafeV1,
        mode,
        pipeline_enabled: true,
        policy_max_context_units: None,
    };
    let current = ModelMessage::user("x".repeat(5_272 * 4));
    let messages = vec![ModelMessage::assistant("old"), current.clone()];
    let attempt = prepare_provider_attempt_for_test(input(
        messages.clone(),
        ContextPlanningRuntimeMode::Planned,
    ))
    .await
    .expect("one optional replay unit can be removed locally");
    assert!(attempt.request.messages == [current]);
    assert_eq!(
        (
            attempt.estimated_input_units,
            attempt.hard_input_limit_units
        ),
        (5_401, 5_401)
    );
    for mode in [
        ContextPlanningRuntimeMode::Legacy,
        ContextPlanningRuntimeMode::Shadow,
    ] {
        let rejected = prepare_provider_attempt_for_test(input(messages.clone(), mode))
            .await
            .expect_err("the actual legacy selection is unchanged");
        assert_eq!(rejected.kind, "final_guard_blocked");
    }
    let required = vec![ModelMessage::user("x".repeat(5_273 * 4))];
    let rejected =
        prepare_provider_attempt_for_test(input(required, ContextPlanningRuntimeMode::Planned))
            .await
            .expect_err("no optional candidates remain");
    assert_eq!(rejected.kind, "final_guard_blocked");
}

#[test]
fn output_reserve_tracks_selected_route() {
    use zen_agent_context::context_planning::{
        candidate::disabled_seed_for_messages,
        envelope::provider_request_budget_input,
        estimator::{CharFallbackContextUnitEstimator, ContextUnitEstimator},
    };
    use zen_agent_domain::{
        resolve_context_budget_envelope, ChatCompletionRequest, ContextBudgetEnvelopeError,
    };
    use zen_agent_ports::ModelRouteDescriptor;

    let estimator = CharFallbackContextUnitEstimator;
    let request = ChatCompletionRequest {
        messages: vec![],
        tools: vec![],
    };
    let resolve = |window, workspace, output: Option<u32>| {
        let mut seed = disabled_seed_for_messages(&[], &estimator);
        seed.envelope_input.policy_max_context_units = workspace;
        let route = ModelRouteDescriptor::from_provider_status(
            format!("route-{output:?}"),
            "provider",
            "model",
            true,
            true,
            window,
            Default::default(),
            Default::default(),
        );
        resolve_context_budget_envelope(provider_request_budget_input(
            &seed,
            &route,
            output,
            estimator.estimate_request(&request, 0),
        ))
    };
    let envelope = resolve(Some(8192), None, Some(2048)).unwrap();
    assert_eq!(envelope.hard_input_limit_units, 5401);
    assert_eq!(envelope.candidate_capacity_units, 5273);
    assert_eq!(envelope.output_reserve_units, 2048);
    for (used, expected) in [(5401, "safe"), (5402, "context_exhausted")] {
        let guard = zen_agent_app::evaluate_final_hard_limit_for_test(used, envelope.clone(), 0, 0);
        assert_eq!(guard.state, expected);
    }
    let smaller = resolve(Some(8192), Some(6000), Some(256)).unwrap();
    assert_eq!(
        (smaller.effective_window_units, smaller.output_reserve_units),
        (6000, 512)
    );
    let default = resolve(Some(8192), None, None).unwrap();
    assert_eq!(
        (default.output_reserve_units, default.safety_margin_units),
        (1024, 0)
    );
    let missing = resolve(None, None, Some(2048)).unwrap();
    assert_eq!(missing.safety_margin_units, 800);
    assert!(missing.degraded_reason.is_some());
    assert_eq!(
        resolve(Some(0), None, None),
        Err(ContextBudgetEnvelopeError::ProviderWindowIsZero)
    );
    assert!(matches!(
        resolve(Some(8192), Some(2000), Some(2048)),
        Err(ContextBudgetEnvelopeError::OutputReserveExceedsWindow { .. })
    ));
}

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
