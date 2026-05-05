use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompatibilityStatus {
    Replaced,
    SupportedBaseline,
    RetainedCompat,
    Retired,
}

impl CompatibilityStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Replaced => "REPLACED",
            Self::SupportedBaseline => "SUPPORTED_BASELINE",
            Self::RetainedCompat => "RETAINED_COMPAT",
            Self::Retired => "RETIRED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityEntry {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: CompatibilityStatus,
    pub operator_action: String,
    pub evidence_ref: String,
}
