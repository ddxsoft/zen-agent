use crate::{ClientError, SessionSkillStateSnapshot};
use serde::{Deserialize, Serialize};
use zen_agent_proto::control as wire;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareSkillUseRequest {
    pub session_id: String,
    pub skill_name: String,
    pub operator_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmSkillUseRequest {
    pub session_id: String,
    pub skill_name: String,
    pub proposal_id: String,
    pub expected_revision: u64,
    pub operator_source: String,
}

macro_rules! usage_enum {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $value)] $variant,)+ }
        impl $name {
            pub fn as_str(self) -> &'static str { match self { $(Self::$variant => $value,)+ } }
            pub fn from_wire(value: &str) -> Result<Self, ClientError> {
                match value { $($value => Ok(Self::$variant),)+ _ => Err(invalid("unsupported skill usage state")) }
            }
        }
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

usage_enum!(SkillUsageAdmission {
    Ready => "ready", Warn => "warn", Disabled => "disabled", Blocked => "blocked",
    SetupRequired => "setup_required", Fallback => "fallback", Unavailable => "unavailable",
});
usage_enum!(SkillUsageSelection { None => "none", Current => "current", Stale => "stale", Unavailable => "unavailable" });
usage_enum!(SkillUsageLastTurn {
    NoTurn => "no_turn", Waiting => "waiting", Used => "used", Skipped => "skipped", NoRecord => "no_record", Unavailable => "unavailable",
});
usage_enum!(SkillUsageSourceKind { Session => "session", Legacy => "legacy", Lifecycle => "lifecycle" });
usage_enum!(SkillUsageSourceScope { Session => "session", LastTurn => "last_turn", Global => "global" });
usage_enum!(SkillReasonSeverity { Info => "info", Warning => "warning", Error => "error" });

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillReasonDescriptor {
    pub code: String,
    pub severity: SkillReasonSeverity,
    pub safe_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillActionCapabilities {
    pub can_use: bool,
    pub can_confirm: bool,
    pub can_remove: bool,
    pub can_inspect: bool,
    pub primary_action: SkillUsageAction,
    pub blocked_summary_code: Option<String>,
}

impl Default for SkillActionCapabilities {
    fn default() -> Self {
        Self {
            can_use: false,
            can_confirm: false,
            can_remove: false,
            can_inspect: true,
            primary_action: SkillUsageAction::None,
            blocked_summary_code: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSkillUsageRequest {
    pub session_id: Option<String>,
    pub workspace_id: Option<String>,
    pub page_size: u32,
    pub page_token: Option<String>,
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSessionSkillUsageRequest {
    pub session_id: String,
    pub page_size: u32,
    pub page_token: Option<String>,
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUsageSourceSnapshot {
    pub kind: SkillUsageSourceKind,
    pub scope: SkillUsageSourceScope,
    pub stable_name: String,
    pub version_id: Option<String>,
    pub effective: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUsageItemSnapshot {
    pub skill_name: String,
    pub display_name: String,
    pub purpose: String,
    pub admission: SkillUsageAdmission,
    pub selection: SkillUsageSelection,
    pub last_turn: SkillUsageLastTurn,
    pub last_turn_reason_codes: Vec<String>,
    pub sources: Vec<SkillUsageSourceSnapshot>,
    pub reason_codes: Vec<String>,
    pub missing_requirement_names: Vec<String>,
    pub primary_action: SkillUsageAction,
    #[serde(default)]
    pub removal_available: bool,
    #[serde(default)]
    pub capabilities: SkillActionCapabilities,
    #[serde(default)]
    pub reasons: Vec<SkillReasonDescriptor>,
    pub truncated: bool,
    pub omitted_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSkillUsageSnapshot {
    pub session_id: String,
    pub revision: Option<u64>,
    pub daily_use_ui_enabled: bool,
    pub catalog_available: bool,
    pub selection_available: bool,
    pub sources_available: bool,
    pub evidence_available: bool,
    pub last_turn_id: Option<String>,
    pub items: Vec<SkillUsageItemSnapshot>,
    pub next_page_token: Option<String>,
    pub generated_at_unix_secs: i64,
    pub truncated: bool,
    pub omitted_count: u32,
}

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
    #[serde(default)]
    pub capabilities: SkillActionCapabilities,
    #[serde(default)]
    pub reasons: Vec<SkillReasonDescriptor>,
    pub truncated: bool,
    pub omitted_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillUseMutationSnapshot {
    pub session_id: String,
    pub skill_name: String,
    pub outcome: SkillUseOutcome,
    pub state: SessionSkillStateSnapshot,
    pub reason_codes: Vec<String>,
    pub primary_action: SkillUsageAction,
    pub human_summary: String,
}

fn invalid(message: &str) -> ClientError {
    ClientError::InvalidResponse {
        message: message.into(),
    }
}
fn identity(value: &str) -> Result<(), ClientError> {
    if value.is_empty()
        || value.len() > 128
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(invalid("missing or invalid skill usage identity"));
    }
    Ok(())
}
fn text(value: &str) -> Result<(), ClientError> {
    if value.len() > 1024 {
        return Err(invalid("skill usage text exceeds budget"));
    }
    Ok(())
}
fn list(values: &[String]) -> Result<(), ClientError> {
    if values.len() > 16 {
        return Err(invalid("skill usage reasons exceed budget"));
    }
    for value in values {
        text(value)?;
    }
    Ok(())
}
fn budget<T: serde::Serialize>(value: &T, limit: usize) -> Result<(), ClientError> {
    if serde_json::to_vec(value)
        .map_err(|_| invalid("invalid skill usage snapshot"))?
        .len()
        > limit
    {
        return Err(invalid("skill usage response exceeds budget"));
    }
    Ok(())
}

impl TryFrom<wire::SkillUsageSourceSnapshot> for SkillUsageSourceSnapshot {
    type Error = ClientError;
    fn try_from(value: wire::SkillUsageSourceSnapshot) -> Result<Self, Self::Error> {
        identity(&value.stable_name)?;
        if let Some(id) = &value.version_id {
            identity(id)?;
        }
        let snapshot = Self {
            kind: SkillUsageSourceKind::from_wire(&value.kind)?,
            scope: SkillUsageSourceScope::from_wire(&value.scope)?,
            stable_name: value.stable_name,
            version_id: value.version_id,
            effective: value.effective,
        };
        Ok(snapshot)
    }
}

fn map_reason_descriptor(
    value: wire::SkillReasonDescriptor,
) -> Result<SkillReasonDescriptor, ClientError> {
    text(&value.code)?;
    text(&value.safe_message)?;
    let severity = match wire::SkillReasonSeverity::try_from(value.severity).ok() {
        Some(wire::SkillReasonSeverity::Error) => SkillReasonSeverity::Error,
        Some(wire::SkillReasonSeverity::Warning) => SkillReasonSeverity::Warning,
        _ => SkillReasonSeverity::Info,
    };
    Ok(SkillReasonDescriptor {
        code: value.code,
        severity,
        safe_message: value.safe_message,
    })
}

fn map_capabilities(
    value: wire::SkillActionCapabilities,
) -> Result<SkillActionCapabilities, ClientError> {
    if let Some(code) = &value.blocked_summary_code {
        text(code)?;
    }
    Ok(SkillActionCapabilities {
        can_use: value.can_use,
        can_confirm: value.can_confirm,
        can_remove: value.can_remove,
        can_inspect: value.can_inspect,
        primary_action: SkillUsageAction::from_wire(&value.primary_action)?,
        blocked_summary_code: value.blocked_summary_code,
    })
}

impl TryFrom<wire::SkillUsageItemSnapshot> for SkillUsageItemSnapshot {
    type Error = ClientError;
    fn try_from(value: wire::SkillUsageItemSnapshot) -> Result<Self, Self::Error> {
        identity(&value.skill_name)?;
        text(&value.display_name)?;
        text(&value.purpose)?;
        list(&value.reason_codes)?;
        list(&value.last_turn_reason_codes)?;
        list(&value.missing_requirement_names)?;
        if value.sources.len() > 16 || value.reasons.len() > 16 {
            return Err(invalid("too many skill sources or reasons"));
        }
        let primary_action = SkillUsageAction::from_wire(&value.primary_action)?;
        let capabilities = match value.capabilities {
            Some(caps) => map_capabilities(caps)?,
            None => SkillActionCapabilities {
                can_use: primary_action == SkillUsageAction::Use,
                can_confirm: primary_action == SkillUsageAction::Confirm,
                can_remove: value.removal_available,
                can_inspect: true,
                primary_action,
                blocked_summary_code: value.reason_codes.first().cloned(),
            },
        };
        let reasons = value
            .reasons
            .into_iter()
            .map(map_reason_descriptor)
            .collect::<Result<Vec<_>, _>>()?;
        let snapshot = Self {
            skill_name: value.skill_name,
            display_name: value.display_name,
            purpose: value.purpose,
            admission: SkillUsageAdmission::from_wire(&value.admission)?,
            selection: SkillUsageSelection::from_wire(&value.selection)?,
            last_turn: SkillUsageLastTurn::from_wire(&value.last_turn)?,
            last_turn_reason_codes: value.last_turn_reason_codes,
            sources: value
                .sources
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
            reason_codes: value.reason_codes,
            missing_requirement_names: value.missing_requirement_names,
            primary_action: capabilities.primary_action,
            removal_available: capabilities.can_remove,
            capabilities,
            reasons,
            truncated: value.truncated,
            omitted_count: value.omitted_count,
        };
        if snapshot.removal_available
            && !matches!(
                snapshot.selection,
                SkillUsageSelection::Current | SkillUsageSelection::Stale
            )
        {
            return Err(invalid("skill removal requires a persistent selection"));
        }
        Ok(snapshot)
    }
}

impl TryFrom<wire::SessionSkillUsageSnapshot> for SessionSkillUsageSnapshot {
    type Error = ClientError;
    fn try_from(value: wire::SessionSkillUsageSnapshot) -> Result<Self, Self::Error> {
        if !value.session_id.is_empty() {
            identity(&value.session_id)?;
        }
        if value.items.len() > 100 || (value.selection_available && value.revision.is_none()) {
            return Err(invalid("invalid skill usage page"));
        }
        if let Some(token) = &value.next_page_token {
            text(token)?;
        }
        if let Some(id) = &value.last_turn_id {
            identity(id)?;
        }
        let snapshot = Self {
            session_id: value.session_id,
            revision: value.revision,
            daily_use_ui_enabled: value.daily_use_ui_enabled,
            catalog_available: value.catalog_available,
            selection_available: value.selection_available,
            sources_available: value.sources_available,
            evidence_available: value.evidence_available,
            last_turn_id: value.last_turn_id,
            items: value
                .items
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?,
            next_page_token: value.next_page_token,
            generated_at_unix_secs: value.generated_at_unix_secs,
            truncated: value.truncated,
            omitted_count: value.omitted_count,
        };
        budget(&snapshot, 128 * 1024)?;
        if snapshot.items.iter().any(|item| item.removal_available)
            && !(snapshot.catalog_available
                && snapshot.selection_available
                && snapshot.sources_available
                && snapshot.revision.is_some())
        {
            return Err(invalid("skill removal requires available state"));
        }
        Ok(snapshot)
    }
}

impl TryFrom<wire::SkillUseReviewSnapshot> for SkillUseReviewSnapshot {
    type Error = ClientError;
    fn try_from(value: wire::SkillUseReviewSnapshot) -> Result<Self, Self::Error> {
        identity(&value.session_id)?;
        identity(&value.skill_name)?;
        text(&value.purpose)?;
        text(&value.source)?;
        list(&value.warnings)?;
        list(&value.missing_requirement_names)?;
        list(&value.reason_codes)?;
        if value.reasons.len() > 16 {
            return Err(invalid("skill review reasons exceed budget"));
        }
        if let Some(id) = &value.proposal_id {
            identity(id)?;
        }
        if let Some(version) = &value.version {
            text(version)?;
        }
        if let Some(digest) = &value.content_identity_digest {
            text(digest)?;
        }
        let outcome = SkillUseOutcome::from_wire(&value.outcome)?;
        let primary_action = SkillUsageAction::from_wire(&value.primary_action)?;
        let capabilities = match value.capabilities {
            Some(caps) => map_capabilities(caps)?,
            None => SkillActionCapabilities {
                can_use: false,
                can_confirm: outcome == SkillUseOutcome::ConfirmationRequired
                    && primary_action == SkillUsageAction::Confirm
                    && value.proposal_id.as_ref().is_some_and(|id| !id.is_empty()),
                can_remove: outcome == SkillUseOutcome::AlreadyAttached,
                can_inspect: true,
                primary_action,
                blocked_summary_code: value.reason_codes.first().cloned(),
            },
        };
        let reasons = value
            .reasons
            .into_iter()
            .map(map_reason_descriptor)
            .collect::<Result<Vec<_>, _>>()?;
        let snapshot = Self {
            session_id: value.session_id,
            skill_name: value.skill_name,
            expected_revision: value
                .expected_revision
                .ok_or_else(|| invalid("missing review revision"))?,
            outcome,
            proposal_id: value.proposal_id,
            expires_at_unix_secs: value.expires_at_unix_secs,
            purpose: value.purpose,
            source: value.source,
            version: value.version,
            content_identity_digest: value.content_identity_digest,
            warnings: value.warnings,
            missing_requirement_names: value.missing_requirement_names,
            reason_codes: value.reason_codes,
            primary_action: capabilities.primary_action,
            capabilities,
            reasons,
            truncated: value.truncated,
            omitted_count: value.omitted_count,
        };

        if snapshot.outcome == SkillUseOutcome::ConfirmationRequired
            && (snapshot.primary_action != SkillUsageAction::Confirm
                || snapshot.proposal_id.is_none()
                || snapshot.expires_at_unix_secs.is_none()
                || snapshot
                    .content_identity_digest
                    .as_ref()
                    .is_none_or(|id| id.is_empty()))
        {
            return Err(invalid("incomplete skill confirmation binding"));
        }
        budget(&snapshot, 16 * 1024)?;
        Ok(snapshot)
    }
}

impl TryFrom<wire::SkillUseMutationSnapshot> for SkillUseMutationSnapshot {
    type Error = ClientError;
    fn try_from(value: wire::SkillUseMutationSnapshot) -> Result<Self, Self::Error> {
        identity(&value.session_id)?;
        identity(&value.skill_name)?;
        list(&value.reason_codes)?;
        text(&value.human_summary)?;
        if let Some(state) = &value.state {
            if state.active.len() > 8 || state.pending.len() > 5 {
                return Err(invalid("skill mutation state exceeds capacity"));
            }
        }
        let snapshot = Self {
            session_id: value.session_id,
            skill_name: value.skill_name,
            outcome: SkillUseOutcome::from_wire(&value.outcome)?,
            state: crate::mapping::map_session_skill_state_snapshot(
                value
                    .state
                    .ok_or_else(|| invalid("missing skill mutation state"))?,
            )?,
            reason_codes: value.reason_codes,
            primary_action: SkillUsageAction::from_wire(&value.primary_action)?,
            human_summary: value.human_summary,
        };
        if snapshot.state.session_id != snapshot.session_id {
            return Err(invalid("skill mutation state belongs to another session"));
        }
        Ok(snapshot)
    }
}

impl TryFrom<wire::PrepareSkillUseReply> for SkillUseReviewSnapshot {
    type Error = ClientError;
    fn try_from(reply: wire::PrepareSkillUseReply) -> Result<Self, Self::Error> {
        reply
            .snapshot
            .ok_or_else(|| invalid("missing skill usage snapshot"))?
            .try_into()
    }
}

impl TryFrom<wire::ConfirmSkillUseReply> for SkillUseMutationSnapshot {
    type Error = ClientError;
    fn try_from(reply: wire::ConfirmSkillUseReply) -> Result<Self, Self::Error> {
        reply
            .snapshot
            .ok_or_else(|| invalid("missing skill usage snapshot"))?
            .try_into()
    }
}

impl TryFrom<wire::GetSessionSkillUsageReply> for SessionSkillUsageSnapshot {
    type Error = ClientError;
    fn try_from(reply: wire::GetSessionSkillUsageReply) -> Result<Self, Self::Error> {
        reply
            .snapshot
            .ok_or_else(|| invalid("missing skill usage snapshot"))?
            .try_into()
    }
}

impl TryFrom<wire::GetSkillUsageReply> for SessionSkillUsageSnapshot {
    type Error = ClientError;
    fn try_from(reply: wire::GetSkillUsageReply) -> Result<Self, Self::Error> {
        reply
            .snapshot
            .ok_or_else(|| invalid("missing skill usage snapshot"))?
            .try_into()
    }
}

pub async fn prepare_skill_use(
    endpoint: String,
    request: PrepareSkillUseRequest,
) -> Result<SkillUseReviewSnapshot, ClientError> {
    identity(&request.session_id)?;
    identity(&request.skill_name)?;
    validate_operator(&request.operator_source)?;
    crate::SkillClient::connect(&endpoint)
        .await?
        .prepare_skill_use(request)
        .await
}

pub async fn confirm_skill_use(
    endpoint: String,
    request: ConfirmSkillUseRequest,
) -> Result<SkillUseMutationSnapshot, ClientError> {
    identity(&request.session_id)?;
    identity(&request.skill_name)?;
    validate_operator(&request.operator_source)?;
    identity(&request.proposal_id)?;
    crate::SkillClient::connect(&endpoint)
        .await?
        .confirm_skill_use(request)
        .await
}

pub async fn get_session_skill_usage(
    endpoint: String,
    request: GetSessionSkillUsageRequest,
) -> Result<SessionSkillUsageSnapshot, ClientError> {
    identity(&request.session_id)?;
    crate::SkillClient::connect(&endpoint)
        .await?
        .get_skill_usage(GetSkillUsageRequest {
            session_id: Some(request.session_id),
            workspace_id: None,
            page_size: request.page_size,
            page_token: request.page_token,
            refresh: request.refresh,
        })
        .await
}

fn validate_operator(value: &str) -> Result<(), ClientError> {
    match value {
        "operator_cli" | "operator_tui" | "operator_api" => Ok(()),
        _ => Err(invalid("invalid skill operator source")),
    }
}

impl SkillUseReviewSnapshot {
    pub fn confirmation_available(&self) -> bool {
        self.capabilities.can_confirm
            && self.outcome == SkillUseOutcome::ConfirmationRequired
            && self.proposal_id.as_ref().is_some_and(|id| !id.is_empty())
    }
}

/// Direct call to unified `SkillControl::GetSkillUsage` (no legacy 6-RPC fallback).
pub async fn get_session_skill_usage_compatible(
    endpoint: String,
    request: GetSessionSkillUsageRequest,
) -> Result<SessionSkillUsageSnapshot, ClientError> {
    get_session_skill_usage(endpoint, request).await
}
