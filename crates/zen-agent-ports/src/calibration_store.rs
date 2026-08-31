use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    CalibrationKey, CalibrationObservation, CalibrationPolicyV1, CalibrationState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserveCalibrationSampleRequest {
    pub observation_id: String,
    pub observation: CalibrationObservation,
    pub policy: CalibrationPolicyV1,
    pub observed_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationObservationDisposition {
    Applied,
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserveCalibrationSampleOutcome {
    pub disposition: CalibrationObservationDisposition,
    pub state: CalibrationState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationStoreError {
    ObservationIdentityConflict,
    DuplicateStateMissing,
    MalformedState,
}

impl std::fmt::Display for CalibrationStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ObservationIdentityConflict => "calibration.observation_identity_conflict",
            Self::DuplicateStateMissing => "calibration.duplicate_state_missing",
            Self::MalformedState => "calibration.malformed_state",
        })
    }
}

impl std::error::Error for CalibrationStoreError {}

#[async_trait]
pub trait CalibrationStorePort: Send + Sync {
    async fn get_calibration_state(
        &self,
        key: &CalibrationKey,
        policy_revision: u16,
    ) -> anyhow::Result<Option<CalibrationState>>;

    async fn observe_valid_sample(
        &self,
        request: ObserveCalibrationSampleRequest,
    ) -> anyhow::Result<ObserveCalibrationSampleOutcome>;
}
