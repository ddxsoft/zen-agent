use anyhow::{anyhow, ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::StewardshipGoalId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DelegationScopeId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AutonomyAuditEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutonomyLevel {
    ObserveOnly,
    DraftOnly,
    AskBeforeAction,
    ScopedAutoAction,
}

impl AutonomyLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ObserveOnly => "OBSERVE_ONLY",
            Self::DraftOnly => "DRAFT_ONLY",
            Self::AskBeforeAction => "ASK_BEFORE_ACTION",
            Self::ScopedAutoAction => "SCOPED_AUTO_ACTION",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Result<Self> {
        match value {
            "OBSERVE_ONLY" => Ok(Self::ObserveOnly),
            "DRAFT_ONLY" => Ok(Self::DraftOnly),
            "ASK_BEFORE_ACTION" => Ok(Self::AskBeforeAction),
            "SCOPED_AUTO_ACTION" => Ok(Self::ScopedAutoAction),
            other => Err(anyhow!("unknown autonomy level: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DelegationScopeState {
    Active,
    Revoked,
    Expired,
}

impl DelegationScopeState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Revoked => "REVOKED",
            Self::Expired => "EXPIRED",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Result<Self> {
        match value {
            "ACTIVE" => Ok(Self::Active),
            "REVOKED" => Ok(Self::Revoked),
            "EXPIRED" => Ok(Self::Expired),
            other => Err(anyhow!("unknown delegation scope state: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutonomyActionKind {
    ChannelSend,
    FollowUpResume,
    ToolExecution,
    DraftResponse,
}

impl AutonomyActionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ChannelSend => "CHANNEL_SEND",
            Self::FollowUpResume => "FOLLOW_UP_RESUME",
            Self::ToolExecution => "TOOL_EXECUTION",
            Self::DraftResponse => "DRAFT_RESPONSE",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Result<Self> {
        match value {
            "CHANNEL_SEND" => Ok(Self::ChannelSend),
            "FOLLOW_UP_RESUME" => Ok(Self::FollowUpResume),
            "TOOL_EXECUTION" => Ok(Self::ToolExecution),
            "DRAFT_RESPONSE" => Ok(Self::DraftResponse),
            other => Err(anyhow!("unknown autonomy action kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutonomyDecisionKind {
    Allowed,
    DraftOnly,
    RequiresApproval,
    Blocked,
}

impl AutonomyDecisionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allowed => "ALLOWED",
            Self::DraftOnly => "DRAFT_ONLY",
            Self::RequiresApproval => "REQUIRES_APPROVAL",
            Self::Blocked => "BLOCKED",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Result<Self> {
        match value {
            "ALLOWED" => Ok(Self::Allowed),
            "DRAFT_ONLY" => Ok(Self::DraftOnly),
            "REQUIRES_APPROVAL" => Ok(Self::RequiresApproval),
            "BLOCKED" => Ok(Self::Blocked),
            other => Err(anyhow!("unknown autonomy decision kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutonomyAuditEventKind {
    LevelSet,
    DelegationGranted,
    DelegationRevoked,
    DecisionRecorded,
    ActionBlocked,
    ApprovalEscalated,
}

impl AutonomyAuditEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LevelSet => "LEVEL_SET",
            Self::DelegationGranted => "DELEGATION_GRANTED",
            Self::DelegationRevoked => "DELEGATION_REVOKED",
            Self::DecisionRecorded => "DECISION_RECORDED",
            Self::ActionBlocked => "ACTION_BLOCKED",
            Self::ApprovalEscalated => "APPROVAL_ESCALATED",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(value: &str) -> Result<Self> {
        match value {
            "LEVEL_SET" => Ok(Self::LevelSet),
            "DELEGATION_GRANTED" => Ok(Self::DelegationGranted),
            "DELEGATION_REVOKED" => Ok(Self::DelegationRevoked),
            "DECISION_RECORDED" => Ok(Self::DecisionRecorded),
            "ACTION_BLOCKED" => Ok(Self::ActionBlocked),
            "APPROVAL_ESCALATED" => Ok(Self::ApprovalEscalated),
            other => Err(anyhow!("unknown autonomy audit event kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelegationScope {
    pub delegation_scope_id: DelegationScopeId,
    pub workspace_id: String,
    pub goal_id: StewardshipGoalId,
    pub autonomy_level: AutonomyLevel,
    pub allowed_actions: Vec<AutonomyActionKind>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub state: DelegationScopeState,
    pub starts_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub grant_reason: String,
    pub revoke_reason: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl DelegationScope {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        delegation_scope_id: DelegationScopeId,
        workspace_id: impl Into<String>,
        goal_id: StewardshipGoalId,
        autonomy_level: AutonomyLevel,
        allowed_actions: Vec<AutonomyActionKind>,
        allowed_tools: Vec<String>,
        allowed_channels: Vec<String>,
        starts_at: OffsetDateTime,
        expires_at: OffsetDateTime,
        grant_reason: impl Into<String>,
    ) -> Self {
        Self {
            delegation_scope_id,
            workspace_id: workspace_id.into(),
            goal_id,
            autonomy_level,
            allowed_actions,
            allowed_tools,
            allowed_channels,
            state: DelegationScopeState::Active,
            starts_at,
            expires_at,
            grant_reason: grant_reason.into(),
            revoke_reason: String::new(),
            created_at: starts_at,
            updated_at: starts_at,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        ensure!(
            !self.allowed_actions.is_empty(),
            "delegation allowed actions are required"
        );
        ensure!(
            self.expires_at > self.starts_at,
            "delegation expires_at must be after starts_at"
        );
        ensure!(
            !self.grant_reason.trim().is_empty(),
            "delegation grant reason is required"
        );
        if self.state == DelegationScopeState::Revoked {
            ensure!(
                !self.revoke_reason.trim().is_empty(),
                "delegation revoke reason is required"
            );
        }
        Ok(())
    }

    pub fn revoke(&mut self, reason: impl Into<String>, now: OffsetDateTime) {
        self.state = DelegationScopeState::Revoked;
        self.revoke_reason = reason.into();
        self.updated_at = now;
    }

    pub fn expire(&mut self, now: OffsetDateTime) {
        self.state = DelegationScopeState::Expired;
        self.updated_at = now;
    }

    pub fn is_active_at(&self, now: OffsetDateTime) -> bool {
        self.state == DelegationScopeState::Active && now >= self.starts_at && now < self.expires_at
    }

    pub fn covers_action(
        &self,
        kind: &AutonomyActionKind,
        channel_adapter_id: Option<&str>,
        tool_name: Option<&str>,
        now: OffsetDateTime,
    ) -> bool {
        if !self.is_active_at(now) || !self.allowed_actions.contains(kind) {
            return false;
        }
        if let Some(channel_adapter_id) = channel_adapter_id {
            if !self
                .allowed_channels
                .iter()
                .any(|allowed| allowed == channel_adapter_id)
            {
                return false;
            }
        }
        if let Some(tool_name) = tool_name {
            if !self
                .allowed_tools
                .iter()
                .any(|allowed| allowed == tool_name)
            {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomyDecision {
    pub kind: AutonomyDecisionKind,
    pub action_kind: AutonomyActionKind,
    pub reason: String,
    pub decided_at: OffsetDateTime,
}

impl AutonomyDecision {
    pub fn allowed(
        action_kind: AutonomyActionKind,
        reason: impl Into<String>,
        decided_at: OffsetDateTime,
    ) -> Self {
        Self::new(
            AutonomyDecisionKind::Allowed,
            action_kind,
            reason,
            decided_at,
        )
    }

    pub fn draft_only(
        action_kind: AutonomyActionKind,
        reason: impl Into<String>,
        decided_at: OffsetDateTime,
    ) -> Self {
        Self::new(
            AutonomyDecisionKind::DraftOnly,
            action_kind,
            reason,
            decided_at,
        )
    }

    pub fn requires_approval(
        action_kind: AutonomyActionKind,
        reason: impl Into<String>,
        decided_at: OffsetDateTime,
    ) -> Self {
        Self::new(
            AutonomyDecisionKind::RequiresApproval,
            action_kind,
            reason,
            decided_at,
        )
    }

    pub fn blocked(
        action_kind: AutonomyActionKind,
        reason: impl Into<String>,
        decided_at: OffsetDateTime,
    ) -> Self {
        Self::new(
            AutonomyDecisionKind::Blocked,
            action_kind,
            reason,
            decided_at,
        )
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.reason.trim().is_empty(),
            "autonomy decision reason is required"
        );
        Ok(())
    }

    fn new(
        kind: AutonomyDecisionKind,
        action_kind: AutonomyActionKind,
        reason: impl Into<String>,
        decided_at: OffsetDateTime,
    ) -> Self {
        Self {
            kind,
            action_kind,
            reason: reason.into(),
            decided_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutonomyAuditEvent {
    pub autonomy_audit_event_id: AutonomyAuditEventId,
    pub workspace_id: String,
    pub event_kind: AutonomyAuditEventKind,
    pub delegation_scope_id: Option<DelegationScopeId>,
    pub decision: Option<AutonomyDecision>,
    pub evidence: String,
    pub created_at: OffsetDateTime,
}

impl AutonomyAuditEvent {
    pub fn new(
        autonomy_audit_event_id: Uuid,
        workspace_id: impl Into<String>,
        event_kind: AutonomyAuditEventKind,
        delegation_scope_id: Option<DelegationScopeId>,
        decision: Option<AutonomyDecision>,
        evidence: impl Into<String>,
        created_at: OffsetDateTime,
    ) -> Self {
        Self {
            autonomy_audit_event_id: AutonomyAuditEventId(autonomy_audit_event_id),
            workspace_id: workspace_id.into(),
            event_kind,
            delegation_scope_id,
            decision,
            evidence: evidence.into(),
            created_at,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        ensure!(
            !self.evidence.trim().is_empty(),
            "autonomy audit evidence is required"
        );
        if let Some(decision) = &self.decision {
            decision.validate()?;
        }
        Ok(())
    }
}
