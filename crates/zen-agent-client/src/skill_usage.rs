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

impl TryFrom<wire::SkillUsageItemSnapshot> for SkillUsageItemSnapshot {
    type Error = ClientError;
    fn try_from(value: wire::SkillUsageItemSnapshot) -> Result<Self, Self::Error> {
        identity(&value.skill_name)?;
        text(&value.display_name)?;
        text(&value.purpose)?;
        list(&value.reason_codes)?;
        list(&value.last_turn_reason_codes)?;
        list(&value.missing_requirement_names)?;
        if value.sources.len() > 16 {
            return Err(invalid("too many skill sources"));
        }
        let mut snapshot = Self {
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
            primary_action: SkillUsageAction::from_wire(&value.primary_action)?,
            removal_available: value.removal_available,
            truncated: value.truncated,
            omitted_count: value.omitted_count,
        };
        let supported = normalize_reasons(&mut snapshot.reason_codes)
            & normalize_reasons(&mut snapshot.last_turn_reason_codes);
        if !supported {
            snapshot.primary_action = SkillUsageAction::None;
            snapshot.removal_available = false;
        }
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
        identity(&value.session_id)?;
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
        if let Some(id) = &value.proposal_id {
            identity(id)?;
        }
        if let Some(version) = &value.version {
            text(version)?;
        }
        if let Some(digest) = &value.content_identity_digest {
            text(digest)?;
        }
        let mut snapshot = Self {
            session_id: value.session_id,
            skill_name: value.skill_name,
            expected_revision: value
                .expected_revision
                .ok_or_else(|| invalid("missing review revision"))?,
            outcome: SkillUseOutcome::from_wire(&value.outcome)?,
            proposal_id: value.proposal_id,
            expires_at_unix_secs: value.expires_at_unix_secs,
            purpose: value.purpose,
            source: value.source,
            version: value.version,
            content_identity_digest: value.content_identity_digest,
            warnings: value.warnings,
            missing_requirement_names: value.missing_requirement_names,
            reason_codes: value.reason_codes,
            primary_action: SkillUsageAction::from_wire(&value.primary_action)?,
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
        let supported = normalize_reasons(&mut snapshot.reason_codes);
        if !supported {
            snapshot.primary_action = SkillUsageAction::None;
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
        let mut snapshot = Self {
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
        let supported = normalize_reasons(&mut snapshot.reason_codes);
        if !supported {
            snapshot.primary_action = SkillUsageAction::None;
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

pub async fn prepare_skill_use(
    endpoint: String,
    request: PrepareSkillUseRequest,
) -> Result<SkillUseReviewSnapshot, ClientError> {
    identity(&request.session_id)?;
    identity(&request.skill_name)?;
    validate_operator(&request.operator_source)?;
    let session_id = request.session_id.clone();
    let skill_name = request.skill_name.clone();
    let channel = crate::connect_channel(&endpoint).await?;
    let mut client = wire::extension_control_client::ExtensionControlClient::new(channel);
    let reply = client
        .prepare_skill_use(wire::PrepareSkillUseRequest {
            session_id: request.session_id,
            skill_name: request.skill_name,
            operator_source: request.operator_source,
        })
        .await
        .map_err(crate::map_status)?
        .into_inner();
    let snapshot = SkillUseReviewSnapshot::try_from(reply)?;
    if snapshot.session_id != session_id || snapshot.skill_name != skill_name {
        return Err(invalid("skill usage response binding mismatch"));
    }
    Ok(snapshot)
}

pub async fn confirm_skill_use(
    endpoint: String,
    request: ConfirmSkillUseRequest,
) -> Result<SkillUseMutationSnapshot, ClientError> {
    identity(&request.session_id)?;
    identity(&request.skill_name)?;
    validate_operator(&request.operator_source)?;
    identity(&request.proposal_id)?;
    let session_id = request.session_id.clone();
    let skill_name = request.skill_name.clone();
    let channel = crate::connect_channel(&endpoint).await?;
    let mut client = wire::extension_control_client::ExtensionControlClient::new(channel);
    let reply = client
        .confirm_skill_use(wire::ConfirmSkillUseRequest {
            session_id: request.session_id,
            skill_name: request.skill_name,
            proposal_id: request.proposal_id,
            expected_revision: request.expected_revision,
            operator_source: request.operator_source,
        })
        .await
        .map_err(crate::map_status)?
        .into_inner();
    let snapshot = SkillUseMutationSnapshot::try_from(reply)?;
    if snapshot.session_id != session_id || snapshot.skill_name != skill_name {
        return Err(invalid("skill usage response binding mismatch"));
    }
    Ok(snapshot)
}

pub async fn get_session_skill_usage(
    endpoint: String,
    request: GetSessionSkillUsageRequest,
) -> Result<SessionSkillUsageSnapshot, ClientError> {
    identity(&request.session_id)?;
    if !(1..=100).contains(&request.page_size) {
        return Err(invalid("invalid skill usage page size"));
    }
    let session_id = request.session_id.clone();
    let channel = crate::connect_channel(&endpoint).await?;
    let mut client = wire::extension_control_client::ExtensionControlClient::new(channel);
    let reply = client
        .get_session_skill_usage(wire::GetSessionSkillUsageRequest {
            session_id: request.session_id,
            page_size: request.page_size,
            page_token: request.page_token,
            refresh: request.refresh,
        })
        .await
        .map_err(crate::map_status)?
        .into_inner();
    let snapshot = SessionSkillUsageSnapshot::try_from(reply)?;
    if snapshot.session_id != session_id {
        return Err(invalid("skill usage response binding mismatch"));
    }
    Ok(snapshot)
}

fn validate_operator(value: &str) -> Result<(), ClientError> {
    match value {
        "operator_cli" | "operator_tui" | "operator_api" => Ok(()),
        _ => Err(invalid("invalid skill operator source")),
    }
}

// Unknown diagnostic reasons remain readable, but cannot authorize a write action.
fn normalize_reasons(values: &mut [String]) -> bool {
    let mut supported = true;
    for value in values {
        if !known_reason(value) {
            supported = false;
            let mut end = value.len().min(1000);
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            *value = format!("unsupported:{}", &value[..end]);
        }
    }
    supported
}
fn known_reason(value: &str) -> bool {
    if !matches!(
        crate::SkillCatalogReasonCode::from_wire(value.to_owned()),
        crate::SkillCatalogReasonCode::Unknown(_)
    ) || !matches!(
        crate::SkillAuthoringReasonCode::from_wire(value.to_owned()),
        crate::SkillAuthoringReasonCode::Unknown(_)
    ) {
        return true;
    }
    matches!(
        value,
        "blocked_scan"
            | "budget_blocked"
            | "context_budget"
            | "disabled"
            | "fallback_tool_available"
            | "fallback_toolset_available"
            | "inactive_lifecycle"
            | "invalid_context"
            | "missing_required_tool"
            | "missing_required_toolset"
            | "platform_mismatch"
            | "runtime_owner_disallowed"
            | "scan_warning"
            | "setup_needed"
            | "skill.io.catalog_budget_exceeded"
            | "skill.io.file_too_large"
            | "skill.io.invalid_descriptor"
            | "skill.io.non_regular_file"
            | "skill.io.package_budget_exceeded"
            | "skill.io.package_unreadable"
            | "skill.io.source_coverage_unknown"
            | "skill.preview.blocked"
            | "skill.preview.budget_blocked"
            | "skill.preview.catalog_unavailable"
            | "skill.preview.content_withheld"
            | "skill.preview.degraded"
            | "skill.preview.executable_metadata_unavailable"
            | "skill.preview.internal"
            | "skill.preview.invalid_request"
            | "skill.preview.readiness_unavailable"
            | "skill.preview.ready"
            | "skill.preview.scope_mismatch"
            | "skill.preview.session_not_found"
            | "skill.preview.session_unavailable"
            | "skill.preview.setup_required"
            | "skill.preview.skill_not_found"
            | "skill.preview.source_unavailable"
            | "skill.preview.unsafe_projection"
            | "skill.proposal.accepted"
            | "skill.proposal.conflict"
            | "skill.proposal.creation_disabled"
            | "skill.proposal.expired"
            | "skill.proposal.pending"
            | "skill.proposal.pending_limit_reached"
            | "skill.proposal.rejected"
            | "skill.proposal.stale"
            | "skill.proposal.store_unavailable"
            | "skill.proposal.superseded"
            | "skill.proposal.terminal_conflict"
            | "skill.session.active_limit_reached"
            | "skill.session.already_attached"
            | "skill.session.attached"
            | "skill.session.attachment_stale"
            | "skill.session.detached"
            | "skill.session.identity_unavailable"
            | "skill.session.internal"
            | "skill.session.invalid_effective_name"
            | "skill.session.legacy_turn_override"
            | "skill.session.not_attached"
            | "skill.session.not_found"
            | "skill.session.revision_conflict"
            | "skill.session.unavailable"
            | "skill.usage.catalog_unavailable"
            | "skill.usage.evidence_unavailable"
            | "skill.usage.feature_disabled"
            | "skill.usage.invalid_name"
            | "skill.usage.invalid_page"
            | "skill.usage.invalid_request"
            | "skill.usage.not_found"
            | "skill.usage.required_capability_disabled"
            | "skill.usage.selection_unavailable"
            | "skill.usage.sources_unavailable"
            | "skill.usage.unavailable"
    )
}

impl SkillUseReviewSnapshot {
    pub fn confirmation_available(&self) -> bool {
        self.outcome == SkillUseOutcome::ConfirmationRequired
            && self.primary_action == SkillUsageAction::Confirm
            && self.proposal_id.as_ref().is_some_and(|id| !id.is_empty())
    }
}

/// Old services degrade to the original read-only state/catalog. No write fallback is allowed.
pub async fn get_session_skill_usage_compatible(
    endpoint: String,
    request: GetSessionSkillUsageRequest,
) -> Result<SessionSkillUsageSnapshot, ClientError> {
    match get_session_skill_usage(endpoint.clone(), request.clone()).await {
        Err(ClientError::RpcFailed { code, .. })
            if code == tonic::Code::Unimplemented.to_string() =>
        {
            if request.page_token.is_some() {
                return Err(invalid("legacy service does not support usage pagination"));
            }
            if request.page_size == 0 || request.page_size > 100 {
                return Err(invalid("invalid usage page size"));
            }
            let state =
                crate::get_session_skill_state(endpoint.clone(), request.session_id.clone())
                    .await?;
            let catalog = crate::list_skill_catalog(endpoint, request.refresh).await?;
            if state.session_id != request.session_id || state.active.len() > 8 {
                return Err(invalid("invalid legacy session skill state"));
            }
            // Legacy RPCs do not page. Bound the extra projection work even
            // when the old catalog contains more entries than a new page.
            const MAX_LEGACY_CANDIDATES: usize = 1024;
            let mut names = std::collections::BTreeSet::new();
            for name in state
                .active
                .iter()
                .map(|item| &item.stable_skill_name)
                .chain(
                    catalog
                        .entries
                        .iter()
                        .take(MAX_LEGACY_CANDIDATES)
                        .map(|item| &item.identity.stable_name),
                )
            {
                identity(name)?;
                names.insert(name.clone());
            }
            // Beyond the scan limit we count omitted catalog records without
            // materializing their names; duplicates there cannot be resolved.
            let omitted = names
                .len()
                .saturating_sub(request.page_size as usize)
                .saturating_add(catalog.entries.len().saturating_sub(MAX_LEGACY_CANDIDATES));
            let items = names
                .into_iter()
                .take(request.page_size as usize)
                .map(|skill_name| SkillUsageItemSnapshot {
                    display_name: skill_name.clone(),
                    purpose: String::new(),
                    admission: SkillUsageAdmission::Unavailable,
                    selection: SkillUsageSelection::Unavailable,
                    last_turn: SkillUsageLastTurn::Unavailable,
                    last_turn_reason_codes: vec!["skill.usage.legacy_service".into()],
                    sources: state
                        .active
                        .iter()
                        .filter(|item| item.stable_skill_name == skill_name)
                        .map(|_| SkillUsageSourceSnapshot {
                            kind: SkillUsageSourceKind::Session,
                            scope: SkillUsageSourceScope::Session,
                            stable_name: skill_name.clone(),
                            version_id: None,
                            effective: false,
                        })
                        .collect(),
                    skill_name,
                    reason_codes: vec!["skill.usage.legacy_service".into()],
                    missing_requirement_names: vec![],
                    primary_action: SkillUsageAction::None,
                    removal_available: false,
                    truncated: false,
                    omitted_count: 0,
                })
                .collect();
            let snapshot = SessionSkillUsageSnapshot {
                session_id: request.session_id,
                revision: Some(state.revision),
                daily_use_ui_enabled: false,
                catalog_available: false,
                selection_available: false,
                sources_available: false,
                evidence_available: false,
                last_turn_id: None,
                items,
                next_page_token: None,
                generated_at_unix_secs: 0,
                truncated: omitted > 0,
                omitted_count: omitted.min(u32::MAX as usize) as u32,
            };
            budget(&snapshot, 128 * 1024)?;
            Ok(snapshot)
        }
        result => result,
    }
}
