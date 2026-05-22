use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::CredentialReference;

pub const HOOK_AUDIT_EVIDENCE_BYTES_LIMIT: u32 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HookId(pub Uuid);

impl HookId {
    pub fn new_for_test(value: &str) -> Result<Self> {
        Ok(Self(Uuid::parse_str(value)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HookName(String);

impl HookName {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        validate_safe_identifier("hook name", &value)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookSourceKind {
    Service,
    Config,
    Plugin,
    SkillPackage,
    Mcp,
    External,
}

impl HookSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Config => "config",
            Self::Plugin => "plugin",
            Self::SkillPackage => "skill_package",
            Self::Mcp => "mcp",
            Self::External => "external",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookLifecycleEvent {
    UserPromptSubmitted,
    PreToolUse,
    PostToolUse,
    AssistantTurnCompleted,
    CompactionCheckpoint,
}

impl HookLifecycleEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserPromptSubmitted => "user_prompt_submitted",
            Self::PreToolUse => "pre_tool_use",
            Self::PostToolUse => "post_tool_use",
            Self::AssistantTurnCompleted => "assistant_turn_completed",
            Self::CompactionCheckpoint => "compaction_checkpoint",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::UserPromptSubmitted,
            Self::PreToolUse,
            Self::PostToolUse,
            Self::AssistantTurnCompleted,
            Self::CompactionCheckpoint,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookActionKind {
    AuditOnly,
    PromptContext,
    ExternalCommand,
    HttpRequest,
    PluginCallback,
}

impl HookActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AuditOnly => "audit_only",
            Self::PromptContext => "prompt_context",
            Self::ExternalCommand => "external_command",
            Self::HttpRequest => "http_request",
            Self::PluginCallback => "plugin_callback",
        }
    }

    pub fn is_allowed_in_v0_6_4(self) -> bool {
        matches!(self, Self::AuditOnly)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookState {
    Enabled,
    Disabled,
    Blocked,
    SetupNeeded,
}

impl HookState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
            Self::Blocked => "blocked",
            Self::SetupNeeded => "setup_needed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookTrustState {
    Trusted,
    NeedsReview,
    Blocked,
    Unknown,
}

impl HookTrustState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::NeedsReview => "needs_review",
            Self::Blocked => "blocked",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookDryRunMode {
    InspectOnly,
}

impl HookDryRunMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InspectOnly => "inspect_only",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDefinition {
    pub hook_id: HookId,
    pub hook_name: HookName,
    pub source_kind: HookSourceKind,
    pub source_id: String,
    pub lifecycle_events: Vec<HookLifecycleEvent>,
    pub action_kind: HookActionKind,
    pub state: HookState,
    pub trust_state: HookTrustState,
    pub trust_policy_ref: Option<String>,
    pub credential_refs: Vec<CredentialReference>,
    pub blocked_reason: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl HookDefinition {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        hook_id: HookId,
        hook_name: HookName,
        source_kind: HookSourceKind,
        source_id: String,
        lifecycle_events: Vec<HookLifecycleEvent>,
        action_kind: HookActionKind,
        state: HookState,
        trust_state: HookTrustState,
        trust_policy_ref: Option<String>,
        credential_refs: Vec<CredentialReference>,
        blocked_reason: Option<String>,
    ) -> Result<Self> {
        validate_safe_identifier("hook source id", &source_id)?;
        if lifecycle_events.is_empty() {
            return Err(anyhow!(
                "hook definition must target at least one lifecycle event"
            ));
        }
        let now = OffsetDateTime::now_utc();
        let blocked_reason = blocked_reason.or_else(|| {
            (!action_kind.is_allowed_in_v0_6_4())
                .then(|| "hook.action.execution_deferred".to_owned())
        });
        Ok(Self {
            hook_id,
            hook_name,
            source_kind,
            source_id,
            lifecycle_events,
            action_kind,
            state,
            trust_state,
            trust_policy_ref,
            credential_refs,
            blocked_reason,
            created_at: now,
            updated_at: now,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookAuditEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookAuditEvent {
    pub audit_event_id: HookAuditEventId,
    pub hook_id: HookId,
    pub hook_name: HookName,
    pub lifecycle_event: HookLifecycleEvent,
    pub source_kind: HookSourceKind,
    pub source_id: String,
    pub action_kind: HookActionKind,
    pub state: HookState,
    pub trust_state: HookTrustState,
    pub trust_policy_ref: Option<String>,
    pub matched: bool,
    pub blocked_reason: Option<String>,
    pub credential_ref_summaries: Vec<String>,
    pub redaction_marker: String,
    pub side_effects: Vec<String>,
    pub evidence_bytes: u32,
    pub observed_at: OffsetDateTime,
}

impl HookAuditEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        hook_id: HookId,
        hook_name: HookName,
        lifecycle_event: HookLifecycleEvent,
        source_kind: HookSourceKind,
        source_id: String,
        action_kind: HookActionKind,
        state: HookState,
        trust_state: HookTrustState,
        trust_policy_ref: Option<String>,
        matched: bool,
        blocked_reason: Option<String>,
        credential_ref_summaries: Vec<String>,
        redaction_marker: String,
        mut side_effects: Vec<String>,
        evidence_bytes: u32,
    ) -> Result<Self> {
        if blocked_reason.as_deref().is_some_and(str::is_empty) {
            return Err(anyhow!(
                "hook blocked reason must not be empty when present"
            ));
        }
        validate_safe_identifier("hook source id", &source_id)?;
        if redaction_marker.is_empty() {
            return Err(anyhow!("hook redaction marker must not be empty"));
        }
        if evidence_bytes > HOOK_AUDIT_EVIDENCE_BYTES_LIMIT {
            return Err(anyhow!(
                "hook audit evidence bytes must be less than or equal to {HOOK_AUDIT_EVIDENCE_BYTES_LIMIT}"
            ));
        }
        if credential_ref_summaries
            .iter()
            .any(|summary| summary.is_empty() || !summary.starts_with("credential:"))
        {
            return Err(anyhow!(
                "hook audit credential references must be redacted credential summaries"
            ));
        }
        if !action_kind.is_allowed_in_v0_6_4()
            && !side_effects
                .iter()
                .any(|side_effect| side_effect == "hook.action.execution_deferred")
        {
            side_effects.push("hook.action.execution_deferred".to_owned());
        }
        if side_effects.is_empty() {
            side_effects.push("none".to_owned());
        }
        let eligible = state == HookState::Enabled
            && trust_state == HookTrustState::Trusted
            && action_kind.is_allowed_in_v0_6_4()
            && blocked_reason.is_none();
        if (state == HookState::Blocked
            || trust_state == HookTrustState::Blocked
            || (matched && !eligible))
            && blocked_reason.is_none()
        {
            return Err(anyhow!(
                "hook blocked reason is required for blocked audit projections"
            ));
        }
        Ok(Self {
            audit_event_id: HookAuditEventId(Uuid::new_v4()),
            hook_id,
            hook_name,
            lifecycle_event,
            source_kind,
            source_id,
            action_kind,
            state,
            trust_state,
            trust_policy_ref,
            matched,
            blocked_reason,
            credential_ref_summaries,
            redaction_marker,
            side_effects,
            evidence_bytes,
            observed_at: OffsetDateTime::now_utc(),
        })
    }
}

fn validate_safe_identifier(label: &str, value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
    {
        return Err(anyhow!(
            "{label} must be 1-128 ASCII alnum, dash, underscore, or dot characters"
        ));
    }
    Ok(())
}
