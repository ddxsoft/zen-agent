use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawConfig")]
pub struct KnowledgeFeedbackConfig {
    pub enabled: bool,
    pub retention_days: u8,
}
impl Default for KnowledgeFeedbackConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            retention_days: 30,
        }
    }
}
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawConfig {
    enabled: bool,
    retention_days: u8,
}
impl Default for RawConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            retention_days: 30,
        }
    }
}
impl TryFrom<RawConfig> for KnowledgeFeedbackConfig {
    type Error = &'static str;
    fn try_from(raw: RawConfig) -> Result<Self, Self::Error> {
        if !(1..=30).contains(&raw.retention_days) {
            return Err("knowledge.feedback_invalid_days");
        }
        Ok(Self {
            enabled: raw.enabled,
            retention_days: raw.retention_days,
        })
    }
}
