use super::session_skill_attachment::{SessionSkillOperatorSource, SessionSkillStateSnapshot};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareSkillUseRequest {
    pub session_id: String,
    pub skill_name: String,
    pub operator_source: SessionSkillOperatorSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmSkillUseRequest {
    pub session_id: String,
    pub skill_name: String,
    pub proposal_id: String,
    pub expected_revision: u64,
    pub operator_source: SessionSkillOperatorSource,
}

macro_rules! usage_enum {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $value)] $variant,)+ }
        impl $name { pub fn as_str(self) -> &'static str { match self { $(Self::$variant => $value,)+ } } }
    };
}

usage_enum!(SkillUseOutcome {
    ConfirmationRequired => "confirmation_required", Attached => "attached", AlreadyAttached => "already_attached",
    SetupRequired => "setup_required", Blocked => "blocked", Conflict => "conflict", Expired => "expired",
    Stale => "stale", Unavailable => "unavailable", FeatureDisabled => "feature_disabled",
});

usage_enum!(SkillUsageAction {
    Use => "use", Confirm => "confirm", Remove => "remove", Setup => "setup", Inspect => "inspect",
    ManageLifecycle => "manage_lifecycle", Refresh => "refresh", None => "none",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUseReviewSnapshot {
    pub session_id: String,
    pub skill_name: String,
    pub expected_revision: u64,
    pub outcome: SkillUseOutcome,
    pub proposal_id: Option<String>,
    pub expires_at_unix_secs: Option<i64>,
    pub purpose: String,
    pub source: String,
    pub version: Option<String>,
    pub content_identity_digest: Option<String>,
    pub warnings: Vec<String>,
    pub missing_requirement_names: Vec<String>,
    pub reason_codes: Vec<String>,
    pub primary_action: SkillUsageAction,
    pub truncated: bool,
    pub omitted_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUseMutationSnapshot {
    pub session_id: String,
    pub skill_name: String,
    pub outcome: SkillUseOutcome,
    pub state: SessionSkillStateSnapshot,
    pub reason_codes: Vec<String>,
    pub primary_action: SkillUsageAction,
    pub human_summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillUsageErrorKind {
    InvalidArgument,
    NotFound,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillUsageError {
    kind: SkillUsageErrorKind,
    reason_code: &'static str,
}
impl SkillUsageError {
    pub(crate) fn new(kind: SkillUsageErrorKind, reason_code: &'static str) -> Self {
        Self { kind, reason_code }
    }
    pub fn kind(&self) -> SkillUsageErrorKind {
        self.kind
    }
    pub fn reason_code(&self) -> &'static str {
        self.reason_code
    }
}
impl std::fmt::Display for SkillUsageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.reason_code)
    }
}
impl std::error::Error for SkillUsageError {}

pub(crate) struct SkillUseReviewExecution {
    pub session_id: zen_agent_domain::SessionId,
    pub snapshot: SkillUseReviewSnapshot,
    pub evidence: Vec<super::skill_preview::SkillDiscoveryEvidenceRecord>,
}

pub(crate) struct SkillUseMutationExecution {
    pub snapshot: SkillUseMutationSnapshot,
    pub evidence: Vec<super::skill_preview::SkillDiscoveryEvidenceRecord>,
}
