use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use crate::ProviderUsageCalibrationRecord;

const POLICY_DIGEST_DOMAIN: &[u8] = b"v0192-m3-calibration-policy-v1\n";
const OBSERVATION_DIGEST_DOMAIN: &[u8] = b"v0192-m3-calibration-observation-v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationRatio {
    pub numerator: u32,
    pub denominator: u32,
}

impl CalibrationRatio {
    pub fn new(numerator: u32, denominator: u32) -> Self {
        let denominator = denominator.max(1);
        let divisor = gcd(numerator, denominator);
        Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        }
    }

    pub fn basis_points_ceil(self) -> u32 {
        u64::from(self.numerator)
            .saturating_mul(10_000)
            .div_ceil(u64::from(self.denominator))
            .try_into()
            .unwrap_or(u32::MAX)
    }
}

pub fn signed_error(estimate: u32, actual: u32) -> i64 {
    i64::from(estimate) - i64::from(actual)
}

pub fn absolute_error(estimate: u32, actual: u32) -> u32 {
    estimate.abs_diff(actual)
}

pub fn relative_error(estimate: u32, actual: u32) -> CalibrationRatio {
    CalibrationRatio::new(absolute_error(estimate, actual), actual)
}

pub fn underestimation_ratio(estimate: u32, actual: u32) -> CalibrationRatio {
    CalibrationRatio::new(actual.saturating_sub(estimate), actual)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CalibrationKey {
    pub provider_id: String,
    pub model_id: String,
    pub estimator_revision: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationPolicyV1 {
    pub policy_revision: u16,
    pub active_sample_floor: u64,
    pub new_sample_weight_num: u32,
    pub weight_den: u32,
    pub observed_ratio_min_millis: u32,
    pub observed_ratio_max_millis: u32,
    pub effective_ratio_min_millis: u32,
    pub effective_ratio_max_millis: u32,
}

impl CalibrationPolicyV1 {
    pub fn v0192_m3_selected() -> Self {
        Self {
            policy_revision: 1,
            active_sample_floor: 32,
            new_sample_weight_num: 1,
            weight_den: 8,
            observed_ratio_min_millis: 500,
            observed_ratio_max_millis: 4_000,
            effective_ratio_min_millis: 1_000,
            effective_ratio_max_millis: 4_000,
        }
    }

    pub fn validate(&self) -> Result<(), CalibrationInvalidReason> {
        let valid = self.policy_revision > 0
            && self.active_sample_floor > 0
            && self.new_sample_weight_num > 0
            && self.weight_den > 0
            && self.new_sample_weight_num < self.weight_den
            && self.observed_ratio_min_millis > 0
            && self.observed_ratio_min_millis <= self.observed_ratio_max_millis
            && self.effective_ratio_min_millis >= 1_000
            && self.effective_ratio_min_millis <= self.effective_ratio_max_millis
            && self.effective_ratio_max_millis <= 4_000;
        if valid {
            Ok(())
        } else {
            Err(CalibrationInvalidReason::PolicyInvalid)
        }
    }

    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(POLICY_DIGEST_DOMAIN);
        digest_u16(&mut hasher, self.policy_revision);
        digest_u64(&mut hasher, self.active_sample_floor);
        digest_u32(&mut hasher, self.new_sample_weight_num);
        digest_u32(&mut hasher, self.weight_den);
        digest_u32(&mut hasher, self.observed_ratio_min_millis);
        digest_u32(&mut hasher, self.observed_ratio_max_millis);
        digest_u32(&mut hasher, self.effective_ratio_min_millis);
        digest_u32(&mut hasher, self.effective_ratio_max_millis);
        format!("{:x}", hasher.finalize())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationState {
    pub key: CalibrationKey,
    pub policy_revision: u16,
    pub sample_count: u64,
    pub ewma_ratio_millis: u32,
    pub last_observed_ratio_millis: u32,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationObservation {
    pub key: CalibrationKey,
    pub invocation_id: String,
    pub estimated_input_units: u32,
    pub actual_input_tokens: u32,
    pub observed_ratio_millis: u32,
}

impl CalibrationObservation {
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(OBSERVATION_DIGEST_DOMAIN);
        digest_str(&mut hasher, &self.key.provider_id);
        digest_str(&mut hasher, &self.key.model_id);
        digest_u16(&mut hasher, self.key.estimator_revision);
        digest_str(&mut hasher, &self.invocation_id);
        digest_u32(&mut hasher, self.estimated_input_units);
        digest_u32(&mut hasher, self.actual_input_tokens);
        digest_u32(&mut hasher, self.observed_ratio_millis);
        format!("{:x}", hasher.finalize())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CalibrationEstimateDecisionReason {
    MissingState,
    PolicyRevisionMismatch,
    UnderSampleFloor,
    Active,
    ArithmeticOverflow,
}

impl CalibrationEstimateDecisionReason {
    pub const ALL: [Self; 5] = [
        Self::MissingState,
        Self::PolicyRevisionMismatch,
        Self::UnderSampleFloor,
        Self::Active,
        Self::ArithmeticOverflow,
    ];

    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::MissingState => "missing_state",
            Self::PolicyRevisionMismatch => "policy_revision_mismatch",
            Self::UnderSampleFloor => "under_sample_floor",
            Self::Active => "active",
            Self::ArithmeticOverflow => "arithmetic_overflow",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationEstimateDecision {
    pub raw_input_units: u32,
    pub effective_input_units: u32,
    pub effective_ratio_millis: Option<u32>,
    pub reason: CalibrationEstimateDecisionReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationInvalidReason {
    InvocationMismatch,
    ProviderMismatch,
    ModelMismatch,
    ZeroEstimate,
    ZeroActualUsage,
    ArithmeticOverflow,
    PolicyInvalid,
}

impl CalibrationInvalidReason {
    pub const ALL: [Self; 7] = [
        Self::InvocationMismatch,
        Self::ProviderMismatch,
        Self::ModelMismatch,
        Self::ZeroEstimate,
        Self::ZeroActualUsage,
        Self::ArithmeticOverflow,
        Self::PolicyInvalid,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::InvocationMismatch => "invocation_mismatch",
            Self::ProviderMismatch => "provider_mismatch",
            Self::ModelMismatch => "model_mismatch",
            Self::ZeroEstimate => "zero_estimate",
            Self::ZeroActualUsage => "zero_actual_usage",
            Self::ArithmeticOverflow => "arithmetic_overflow",
            Self::PolicyInvalid => "policy_invalid",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

pub fn validate_calibration_record(
    record: &ProviderUsageCalibrationRecord,
    policy: &CalibrationPolicyV1,
) -> Result<CalibrationObservation, CalibrationInvalidReason> {
    policy.validate()?;
    validate_identity(
        &record.provider_id,
        &record.model_id,
        record.estimator_revision,
        &record.invocation_id,
    )?;
    let observed_ratio_millis =
        observed_ratio(record.estimated_input_units, record.actual_input_tokens)?;
    Ok(CalibrationObservation {
        key: CalibrationKey {
            provider_id: record.provider_id.clone(),
            model_id: record.model_id.clone(),
            estimator_revision: record.estimator_revision,
        },
        invocation_id: record.invocation_id.clone(),
        estimated_input_units: record.estimated_input_units,
        actual_input_tokens: record.actual_input_tokens,
        observed_ratio_millis,
    })
}

pub fn advance_calibration_state(
    current: Option<&CalibrationState>,
    observation: &CalibrationObservation,
    policy: &CalibrationPolicyV1,
    now: OffsetDateTime,
) -> Result<CalibrationState, CalibrationInvalidReason> {
    policy.validate()?;
    validate_identity(
        &observation.key.provider_id,
        &observation.key.model_id,
        observation.key.estimator_revision,
        &observation.invocation_id,
    )?;
    let recomputed = observed_ratio(
        observation.estimated_input_units,
        observation.actual_input_tokens,
    )?;
    if recomputed != observation.observed_ratio_millis {
        return Err(CalibrationInvalidReason::PolicyInvalid);
    }
    let sample = recomputed.clamp(
        policy.observed_ratio_min_millis,
        policy.observed_ratio_max_millis,
    );

    let (sample_count, ewma_ratio_millis) = match current {
        None => (1, sample),
        Some(state) => {
            if state.key.provider_id != observation.key.provider_id {
                return Err(CalibrationInvalidReason::ProviderMismatch);
            }
            if state.key.model_id != observation.key.model_id {
                return Err(CalibrationInvalidReason::ModelMismatch);
            }
            if state.key.estimator_revision != observation.key.estimator_revision
                || state.policy_revision != policy.policy_revision
            {
                return Err(CalibrationInvalidReason::PolicyInvalid);
            }
            let sample_count = state
                .sample_count
                .checked_add(1)
                .ok_or(CalibrationInvalidReason::ArithmeticOverflow)?;
            let old_weight = policy.weight_den - policy.new_sample_weight_num;
            let numerator = u64::from(state.ewma_ratio_millis)
                .checked_mul(u64::from(old_weight))
                .and_then(|value| {
                    u64::from(sample)
                        .checked_mul(u64::from(policy.new_sample_weight_num))
                        .and_then(|sample_value| value.checked_add(sample_value))
                })
                .ok_or(CalibrationInvalidReason::ArithmeticOverflow)?;
            let next = numerator.div_ceil(u64::from(policy.weight_den));
            let next =
                u32::try_from(next).map_err(|_| CalibrationInvalidReason::ArithmeticOverflow)?;
            (sample_count, next)
        }
    };

    Ok(CalibrationState {
        key: observation.key.clone(),
        policy_revision: policy.policy_revision,
        sample_count,
        ewma_ratio_millis,
        last_observed_ratio_millis: sample,
        updated_at: now,
    })
}

pub fn resolve_calibrated_input_units(
    raw_input_units: u32,
    state: Option<&CalibrationState>,
    policy: &CalibrationPolicyV1,
) -> CalibrationEstimateDecision {
    let Some(state) = state else {
        return cold_decision(
            raw_input_units,
            CalibrationEstimateDecisionReason::MissingState,
        );
    };
    if state.policy_revision != policy.policy_revision {
        return cold_decision(
            raw_input_units,
            CalibrationEstimateDecisionReason::PolicyRevisionMismatch,
        );
    }
    if state.sample_count < policy.active_sample_floor {
        return cold_decision(
            raw_input_units,
            CalibrationEstimateDecisionReason::UnderSampleFloor,
        );
    }

    let effective_ratio_millis = state.ewma_ratio_millis.clamp(
        policy.effective_ratio_min_millis.max(1_000),
        policy.effective_ratio_max_millis,
    );
    let scaled = u64::from(raw_input_units)
        .checked_mul(u64::from(effective_ratio_millis))
        .map(|value| value.div_ceil(1_000));
    match scaled.and_then(|value| u32::try_from(value).ok()) {
        Some(effective_input_units) => CalibrationEstimateDecision {
            raw_input_units,
            effective_input_units: effective_input_units.max(raw_input_units),
            effective_ratio_millis: Some(effective_ratio_millis),
            reason: CalibrationEstimateDecisionReason::Active,
        },
        None => CalibrationEstimateDecision {
            raw_input_units,
            effective_input_units: u32::MAX,
            effective_ratio_millis: Some(effective_ratio_millis),
            reason: CalibrationEstimateDecisionReason::ArithmeticOverflow,
        },
    }
}

fn cold_decision(
    raw_input_units: u32,
    reason: CalibrationEstimateDecisionReason,
) -> CalibrationEstimateDecision {
    CalibrationEstimateDecision {
        raw_input_units,
        effective_input_units: raw_input_units,
        effective_ratio_millis: None,
        reason,
    }
}

fn validate_identity(
    provider_id: &str,
    model_id: &str,
    estimator_revision: u16,
    invocation_id: &str,
) -> Result<(), CalibrationInvalidReason> {
    if provider_id.trim().is_empty()
        || model_id.trim().is_empty()
        || invocation_id.trim().is_empty()
        || estimator_revision == 0
    {
        Err(CalibrationInvalidReason::PolicyInvalid)
    } else {
        Ok(())
    }
}

fn observed_ratio(
    estimated_input_units: u32,
    actual_input_tokens: u32,
) -> Result<u32, CalibrationInvalidReason> {
    if estimated_input_units == 0 {
        return Err(CalibrationInvalidReason::ZeroEstimate);
    }
    if actual_input_tokens == 0 {
        return Err(CalibrationInvalidReason::ZeroActualUsage);
    }
    let ratio = u64::from(actual_input_tokens)
        .checked_mul(1_000)
        .ok_or(CalibrationInvalidReason::ArithmeticOverflow)?
        .div_ceil(u64::from(estimated_input_units));
    u32::try_from(ratio).map_err(|_| CalibrationInvalidReason::ArithmeticOverflow)
}

fn digest_str(hasher: &mut Sha256, value: &str) {
    digest_u64(hasher, u64::try_from(value.len()).unwrap_or(u64::MAX));
    hasher.update(value.as_bytes());
}

fn digest_u16(hasher: &mut Sha256, value: u16) {
    hasher.update(value.to_be_bytes());
}

fn digest_u32(hasher: &mut Sha256, value: u32) {
    hasher.update(value.to_be_bytes());
}

fn digest_u64(hasher: &mut Sha256, value: u64) {
    hasher.update(value.to_be_bytes());
}

fn gcd(mut left: u32, mut right: u32) -> u32 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left.max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationRolloutMode {
    #[default]
    DiagnosticsOnly,
    Shadow,
    Canary,
    ReleaseDefault,
}

impl CalibrationRolloutMode {
    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::DiagnosticsOnly => "diagnostics_only",
            Self::Shadow => "shadow",
            Self::Canary => "canary",
            Self::ReleaseDefault => "release_default",
        }
    }
}

impl CalibrationRuntimeDecisionReason {
    pub const ALL: [Self; 11] = [
        Self::KillSwitch,
        Self::DiagnosticsOnly,
        Self::Shadow,
        Self::CanaryNotSelected,
        Self::CanarySelected,
        Self::ReleaseDefault,
        Self::MissingState,
        Self::PolicyRevisionMismatch,
        Self::UnderSampleFloor,
        Self::StoreReadFailed,
        Self::InvalidConfiguration,
    ];

    pub fn canonical_name(self) -> &'static str {
        match self {
            Self::KillSwitch => "kill_switch",
            Self::DiagnosticsOnly => "diagnostics_only",
            Self::Shadow => "shadow",
            Self::CanaryNotSelected => "canary_not_selected",
            Self::CanarySelected => "canary_selected",
            Self::ReleaseDefault => "release_default",
            Self::MissingState => "missing_state",
            Self::PolicyRevisionMismatch => "policy_revision_mismatch",
            Self::UnderSampleFloor => "under_sample_floor",
            Self::StoreReadFailed => "store_read_failed",
            Self::InvalidConfiguration => "invalid_configuration",
        }
    }

    pub fn parse_canonical(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.canonical_name() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CalibrationRolloutPolicy {
    #[serde(alias = "mode")]
    pub configured_mode: CalibrationRolloutMode,
    pub canary_basis_points: u16,
    pub kill_switch: bool,
}

impl CalibrationRolloutPolicy {
    pub fn release_default() -> Self {
        Self {
            configured_mode: CalibrationRolloutMode::ReleaseDefault,
            canary_basis_points: 0,
            kill_switch: false,
        }
    }

    pub fn validate(&self) -> Result<(), CalibrationInvalidReason> {
        if self.canary_basis_points <= 10_000 {
            Ok(())
        } else {
            Err(CalibrationInvalidReason::PolicyInvalid)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationProductionPath {
    Cold,
    Calibrated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationRuntimeDecisionReason {
    KillSwitch,
    DiagnosticsOnly,
    Shadow,
    CanaryNotSelected,
    CanarySelected,
    ReleaseDefault,
    MissingState,
    PolicyRevisionMismatch,
    UnderSampleFloor,
    StoreReadFailed,
    InvalidConfiguration,
}
