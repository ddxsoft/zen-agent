use std::fmt;

use anyhow::{anyhow, Result};
use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::SessionId;

pub const MAX_ACTIVE_SESSION_SKILLS: usize = 8;
pub const MAX_PENDING_SKILL_PROPOSALS_PER_SESSION: usize = 5;
pub const DEFAULT_SKILL_ATTACHMENT_PROPOSAL_TTL_SECONDS: i64 = 300;
pub const MAX_SESSION_SKILL_NAME_BYTES: usize = crate::MAX_SKILL_NAME_BYTES;
pub const MAX_SESSION_SKILL_IDENTITY_BYTES: usize = 128;
pub const MAX_SESSION_SKILL_REASON_CODES: usize = 16;
pub const MAX_SESSION_SKILL_REASON_CODE_BYTES: usize = 128;
pub const MAX_SESSION_SKILL_REVISION: u64 = i64::MAX as u64;
pub const MAX_SESSION_SKILL_STAGE_BYTES: usize = 48;

pub fn is_valid_session_skill_stage(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=MAX_SESSION_SKILL_STAGE_BYTES).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes[1..].iter().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'.' | b'_' | b'-')
        })
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SkillAttachmentProposalId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionSkillName(String);

impl SessionSkillName {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let parsed =
            crate::SkillName::parse(value.into()).map_err(|error| anyhow!("session {error}"))?;
        Ok(Self(parsed.into_inner()))
    }

    /// Read or address a previously stored identity using its original spelling.
    ///
    /// Older sessions permitted more dot placements. Stored names were already
    /// normalized, and renaming them would change their binding digests.
    pub fn from_stored_name(value: String) -> Result<Self> {
        crate::SkillName::validate_name_characters(&value)
            .map_err(|error| anyhow!("session {error}"))?;
        if value.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return Err(anyhow!("stored session skill name must be lowercase"));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionSkillName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for SessionSkillName {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SessionSkillName {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value.as_str())
            .or_else(|_| Self::from_stored_name(value))
            .map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionSkillIdentityValue(String);

impl SessionSkillIdentityValue {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        validate_bounded_visible(
            &value,
            "session skill identity value",
            MAX_SESSION_SKILL_IDENTITY_BYTES,
        )?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionSkillIdentityValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl Serialize for SessionSkillIdentityValue {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SessionSkillIdentityValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(String::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

macro_rules! bounded_string_code {
    ($name:ident { $($variant:ident => $value:literal,)+ }) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name {
            $($variant,)+
            Unknown(String),
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $value,)+
                    Self::Unknown(value) => value,
                }
            }

            pub fn is_known(&self) -> bool {
                !matches!(self, Self::Unknown(_))
            }

            fn from_string(value: String) -> Result<Self> {
                validate_bounded_visible(
                    &value,
                    stringify!($name),
                    MAX_SESSION_SKILL_REASON_CODE_BYTES,
                )?;
                Ok(match value.as_str() {
                    $($value => Self::$variant,)+
                    _ => Self::Unknown(value),
                })
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                Self::from_string(String::deserialize(deserializer)?).map_err(D::Error::custom)
            }
        }
    };
}

bounded_string_code!(SessionSkillSourceKind {
    Workspace => "workspace",
    Profile => "profile",
    Static => "static",
});

bounded_string_code!(SkillAttachmentBudgetPosture {
    Fits => "fits",
    NearLimit => "near_limit",
    Blocked => "blocked",
});

bounded_string_code!(SessionSkillReasonCode {
    DiscoveryViewed => "skill.discovery.viewed",
    DiscoveryNoReliableMatch => "skill.discovery.no_reliable_match",
    PreviewReady => "skill.preview.ready",
    PreviewBlocked => "skill.preview.blocked",
    PreviewSetupRequired => "skill.preview.setup_required",
    PreviewBudgetBlocked => "skill.preview.budget_blocked",
    PreviewDegraded => "skill.preview.degraded",
    PreviewContentWithheld => "skill.preview.content_withheld",
    ProposalPending => "skill.proposal.pending",
    ProposalCreationDisabled => "skill.proposal.creation_disabled",
    ProposalStoreUnavailable => "skill.proposal.store_unavailable",
    ProposalAccepted => "skill.proposal.accepted",
    ProposalRejected => "skill.proposal.rejected",
    ProposalExpired => "skill.proposal.expired",
    ProposalStale => "skill.proposal.stale",
    ProposalSuperseded => "skill.proposal.superseded",
    ProposalPendingLimitReached => "skill.proposal.pending_limit_reached",
    SessionAttached => "skill.session.attached",
    SessionDetached => "skill.session.detached",
    SessionAlreadyAttached => "skill.session.already_attached",
    SessionAttachmentStale => "skill.session.attachment_stale",
    SessionRevisionConflict => "skill.session.revision_conflict",
    SessionActiveLimitReached => "skill.session.active_limit_reached",
    SessionLegacyTurnOverride => "skill.session.legacy_turn_override",
    SessionStageInactive => "skill.stage_inactive",
});

bounded_string_code!(SkillAttachmentProposalStatus {
    Pending => "pending",
    Accepted => "accepted",
    Rejected => "rejected",
    Expired => "expired",
    Stale => "stale",
    Superseded => "superseded",
});

bounded_string_code!(SkillAttachmentResolutionSource {
    OperatorCli => "operator_cli",
    OperatorTui => "operator_tui",
    OperatorApi => "operator_api",
    ServiceExpiry => "service_expiry",
    ServiceRevalidation => "service_revalidation",
    ServiceSupersede => "service_supersede",
});

bounded_string_code!(SessionSkillAttachedBy {
    OperatorCli => "operator_cli",
    OperatorTui => "operator_tui",
    OperatorApi => "operator_api",
    LegacyExplicit => "legacy_explicit",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAttachmentContentIdentity {
    #[serde(default = "legacy_skill_identity_version")]
    pub identity_version: u32,
    pub stable_skill_name: SessionSkillName,
    pub source_kind: SessionSkillSourceKind,
    pub source_root_identity: SessionSkillIdentityValue,
    pub package_version: Option<SessionSkillIdentityValue>,
    pub lifecycle_version_id: Option<SessionSkillIdentityValue>,
    pub content_hash: SessionSkillIdentityValue,
    pub catalog_scope_fingerprint: SessionSkillIdentityValue,
}

fn legacy_skill_identity_version() -> u32 {
    1
}

impl SkillAttachmentContentIdentity {
    pub fn binding_digest(&self) -> String {
        let mut hasher = Sha256::new();
        if self.identity_version != 1 {
            hasher.update(b"zen.skill.binding.version:");
            hasher.update(self.identity_version.to_be_bytes());
        }
        for value in [
            self.stable_skill_name.as_str(),
            self.source_kind.as_str(),
            self.source_root_identity.as_str(),
            self.package_version
                .as_ref()
                .map_or("", SessionSkillIdentityValue::as_str),
            self.lifecycle_version_id
                .as_ref()
                .map_or("", SessionSkillIdentityValue::as_str),
            self.content_hash.as_str(),
            if self.identity_version == 1 {
                self.catalog_scope_fingerprint.as_str()
            } else {
                ""
            },
        ] {
            hasher.update((value.len() as u64).to_be_bytes());
            hasher.update(value.as_bytes());
        }
        format!("sha256:{:x}", hasher.finalize())
    }

    pub fn same_binding(&self, other: &Self) -> bool {
        self.identity_version == other.identity_version
            && matches!(self.identity_version, 1 | 2)
            && self.binding_digest() == other.binding_digest()
    }

    pub fn validate_service_value(&self) -> Result<()> {
        if !matches!(self.identity_version, 1 | 2) {
            return Err(anyhow!("unsupported skill identity version"));
        }
        if !self.source_kind.is_known() {
            return Err(anyhow!("session skill source kind must be known"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAttachmentBudgetProjection {
    pub estimated_context_bytes: u32,
    pub estimated_context_tokens: u32,
    pub context_limit_tokens: Option<u32>,
    pub posture: SkillAttachmentBudgetPosture,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillAttachmentProposal {
    pub proposal_id: SkillAttachmentProposalId,
    pub session_id: SessionId,
    pub skill_identity: SkillAttachmentContentIdentity,
    pub attachment_decision_digest: SessionSkillIdentityValue,
    pub budget_projection: SkillAttachmentBudgetProjection,
    pub reason_codes: Vec<SessionSkillReasonCode>,
    pub status: SkillAttachmentProposalStatus,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub resolved_at: Option<OffsetDateTime>,
    pub resolution_source: Option<SkillAttachmentResolutionSource>,
}

impl SkillAttachmentProposal {
    #[allow(clippy::too_many_arguments)]
    pub fn pending(
        proposal_id: SkillAttachmentProposalId,
        session_id: SessionId,
        skill_identity: SkillAttachmentContentIdentity,
        attachment_decision_digest: SessionSkillIdentityValue,
        budget_projection: SkillAttachmentBudgetProjection,
        reason_codes: Vec<SessionSkillReasonCode>,
        created_at: OffsetDateTime,
        expires_at: OffsetDateTime,
    ) -> Result<Self> {
        skill_identity.validate_service_value()?;
        if !budget_projection.posture.is_known() {
            return Err(anyhow!("skill attachment budget posture must be known"));
        }
        if expires_at <= created_at {
            return Err(anyhow!(
                "skill proposal expires_at must be after created_at"
            ));
        }
        let reason_codes = validate_service_reason_codes(reason_codes)?;
        Ok(Self {
            proposal_id,
            session_id,
            skill_identity,
            attachment_decision_digest,
            budget_projection,
            reason_codes,
            status: SkillAttachmentProposalStatus::Pending,
            created_at,
            expires_at,
            resolved_at: None,
            resolution_source: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_persisted_parts(
        proposal_id: SkillAttachmentProposalId,
        session_id: SessionId,
        skill_identity: SkillAttachmentContentIdentity,
        attachment_decision_digest: SessionSkillIdentityValue,
        budget_projection: SkillAttachmentBudgetProjection,
        reason_codes: Vec<SessionSkillReasonCode>,
        status: SkillAttachmentProposalStatus,
        created_at: OffsetDateTime,
        expires_at: OffsetDateTime,
        resolved_at: Option<OffsetDateTime>,
        resolution_source: Option<SkillAttachmentResolutionSource>,
    ) -> Result<Self> {
        if expires_at <= created_at {
            return Err(anyhow!(
                "skill proposal expires_at must be after created_at"
            ));
        }
        if reason_codes.is_empty() || reason_codes.len() > MAX_SESSION_SKILL_REASON_CODES {
            return Err(anyhow!(
                "session skill reason codes must contain 1-{MAX_SESSION_SKILL_REASON_CODES} entries"
            ));
        }
        let pending = status == SkillAttachmentProposalStatus::Pending;
        if pending && (resolved_at.is_some() || resolution_source.is_some()) {
            return Err(anyhow!(
                "pending skill proposal cannot have resolution fields"
            ));
        }
        if !pending && (resolved_at.is_none() || resolution_source.is_none()) {
            return Err(anyhow!(
                "terminal skill proposal requires resolution fields"
            ));
        }
        if resolved_at.is_some_and(|value| value < created_at) {
            return Err(anyhow!("skill proposal resolved_at precedes created_at"));
        }
        Ok(Self {
            proposal_id,
            session_id,
            skill_identity,
            attachment_decision_digest,
            budget_projection,
            reason_codes,
            status,
            created_at,
            expires_at,
            resolved_at,
            resolution_source,
        })
    }

    pub fn is_expired_at(&self, now: OffsetDateTime) -> bool {
        self.status == SkillAttachmentProposalStatus::Pending && now >= self.expires_at
    }

    pub fn same_preview_binding(&self, other: &Self) -> bool {
        self.session_id == other.session_id
            && self.skill_identity.same_binding(&other.skill_identity)
            && self.attachment_decision_digest == other.attachment_decision_digest
    }

    pub fn transition(
        &self,
        status: SkillAttachmentProposalStatus,
        resolved_at: OffsetDateTime,
        source: SkillAttachmentResolutionSource,
        reason_codes: Vec<SessionSkillReasonCode>,
    ) -> Result<Self> {
        if !self.status.is_known() || !status.is_known() || !source.is_known() {
            return Err(anyhow!("skill proposal transition values must be known"));
        }
        if status == SkillAttachmentProposalStatus::Pending {
            return if self.status == SkillAttachmentProposalStatus::Pending {
                Ok(self.clone())
            } else {
                Err(anyhow!("terminal skill proposal cannot return to pending"))
            };
        }
        if self.status != SkillAttachmentProposalStatus::Pending {
            return if self.status == status {
                Ok(self.clone())
            } else {
                Err(anyhow!(
                    "terminal skill proposal transition is irreversible"
                ))
            };
        }
        if resolved_at < self.created_at {
            return Err(anyhow!("skill proposal resolved_at precedes created_at"));
        }
        let mut replacement = self.clone();
        replacement.status = status;
        replacement.reason_codes = validate_service_reason_codes(reason_codes)?;
        replacement.resolved_at = Some(resolved_at);
        replacement.resolution_source = Some(source);
        Ok(replacement)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillAttachment {
    pub skill_identity: SkillAttachmentContentIdentity,
    pub proposal_id: Option<SkillAttachmentProposalId>,
    pub attached_by: SessionSkillAttachedBy,
    pub attached_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillState {
    pub session_id: SessionId,
    pub revision: u64,
    pub active_attachments: Vec<SessionSkillAttachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_stage: Option<String>,
    pub updated_at: OffsetDateTime,
}

impl SessionSkillState {
    pub fn empty(session_id: SessionId, now: OffsetDateTime) -> Self {
        Self {
            session_id,
            revision: 0,
            active_attachments: Vec::new(),
            active_stage: None,
            updated_at: now,
        }
    }

    pub fn try_from_parts(
        session_id: SessionId,
        revision: u64,
        active_attachments: Vec<SessionSkillAttachment>,
        updated_at: OffsetDateTime,
    ) -> Result<Self> {
        Self::try_from_parts_with_stage(
            session_id,
            revision,
            active_attachments,
            None,
            updated_at,
        )
    }

    pub fn try_from_parts_with_stage(
        session_id: SessionId,
        revision: u64,
        active_attachments: Vec<SessionSkillAttachment>,
        active_stage: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<Self> {
        Self::from_parts(
            session_id,
            revision,
            active_attachments,
            active_stage,
            updated_at,
            false,
        )
    }

    pub fn from_persisted_parts(
        session_id: SessionId,
        revision: u64,
        active_attachments: Vec<SessionSkillAttachment>,
        updated_at: OffsetDateTime,
    ) -> Result<Self> {
        Self::from_persisted_parts_with_stage(
            session_id,
            revision,
            active_attachments,
            None,
            updated_at,
        )
    }

    pub fn from_persisted_parts_with_stage(
        session_id: SessionId,
        revision: u64,
        active_attachments: Vec<SessionSkillAttachment>,
        active_stage: Option<String>,
        updated_at: OffsetDateTime,
    ) -> Result<Self> {
        Self::from_parts(
            session_id,
            revision,
            active_attachments,
            active_stage,
            updated_at,
            true,
        )
    }

    fn from_parts(
        session_id: SessionId,
        revision: u64,
        mut active_attachments: Vec<SessionSkillAttachment>,
        active_stage: Option<String>,
        updated_at: OffsetDateTime,
        allow_unknown: bool,
    ) -> Result<Self> {
        if revision > MAX_SESSION_SKILL_REVISION {
            return Err(anyhow!("session skill revision exceeds SQLite range"));
        }
        if let Some(stage) = active_stage.as_deref() {
            if !is_valid_session_skill_stage(stage) {
                return Err(anyhow!("session skill active_stage is invalid"));
            }
        }
        if active_attachments.len() > MAX_ACTIVE_SESSION_SKILLS {
            return Err(anyhow!(
                "session skill state exceeds {MAX_ACTIVE_SESSION_SKILLS} attachments"
            ));
        }
        for attachment in &active_attachments {
            if !allow_unknown {
                attachment.skill_identity.validate_service_value()?;
            }
            if !allow_unknown && !attachment.attached_by.is_known() {
                return Err(anyhow!("session skill attached_by must be known"));
            }
            if attachment.attached_at > updated_at {
                return Err(anyhow!("session skill attached_at exceeds updated_at"));
            }
        }
        active_attachments.sort_by(|left, right| {
            left.skill_identity
                .stable_skill_name
                .cmp(&right.skill_identity.stable_skill_name)
        });
        if active_attachments.windows(2).any(|pair| {
            pair[0].skill_identity.stable_skill_name == pair[1].skill_identity.stable_skill_name
        }) {
            return Err(anyhow!(
                "session skill state contains duplicate stable names"
            ));
        }
        Ok(Self {
            session_id,
            revision,
            active_attachments,
            active_stage,
            updated_at,
        })
    }

    pub fn attachment(&self, name: &SessionSkillName) -> Option<&SessionSkillAttachment> {
        self.active_attachments
            .iter()
            .find(|attachment| attachment.skill_identity.stable_skill_name == *name)
    }
}

fn validate_service_reason_codes(
    mut reason_codes: Vec<SessionSkillReasonCode>,
) -> Result<Vec<SessionSkillReasonCode>> {
    if reason_codes.iter().any(|reason| !reason.is_known()) {
        return Err(anyhow!("session skill reason codes must be known"));
    }
    reason_codes.sort();
    reason_codes.dedup();
    if reason_codes.is_empty() || reason_codes.len() > MAX_SESSION_SKILL_REASON_CODES {
        return Err(anyhow!(
            "session skill reason codes must contain 1-{MAX_SESSION_SKILL_REASON_CODES} entries"
        ));
    }
    Ok(reason_codes)
}

fn validate_bounded_visible(value: &str, label: &str, maximum_bytes: usize) -> Result<()> {
    if value.trim().is_empty() {
        return Err(anyhow!("{label} must not be empty"));
    }
    if value.len() > maximum_bytes {
        return Err(anyhow!("{label} exceeds {maximum_bytes} bytes"));
    }
    if value.chars().any(char::is_control) {
        return Err(anyhow!("{label} contains control characters"));
    }
    Ok(())
}
