use time::OffsetDateTime;
use zen_agent_domain::{
    advance_calibration_state, resolve_calibrated_input_units, validate_calibration_record,
    CalibrationEstimateDecisionReason, CalibrationInvalidReason, CalibrationKey,
    CalibrationObservation, CalibrationPolicyV1, CalibrationState, ProviderUsageActualEvidence,
    ProviderUsageCalibrationInvalidReason, ProviderUsageCalibrationRecord,
    ProviderUsageEstimateEvidence,
};

#[test]
fn rollout_policy_defaults_cold_and_round_trips_additively() -> anyhow::Result<()> {
    let default = zen_agent_domain::CalibrationRolloutPolicy::default();
    assert_eq!(
        default.configured_mode,
        zen_agent_domain::CalibrationRolloutMode::DiagnosticsOnly
    );
    assert_eq!(default.canary_basis_points, 0);
    assert!(!default.kill_switch);
    default.validate().expect("default policy");

    let legacy_json: zen_agent_domain::CalibrationRolloutPolicy = serde_json::from_str("{}")?;
    assert_eq!(legacy_json, default);
    assert_eq!(
        zen_agent_domain::CalibrationRolloutPolicy::release_default().configured_mode,
        zen_agent_domain::CalibrationRolloutMode::ReleaseDefault
    );
    Ok(())
}

fn key() -> CalibrationKey {
    CalibrationKey {
        provider_id: "openai-compatible".to_owned(),
        model_id: "fixture-model".to_owned(),
        estimator_revision: 1,
    }
}

fn record(estimated: u32, actual: u32) -> ProviderUsageCalibrationRecord {
    ProviderUsageCalibrationRecord {
        provider_id: key().provider_id,
        model_id: key().model_id,
        estimator_revision: 1,
        invocation_id: "invocation-1".to_owned(),
        estimated_input_units: estimated,
        actual_input_tokens: actual,
        observed_ratio_millis: actual
            .checked_mul(1_000)
            .unwrap_or(u32::MAX)
            .div_ceil(estimated.max(1)),
    }
}

fn observation(ratio: u32, invocation: &str) -> CalibrationObservation {
    CalibrationObservation {
        key: key(),
        invocation_id: invocation.to_owned(),
        estimated_input_units: 1_000,
        actual_input_tokens: ratio,
        observed_ratio_millis: ratio,
    }
}

#[test]
fn selected_policy_is_exact_and_valid() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    assert_eq!(policy.policy_revision, 1);
    assert_eq!(policy.active_sample_floor, 32);
    assert_eq!(policy.new_sample_weight_num, 1);
    assert_eq!(policy.weight_den, 8);
    assert_eq!(policy.observed_ratio_min_millis, 500);
    assert_eq!(policy.observed_ratio_max_millis, 4_000);
    assert_eq!(policy.effective_ratio_min_millis, 1_000);
    assert_eq!(policy.effective_ratio_max_millis, 4_000);
    assert_eq!(policy.validate(), Ok(()));

    let mut invalid = policy;
    invalid.new_sample_weight_num = invalid.weight_den;
    assert_eq!(
        invalid.validate(),
        Err(CalibrationInvalidReason::PolicyInvalid)
    );
}

#[test]
fn validation_recomputes_ratio_and_rejects_zero_actual() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let mut valid = record(800, 1_000);
    valid.observed_ratio_millis = 7;
    let prepared = validate_calibration_record(&valid, &policy).expect("valid observation");
    assert_eq!(prepared.key, key());
    assert_eq!(prepared.observed_ratio_millis, 1_250);

    let zero = ProviderUsageCalibrationRecord {
        actual_input_tokens: 0,
        observed_ratio_millis: 0,
        ..record(800, 1_000)
    };
    assert_eq!(
        validate_calibration_record(&zero, &policy),
        Err(CalibrationInvalidReason::ZeroActualUsage)
    );

    let estimate = ProviderUsageEstimateEvidence {
        provider_id: "p".to_owned(),
        model_id: "m".to_owned(),
        estimator_revision: 1,
        invocation_id: "i".to_owned(),
        estimated_input_units: 1,
    };
    let actual = ProviderUsageActualEvidence {
        provider_id: "p".to_owned(),
        model_id: "m".to_owned(),
        invocation_id: "i".to_owned(),
        actual_input_tokens: 0,
    };
    assert_eq!(
        ProviderUsageCalibrationRecord::pair(&estimate, &actual),
        Err(ProviderUsageCalibrationInvalidReason::ZeroActualUsage)
    );
}

