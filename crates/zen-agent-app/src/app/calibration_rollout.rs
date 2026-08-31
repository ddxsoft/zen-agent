use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zen_agent_domain::{
    CalibrationKey, CalibrationPolicyV1, CalibrationProductionPath, CalibrationRolloutMode,
    CalibrationRolloutPolicy, CalibrationRuntimeDecisionReason,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationBucketStatus {
    Missing,
    PolicyRevisionMismatch,
    UnderSampleFloor { sample_count: u64, required: u64 },
    Active { effective_ratio_millis: u32 },
    ReadFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalibrationRuntimeDecision {
    pub effective_production: CalibrationProductionPath,
    pub shadow_compare: bool,
    pub canary_bucket: Option<u16>,
    pub reason: CalibrationRuntimeDecisionReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptCalibration {
    Cold {
        reason: CalibrationRuntimeDecisionReason,
    },
    Shadow {
        effective_ratio_millis: u32,
    },
    Production {
        effective_ratio_millis: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedAttemptCalibration {
    pub decision: CalibrationRuntimeDecision,
    pub attempt: AttemptCalibration,
}

pub fn resolve_calibration_runtime(
    policy: &CalibrationRolloutPolicy,
    workspace_id: &str,
    key: &CalibrationKey,
    bucket_status: CalibrationBucketStatus,
) -> ResolvedAttemptCalibration {
    if policy.kill_switch {
        return cold(CalibrationRuntimeDecisionReason::KillSwitch, None);
    }
    let selected = CalibrationPolicyV1::v0192_m3_selected();
    if policy.validate().is_err()
        || workspace_id.trim().is_empty()
        || key.provider_id.trim().is_empty()
        || key.model_id.trim().is_empty()
        || key.estimator_revision == 0
        || matches!(
            bucket_status,
            CalibrationBucketStatus::Active { effective_ratio_millis }
                if !(selected.effective_ratio_min_millis
                    ..=selected.effective_ratio_max_millis)
                    .contains(&effective_ratio_millis)
        )
    {
        return cold(CalibrationRuntimeDecisionReason::InvalidConfiguration, None);
    }

    let effective_ratio_millis = match bucket_status {
        CalibrationBucketStatus::Missing => {
            return cold(CalibrationRuntimeDecisionReason::MissingState, None)
        }
        CalibrationBucketStatus::PolicyRevisionMismatch => {
            return cold(
                CalibrationRuntimeDecisionReason::PolicyRevisionMismatch,
                None,
            )
        }
        CalibrationBucketStatus::UnderSampleFloor { .. } => {
            return cold(CalibrationRuntimeDecisionReason::UnderSampleFloor, None)
        }
        CalibrationBucketStatus::ReadFailed => {
            return cold(CalibrationRuntimeDecisionReason::StoreReadFailed, None)
        }
        CalibrationBucketStatus::Active {
            effective_ratio_millis,
        } => effective_ratio_millis,
    };

    match policy.configured_mode {
        CalibrationRolloutMode::DiagnosticsOnly => {
            cold(CalibrationRuntimeDecisionReason::DiagnosticsOnly, None)
        }
        CalibrationRolloutMode::Shadow => ResolvedAttemptCalibration {
            decision: CalibrationRuntimeDecision {
                effective_production: CalibrationProductionPath::Cold,
                shadow_compare: true,
                canary_bucket: None,
                reason: CalibrationRuntimeDecisionReason::Shadow,
            },
            attempt: AttemptCalibration::Shadow {
                effective_ratio_millis,
            },
        },
        CalibrationRolloutMode::Canary => {
            let bucket = calibration_canary_bucket(workspace_id, key);
            if bucket < policy.canary_basis_points {
                production(
                    CalibrationRuntimeDecisionReason::CanarySelected,
                    Some(bucket),
                    effective_ratio_millis,
                )
            } else {
                cold(
                    CalibrationRuntimeDecisionReason::CanaryNotSelected,
                    Some(bucket),
                )
            }
        }
        CalibrationRolloutMode::ReleaseDefault => production(
            CalibrationRuntimeDecisionReason::ReleaseDefault,
            None,
            effective_ratio_millis,
        ),
    }
}

fn cold(
    reason: CalibrationRuntimeDecisionReason,
    canary_bucket: Option<u16>,
) -> ResolvedAttemptCalibration {
    ResolvedAttemptCalibration {
        decision: CalibrationRuntimeDecision {
            effective_production: CalibrationProductionPath::Cold,
            shadow_compare: false,
            canary_bucket,
            reason,
        },
        attempt: AttemptCalibration::Cold { reason },
    }
}

fn production(
    reason: CalibrationRuntimeDecisionReason,
    canary_bucket: Option<u16>,
    effective_ratio_millis: u32,
) -> ResolvedAttemptCalibration {
    ResolvedAttemptCalibration {
        decision: CalibrationRuntimeDecision {
            effective_production: CalibrationProductionPath::Calibrated,
            shadow_compare: false,
            canary_bucket,
            reason,
        },
        attempt: AttemptCalibration::Production {
            effective_ratio_millis,
        },
    }
}

fn calibration_canary_bucket(workspace_id: &str, key: &CalibrationKey) -> u16 {
    let mut hasher = Sha256::new();
    hasher.update(b"v0192-m3-calibration-canary\n");
    hasher.update(workspace_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(key.provider_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(key.model_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(key.estimator_revision.to_be_bytes());
    let digest = hasher.finalize();
    u16::from_be_bytes([digest[0], digest[1]]) % 10_000
}
