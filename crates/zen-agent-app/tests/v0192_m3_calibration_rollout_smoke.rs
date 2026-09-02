use zen_agent_app::{
    resolve_calibration_runtime, AttemptCalibration, CalibrationBucketStatus, RecallProductionPath,
};
use zen_agent_domain::{
    CalibrationKey, CalibrationProductionPath, CalibrationRolloutMode, CalibrationRolloutPolicy,
    CalibrationRuntimeDecisionReason, FrontierRuntimeMode,
};

fn key() -> CalibrationKey {
    CalibrationKey {
        provider_id: "provider-a".to_owned(),
        model_id: "model-a".to_owned(),
        estimator_revision: 1,
    }
}

fn active() -> CalibrationBucketStatus {
    CalibrationBucketStatus::Active {
        effective_ratio_millis: 1_250,
    }
}

#[test]
fn default_is_diagnostics_only_and_release_default_is_explicit() {
    let default = CalibrationRolloutPolicy::default();
    assert_eq!(
        default.configured_mode,
        CalibrationRolloutMode::DiagnosticsOnly
    );
    let resolved = resolve_calibration_runtime(&default, "workspace-a", &key(), active());
    assert_eq!(
        resolved.decision.reason,
        CalibrationRuntimeDecisionReason::DiagnosticsOnly
    );
    assert_eq!(
        resolved.decision.effective_production,
        CalibrationProductionPath::Cold
    );

    let release = resolve_calibration_runtime(
        &CalibrationRolloutPolicy::release_default(),
        "workspace-a",
        &key(),
        active(),
    );
    assert!(matches!(
        release.attempt,
        AttemptCalibration::Production {
            effective_ratio_millis: 1_250
        }
    ));
}

#[test]
fn shadow_compares_without_enabling_production() {
    let policy = CalibrationRolloutPolicy {
        configured_mode: CalibrationRolloutMode::Shadow,
        ..CalibrationRolloutPolicy::default()
    };
    let resolved = resolve_calibration_runtime(&policy, "workspace-a", &key(), active());
    assert!(resolved.decision.shadow_compare);
    assert_eq!(
        resolved.decision.effective_production,
        CalibrationProductionPath::Cold
    );
    assert!(matches!(
        resolved.attempt,
        AttemptCalibration::Shadow { .. }
    ));
}

#[test]
fn canary_zero_and_full_are_stable_and_bounded() {
    let zero = CalibrationRolloutPolicy {
        configured_mode: CalibrationRolloutMode::Canary,
        canary_basis_points: 0,
        kill_switch: false,
    };
    let first = resolve_calibration_runtime(&zero, "workspace-a", &key(), active());
    let second = resolve_calibration_runtime(&zero, "workspace-a", &key(), active());
    assert_eq!(first, second);
    assert_eq!(
        first.decision.reason,
        CalibrationRuntimeDecisionReason::CanaryNotSelected
    );
    assert!(first
        .decision
        .canary_bucket
        .is_some_and(|bucket| bucket < 10_000));

    let full = CalibrationRolloutPolicy {
        canary_basis_points: 10_000,
        ..zero
    };
    assert_eq!(
        resolve_calibration_runtime(&full, "workspace-a", &key(), active())
            .decision
            .reason,
        CalibrationRuntimeDecisionReason::CanarySelected
    );
}

#[test]
fn kill_switch_and_cold_bucket_reasons_fail_closed() {
    let killed = CalibrationRolloutPolicy {
        configured_mode: CalibrationRolloutMode::ReleaseDefault,
        kill_switch: true,
        ..CalibrationRolloutPolicy::default()
    };
    assert_eq!(
        resolve_calibration_runtime(&killed, "workspace-a", &key(), active())
            .decision
            .reason,
        CalibrationRuntimeDecisionReason::KillSwitch
    );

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
        assert_eq!(
            resolve_calibration_runtime(
                &CalibrationRolloutPolicy::release_default(),
                "workspace-a",
                &key(),
                status
            )
            .decision
            .reason,
            reason
        );
    }
}

#[test]
fn invalid_identity_or_active_ratio_is_sanitized_and_cold() -> anyhow::Result<()> {
    let mut invalid_key = key();
    invalid_key.provider_id = " ".to_owned();
    let resolved = resolve_calibration_runtime(
        &CalibrationRolloutPolicy::release_default(),
        "workspace-a",
        &invalid_key,
        active(),
    );
    assert_eq!(
        resolved.decision.reason,
        CalibrationRuntimeDecisionReason::InvalidConfiguration
    );
    let json = serde_json::to_string(&resolved)?;
    assert!(!json.contains("prompt"));
    assert!(!json.contains("secret"));

    assert_eq!(
        resolve_calibration_runtime(
            &CalibrationRolloutPolicy::release_default(),
            "workspace-a",
            &key(),
            CalibrationBucketStatus::Active {
                effective_ratio_millis: 999
            },
        )
        .decision
        .reason,
        CalibrationRuntimeDecisionReason::InvalidConfiguration
    );
    Ok(())
}

#[tokio::test]
async fn runtime_builder_defaults_release_calibration_without_changing_other_rollouts(
) -> anyhow::Result<()> {
    let default_app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(temp_db_url("default"))
        .build_app()
        .await?;
    let default = default_app.runtime_options_for_test();
    assert_eq!(
        default.calibration_rollout_configured_mode,
        CalibrationRolloutMode::ReleaseDefault
    );
    assert_eq!(
        default.calibration_rollout_effective_default,
        CalibrationProductionPath::Calibrated
    );
    assert!(!default.calibration_rollout_kill_switch);
    assert_eq!(default.calibration_rollout_canary_basis_points, 0);
    assert_eq!(
        default.frontier_release_default,
        FrontierRuntimeMode::Bounded
    );
    assert_eq!(
        default.recall_rollout_effective_default,
        RecallProductionPath::Normalized
    );

    let rollback_app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(temp_db_url("rollback"))
        .with_calibration_rollout_policy(CalibrationRolloutPolicy::default())
        .build_app()
        .await?;
    let rollback = rollback_app.runtime_options_for_test();
    assert_eq!(
        rollback.calibration_rollout_configured_mode,
        CalibrationRolloutMode::DiagnosticsOnly
    );
    assert_eq!(
        rollback.calibration_rollout_effective_default,
        CalibrationProductionPath::Cold
    );
    Ok(())
}

fn temp_db_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-m3-rollout-{name}-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
