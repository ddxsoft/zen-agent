use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamUserQuotaPatch {
    pub daily_token_quota: Option<u64>,
    pub max_concurrent_sessions: Option<u64>,
    pub max_storage_bytes: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamProjectQuotaPatch {
    pub max_storage_bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamUserQuotas {
    pub user_id: crate::UserId,
    pub daily_token_quota: u64,
    pub max_concurrent_sessions: u64,
    pub max_storage_bytes: u64,
    pub effective_max_storage_bytes: u64,
    pub storage_bytes: u64,
    pub storage_needs_review: bool,
    pub active_sessions: u64,
    pub token_date_utc: String,
    pub reserved_tokens: u64,
    pub settled_tokens: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamProjectQuotas {
    pub project_id: crate::ProjectId,
    pub max_storage_bytes: u64,
    pub effective_max_storage_bytes: u64,
    pub storage_bytes: u64,
}