#[test]
fn state_advance_uses_exact_ceiling_ewma_and_clamps_samples() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let now = OffsetDateTime::UNIX_EPOCH;
    let first = advance_calibration_state(None, &observation(2_000, "first"), &policy, now)
        .expect("first state");
    assert_eq!(first.sample_count, 1);
    assert_eq!(first.ewma_ratio_millis, 2_000);

    let second =
        advance_calibration_state(Some(&first), &observation(1_000, "second"), &policy, now)
            .expect("second state");
    assert_eq!(second.sample_count, 2);
    assert_eq!(second.ewma_ratio_millis, 1_875);
    assert_eq!(second.last_observed_ratio_millis, 1_000);

    let low = advance_calibration_state(None, &observation(100, "low"), &policy, now)
        .expect("clamped low state");
    assert_eq!(low.ewma_ratio_millis, 500);
    assert_eq!(low.last_observed_ratio_millis, 500);
}

#[test]
fn state_advance_rejects_cross_key_and_count_overflow() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut state = CalibrationState {
        key: key(),
        policy_revision: 1,
        sample_count: 1,
        ewma_ratio_millis: 1_000,
        last_observed_ratio_millis: 1_000,
        updated_at: now,
    };
    let mut other = observation(1_000, "other");
    other.key.provider_id = "other-provider".to_owned();
    assert_eq!(
        advance_calibration_state(Some(&state), &other, &policy, now),
        Err(CalibrationInvalidReason::ProviderMismatch)
    );

    state.sample_count = u64::MAX;
    assert_eq!(
        advance_calibration_state(Some(&state), &observation(1_000, "overflow"), &policy, now),
        Err(CalibrationInvalidReason::ArithmeticOverflow)
    );
}

#[test]
fn estimate_resolution_is_cold_until_floor_and_is_revision_isolated() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let mut state = CalibrationState {
        key: key(),
        policy_revision: policy.policy_revision,
        sample_count: 31,
        ewma_ratio_millis: 1_250,
        last_observed_ratio_millis: 1_250,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };

    let missing = resolve_calibrated_input_units(800, None, &policy);
    assert_eq!(missing.effective_input_units, 800);
    assert_eq!(
        missing.reason,
        CalibrationEstimateDecisionReason::MissingState
    );

    let under_floor = resolve_calibrated_input_units(800, Some(&state), &policy);
    assert_eq!(under_floor.effective_input_units, 800);
    assert_eq!(
        under_floor.reason,
        CalibrationEstimateDecisionReason::UnderSampleFloor
    );

    state.sample_count = 32;
    let active = resolve_calibrated_input_units(800, Some(&state), &policy);
    assert_eq!(active.effective_input_units, 1_000);
    assert_eq!(active.effective_ratio_millis, Some(1_250));
    assert_eq!(active.reason, CalibrationEstimateDecisionReason::Active);

    state.policy_revision = 2;
    let incompatible = resolve_calibrated_input_units(800, Some(&state), &policy);
    assert_eq!(incompatible.effective_input_units, 800);
    assert_eq!(
        incompatible.reason,
        CalibrationEstimateDecisionReason::PolicyRevisionMismatch
    );
}

#[test]
fn estimate_resolution_never_decreases_and_fails_closed_on_overflow() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let state = CalibrationState {
        key: key(),
        policy_revision: policy.policy_revision,
        sample_count: policy.active_sample_floor,
        ewma_ratio_millis: 4_000,
        last_observed_ratio_millis: 4_000,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };
    let overflow = resolve_calibrated_input_units(u32::MAX, Some(&state), &policy);
    assert_eq!(overflow.raw_input_units, u32::MAX);
    assert_eq!(overflow.effective_input_units, u32::MAX);
    assert_eq!(overflow.effective_ratio_millis, Some(4_000));
    assert_eq!(
        overflow.reason,
        CalibrationEstimateDecisionReason::ArithmeticOverflow
    );
}

#[test]
fn policy_and_observation_digests_are_stable_and_domain_separated() {
    let policy = CalibrationPolicyV1::v0192_m3_selected();
    let observation = observation(1_250, "digest");
    assert_eq!(policy.digest(), policy.digest());
    assert_eq!(observation.digest(), observation.digest());
    assert_eq!(policy.digest().len(), 64);
    assert_eq!(observation.digest().len(), 64);
    assert_ne!(policy.digest(), observation.digest());
}
