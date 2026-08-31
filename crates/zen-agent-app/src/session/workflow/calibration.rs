use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use zen_agent_domain::{
    validate_calibration_record, CalibrationInvalidReason, CalibrationObservation,
    CalibrationPolicyV1, CalibrationState, ProviderUsageActualEvidence,
    ProviderUsageCalibrationInvalidReason, ProviderUsageCalibrationRecord,
    ProviderUsageEstimateEvidence,
};
use zen_agent_ports::{
    CalibrationObservationDisposition, CalibrationStoreError, CalibrationStorePort,
    ObserveCalibrationSampleRequest,
};

const OBSERVATION_ID_DOMAIN: &[u8] = b"v0192-m3-calibration-observation\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalibrationUsagePreparation {
    MissingUsage,
    Rejected {
        reason: CalibrationInvalidReason,
    },
    Valid {
        observation_id: String,
        observation: CalibrationObservation,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalibrationObservationOutcome {
    NotAttempted,
    Applied { state: CalibrationState },
    Duplicate { state: CalibrationState },
    Degraded { reason: String },
}

pub fn prepare_calibration_usage(
    policy: &CalibrationPolicyV1,
    estimate: &ProviderUsageEstimateEvidence,
    actual: Option<ProviderUsageActualEvidence>,
) -> CalibrationUsagePreparation {
    let Some(actual) = actual else {
        return CalibrationUsagePreparation::MissingUsage;
    };
    let record = match ProviderUsageCalibrationRecord::pair(estimate, &actual) {
        Ok(record) => record,
        Err(reason) => {
            return CalibrationUsagePreparation::Rejected {
                reason: map_pair_reason(reason),
            };
        }
    };
    let observation = match validate_calibration_record(&record, policy) {
        Ok(observation) => observation,
        Err(reason) => {
            return CalibrationUsagePreparation::Rejected { reason };
        }
    };
    CalibrationUsagePreparation::Valid {
        observation_id: calibration_observation_id(&observation),
        observation,
    }
}

fn map_pair_reason(reason: ProviderUsageCalibrationInvalidReason) -> CalibrationInvalidReason {
    match reason {
        ProviderUsageCalibrationInvalidReason::InvocationMismatch => {
            CalibrationInvalidReason::InvocationMismatch
        }
        ProviderUsageCalibrationInvalidReason::ProviderMismatch => {
            CalibrationInvalidReason::ProviderMismatch
        }
        ProviderUsageCalibrationInvalidReason::ModelMismatch => {
            CalibrationInvalidReason::ModelMismatch
        }
        ProviderUsageCalibrationInvalidReason::ZeroEstimate => {
            CalibrationInvalidReason::ZeroEstimate
        }
        ProviderUsageCalibrationInvalidReason::ZeroActualUsage => {
            CalibrationInvalidReason::ZeroActualUsage
        }
        ProviderUsageCalibrationInvalidReason::ArithmeticOverflow => {
            CalibrationInvalidReason::ArithmeticOverflow
        }
    }
}

pub async fn observe_prepared_calibration(
    store: &dyn CalibrationStorePort,
    policy: &CalibrationPolicyV1,
    prepared: &CalibrationUsagePreparation,
    observed_at: OffsetDateTime,
) -> CalibrationObservationOutcome {
    let CalibrationUsagePreparation::Valid {
        observation_id,
        observation,
    } = prepared
    else {
        return CalibrationObservationOutcome::NotAttempted;
    };
    match store
        .observe_valid_sample(ObserveCalibrationSampleRequest {
            observation_id: observation_id.clone(),
            observation: observation.clone(),
            policy: policy.clone(),
            observed_at,
        })
        .await
    {
        Ok(outcome) => match outcome.disposition {
            CalibrationObservationDisposition::Applied => CalibrationObservationOutcome::Applied {
                state: outcome.state,
            },
            CalibrationObservationDisposition::Duplicate => {
                CalibrationObservationOutcome::Duplicate {
                    state: outcome.state,
                }
            }
        },
        Err(error) => CalibrationObservationOutcome::Degraded {
            reason: error
                .downcast_ref::<CalibrationStoreError>()
                .map(ToString::to_string)
                .unwrap_or_else(|| "calibration.store_unavailable".to_owned()),
        },
    }
}

fn calibration_observation_id(observation: &CalibrationObservation) -> String {
    let mut hasher = Sha256::new();
    hasher.update(OBSERVATION_ID_DOMAIN);
    hasher.update(observation.key.provider_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(observation.key.model_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(observation.key.estimator_revision.to_string().as_bytes());
    hasher.update(b"\n");
    hasher.update(observation.invocation_id.as_bytes());
    format!("{:x}", hasher.finalize())
}
