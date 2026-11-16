use zen_agent_app::{
    calibrate_optional_candidate_units, resolve_calibration_runtime, CalibrationBucketStatus,
};
use zen_agent_domain::{
    CalibrationKey, CalibrationProductionPath, CalibrationRolloutMode, CalibrationRolloutPolicy,
    CalibrationRuntimeDecisionReason,
};

fn key(provider: &str, model: &str) -> CalibrationKey {
    CalibrationKey {
        provider_id: provider.to_owned(),
        model_id: model.to_owned(),
        estimator_revision: 1,
    }
}

#[test]
fn authoritative_usage_event_precedes_observation_and_degradation_is_best_effort() {
    let source = include_str!("../src/app/composition/prompt_execution_helpers.rs");
    let body = source
        .split("async fn record_provider_usage_and_cost")
        .nth(1)
        .expect("usage ingestion body");
    let truth = body
        .find("RuntimeEventKind::ProviderUsageRecorded")
        .expect("truth append");
    let observe = body
        .find("observe_prepared_calibration")
        .expect("state observation");
    let degraded = body
        .find("RuntimeEventKind::CalibrationObservationDegraded")
        .expect("degraded evidence");
    assert!(truth < observe && observe < degraded);
    assert!(body[observe..degraded].contains(".await"));
    assert!(body[observe..degraded].contains("let _ = self"));
}

#[test]
fn all_cold_and_fault_statuses_fail_closed_even_under_release_default() {
    for (status, reason) in [
        (
            CalibrationBucketStatus::Missing,
            CalibrationRuntimeDecisionReason::MissingState,
        ),
        (
            CalibrationBucketStatus::PolicyRevisionMismatch,
            CalibrationRuntimeDecisionReason::PolicyRevisionMismatch,
        ),
        (
            CalibrationBucketStatus::UnderSampleFloor {
                sample_count: 31,
                required: 32,
            },
            CalibrationRuntimeDecisionReason::UnderSampleFloor,
        ),
        (
            CalibrationBucketStatus::ReadFailed,
            CalibrationRuntimeDecisionReason::StoreReadFailed,
        ),
    ] {
        let resolved = resolve_calibration_runtime(
            &CalibrationRolloutPolicy::release_default(),
            "workspace-a",
            &key("provider-a", "model-a"),
            status,
        );
        assert_eq!(resolved.decision.reason, reason);
        assert_eq!(
            resolved.decision.effective_production,
            CalibrationProductionPath::Cold
        );
    }
}

#[test]
fn kill_switch_is_independent_and_invalid_active_ratio_never_reaches_product_path() {
    let killed = CalibrationRolloutPolicy {
        configured_mode: CalibrationRolloutMode::Canary,
        canary_basis_points: 10_000,
        kill_switch: true,
    };
    assert_eq!(
        resolve_calibration_runtime(
            &killed,
            "workspace-a",
            &key("provider-a", "model-a"),
            CalibrationBucketStatus::Active {
                effective_ratio_millis: 1_250
            },
        )
        .decision
        .reason,
        CalibrationRuntimeDecisionReason::KillSwitch
    );
    assert_eq!(
        resolve_calibration_runtime(
            &CalibrationRolloutPolicy::release_default(),
            "workspace-a",
            &key("provider-a", "model-a"),
            CalibrationBucketStatus::Active {
                effective_ratio_millis: 999
            },
        )
        .decision
        .reason,
        CalibrationRuntimeDecisionReason::InvalidConfiguration
    );
}

#[test]
fn required_cost_is_invariant_and_overflow_fails_closed() {
    assert_eq!(calibrate_optional_candidate_units(100, true, 4_000), 100);
    assert_eq!(
        calibrate_optional_candidate_units(u32::MAX, false, 4_000),
        u32::MAX
    );
}

#[tokio::test]
async fn calibration_default_does_not_change_recall_frontier_or_final_guard_defaults(
) -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_calibration_rollout_policy(CalibrationRolloutPolicy::default())
        .build_app()
        .await?;
    let snapshot = app.runtime_options_for_test();
    assert_eq!(
        snapshot.calibration_rollout_configured_mode,
        CalibrationRolloutMode::DiagnosticsOnly
    );
    assert_eq!(
        snapshot.recall_rollout_effective_default,
        zen_agent_app::RecallProductionPath::Normalized
    );
    assert_eq!(
        snapshot.frontier_release_default,
        zen_agent_domain::FrontierRuntimeMode::Bounded
    );
    let source = include_str!("../src/app/services/model_completion_retry.rs");
    assert!(source.contains("RuntimeEventKind::ContextFinalGuardEvaluated"));
    assert!(source.contains("provider_call_allowed"));
    Ok(())
}
