use serde::{Deserialize, Serialize};

pub(crate) const OPTIONAL_RECALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryVectorGateStatus {
    DisabledByPolicy,
    Allowed,
    PreflightFailed(MemoryVectorPreflightFailure),
    QualityNotReady,
    TriageMissing,
    IndexNotReady,
    PrivacyDenied,
    ProviderUnavailable,
    ScoreUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MemoryVectorPreflightFailure {
    QualityUnavailable,
    IndexUnavailable,
    TimedOut,
}
