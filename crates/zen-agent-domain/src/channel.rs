use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::SessionId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelIdentityBindingId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelThreadBindingId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IngressEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EgressEventId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeliveryAttemptId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelBindingDecisionId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelIngressDiagnosticId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelKind {
    Feishu,
    Email,
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feishu => "FEISHU",
            Self::Email => "EMAIL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelState {
    Disabled,
    Enabled,
}

impl ChannelState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "DISABLED",
            Self::Enabled => "ENABLED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelCapability {
    InboundText,
    OutboundText,
}

impl ChannelCapability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InboundText => "INBOUND_TEXT",
            Self::OutboundText => "OUTBOUND_TEXT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelRiskClass {
    TeamCollaboration,
    AsyncPersonal,
}

impl ChannelRiskClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TeamCollaboration => "TEAM_COLLABORATION",
            Self::AsyncPersonal => "ASYNC_PERSONAL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelIdentityBindingState {
    Unbound,
    ReviewNeeded,
    Active,
    Rejected,
    Reset,
}

impl ChannelIdentityBindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unbound => "UNBOUND",
            Self::ReviewNeeded => "REVIEW_NEEDED",
            Self::Active => "ACTIVE",
            Self::Rejected => "REJECTED",
            Self::Reset => "RESET",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelThreadBindingState {
    Unbound,
    ReviewNeeded,
    Active,
    Rejected,
    Reset,
    Closed,
}

impl ChannelThreadBindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unbound => "UNBOUND",
            Self::ReviewNeeded => "REVIEW_NEEDED",
            Self::Active => "ACTIVE",
            Self::Rejected => "REJECTED",
            Self::Reset => "RESET",
            Self::Closed => "CLOSED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelBindingDecisionKind {
    Observed,
    Approved,
    Rejected,
    Reset,
    Rebound,
}

impl ChannelBindingDecisionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Observed => "OBSERVED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Reset => "RESET",
            Self::Rebound => "REBOUND",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngressEventKind {
    MessageReceived,
}

impl IngressEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MessageReceived => "MESSAGE_RECEIVED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EgressEventKind {
    AssistantResponse,
}

impl EgressEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AssistantResponse => "ASSISTANT_RESPONSE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryAttemptState {
    Queued,
    Sent,
    Failed,
}

impl DeliveryAttemptState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Sent => "SENT",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub channel_id: ChannelId,
    pub kind: ChannelKind,
    pub adapter_id: String,
    pub state: ChannelState,
    pub risk_class: ChannelRiskClass,
    pub capabilities: Vec<ChannelCapability>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl Channel {
    pub fn new(
        channel_id: ChannelId,
        kind: ChannelKind,
        adapter_id: impl Into<String>,
        risk_class: ChannelRiskClass,
        capabilities: Vec<ChannelCapability>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            channel_id,
            kind,
            adapter_id: adapter_id.into(),
            state: ChannelState::Disabled,
            risk_class,
            capabilities,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.adapter_id.trim().is_empty(),
            "channel adapter id is required"
        );
        ensure!(
            !self.capabilities.is_empty(),
            "channel capabilities are required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelIdentityBinding {
    pub identity_binding_id: ChannelIdentityBindingId,
    pub channel_id: ChannelId,
    pub external_user_id: String,
    pub workspace_id: String,
    pub state: ChannelIdentityBindingState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ChannelIdentityBinding {
    pub fn new(
        identity_binding_id: Uuid,
        channel_id: ChannelId,
        external_user_id: impl Into<String>,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            identity_binding_id: ChannelIdentityBindingId(identity_binding_id),
            channel_id,
            external_user_id: external_user_id.into(),
            workspace_id: workspace_id.into(),
            state: ChannelIdentityBindingState::Active,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "external user id is required"
        );
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        Ok(())
    }

    pub fn unbound(
        identity_binding_id: Uuid,
        channel_id: ChannelId,
        external_user_id: impl Into<String>,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            identity_binding_id: ChannelIdentityBindingId(identity_binding_id),
            channel_id,
            external_user_id: external_user_id.into(),
            workspace_id: workspace_id.into(),
            state: ChannelIdentityBindingState::Unbound,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelThreadBinding {
    pub thread_binding_id: ChannelThreadBindingId,
    pub channel_id: ChannelId,
    pub external_thread_id: String,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub state: ChannelThreadBindingState,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ChannelThreadBinding {
    pub fn new(
        thread_binding_id: Uuid,
        channel_id: ChannelId,
        external_thread_id: impl Into<String>,
        session_id: SessionId,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            thread_binding_id: ChannelThreadBindingId(thread_binding_id),
            channel_id,
            external_thread_id: external_thread_id.into(),
            session_id,
            workspace_id: workspace_id.into(),
            state: ChannelThreadBindingState::Active,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "external thread id is required"
        );
        ensure!(
            !self.workspace_id.trim().is_empty(),
            "workspace id is required"
        );
        Ok(())
    }

    pub fn review_needed(
        thread_binding_id: Uuid,
        channel_id: ChannelId,
        external_thread_id: impl Into<String>,
        session_id: SessionId,
        workspace_id: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            thread_binding_id: ChannelThreadBindingId(thread_binding_id),
            channel_id,
            external_thread_id: external_thread_id.into(),
            session_id,
            workspace_id: workspace_id.into(),
            state: ChannelThreadBindingState::ReviewNeeded,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelBindingDecision {
    pub binding_decision_id: ChannelBindingDecisionId,
    pub channel_id: ChannelId,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub identity_binding_id: Option<ChannelIdentityBindingId>,
    pub thread_binding_id: Option<ChannelThreadBindingId>,
    pub decision_kind: ChannelBindingDecisionKind,
    pub reason: String,
    pub operator_id: String,
    pub created_at: OffsetDateTime,
}

impl ChannelBindingDecision {
    pub fn approved(
        binding_decision_id: ChannelBindingDecisionId,
        channel_id: ChannelId,
        external_user_id: impl Into<String>,
        external_thread_id: impl Into<String>,
        identity_binding_id: Option<ChannelIdentityBindingId>,
        thread_binding_id: Option<ChannelThreadBindingId>,
        reason: impl Into<String>,
        operator_id: impl Into<String>,
        created_at: OffsetDateTime,
    ) -> Self {
        Self {
            binding_decision_id,
            channel_id,
            external_user_id: external_user_id.into(),
            external_thread_id: external_thread_id.into(),
            identity_binding_id,
            thread_binding_id,
            decision_kind: ChannelBindingDecisionKind::Approved,
            reason: reason.into(),
            operator_id: operator_id.into(),
            created_at,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "binding decision external user id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "binding decision external thread id is required"
        );
        ensure!(
            !self.reason.trim().is_empty(),
            "binding decision reason is required"
        );
        ensure!(
            !self.operator_id.trim().is_empty(),
            "binding decision operator id is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelIngressDiagnostic {
    pub ingress_diagnostic_id: ChannelIngressDiagnosticId,
    pub channel_id: ChannelId,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub cursor: String,
    pub payload_hash: String,
    pub received_at: OffsetDateTime,
    pub normalized_at: OffsetDateTime,
    pub duplicate_reason: Option<String>,
    pub out_of_order_reason: Option<String>,
    pub attachment_skipped_reason: Option<String>,
    pub binding_decision_id: Option<ChannelBindingDecisionId>,
    pub degraded_marker: Option<String>,
}

impl ChannelIngressDiagnostic {
    pub fn new(
        ingress_diagnostic_id: ChannelIngressDiagnosticId,
        channel_id: ChannelId,
        external_message_id: impl Into<String>,
        external_thread_id: impl Into<String>,
        external_user_id: impl Into<String>,
        cursor: impl Into<String>,
        payload_hash: impl Into<String>,
        received_at: OffsetDateTime,
        normalized_at: OffsetDateTime,
    ) -> Self {
        Self {
            ingress_diagnostic_id,
            channel_id,
            external_message_id: external_message_id.into(),
            external_thread_id: external_thread_id.into(),
            external_user_id: external_user_id.into(),
            cursor: cursor.into(),
            payload_hash: payload_hash.into(),
            received_at,
            normalized_at,
            duplicate_reason: None,
            out_of_order_reason: None,
            attachment_skipped_reason: None,
            binding_decision_id: None,
            degraded_marker: None,
        }
    }

    pub fn with_attachment_skipped_reason(mut self, reason: impl Into<String>) -> Self {
        self.attachment_skipped_reason = Some(reason.into());
        self
    }

    pub fn with_binding_decision_id(
        mut self,
        binding_decision_id: ChannelBindingDecisionId,
    ) -> Self {
        self.binding_decision_id = Some(binding_decision_id);
        self
    }

    pub fn with_duplicate_reason(mut self, reason: impl Into<String>) -> Self {
        self.duplicate_reason = Some(reason.into());
        self
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_message_id.trim().is_empty(),
            "ingress diagnostic external message id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "ingress diagnostic external thread id is required"
        );
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "ingress diagnostic external user id is required"
        );
        ensure!(
            !self.payload_hash.trim().is_empty(),
            "ingress diagnostic payload hash is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngressEvent {
    pub ingress_event_id: IngressEventId,
    pub channel_id: ChannelId,
    pub kind: IngressEventKind,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub text: String,
    pub attachments_json: String,
    pub created_at: OffsetDateTime,
}

impl IngressEvent {
    pub fn received_text(
        ingress_event_id: Uuid,
        channel_id: ChannelId,
        external_message_id: impl Into<String>,
        external_thread_id: impl Into<String>,
        external_user_id: impl Into<String>,
        text: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            ingress_event_id: IngressEventId(ingress_event_id),
            channel_id,
            kind: IngressEventKind::MessageReceived,
            external_message_id: external_message_id.into(),
            external_thread_id: external_thread_id.into(),
            external_user_id: external_user_id.into(),
            text: text.into(),
            attachments_json: "[]".to_owned(),
            created_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.external_message_id.trim().is_empty(),
            "external message id is required"
        );
        ensure!(
            !self.external_thread_id.trim().is_empty(),
            "external thread id is required"
        );
        ensure!(
            !self.external_user_id.trim().is_empty(),
            "external user id is required"
        );
        ensure!(!self.text.trim().is_empty(), "ingress text is required");
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressEvent {
    pub egress_event_id: EgressEventId,
    pub channel_id: ChannelId,
    pub thread_binding_id: ChannelThreadBindingId,
    pub kind: EgressEventKind,
    pub body_text: String,
    pub created_at: OffsetDateTime,
}

impl EgressEvent {
    pub fn assistant_response(
        egress_event_id: Uuid,
        channel_id: ChannelId,
        thread_binding_id: ChannelThreadBindingId,
        body_text: impl Into<String>,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            egress_event_id: EgressEventId(egress_event_id),
            channel_id,
            thread_binding_id,
            kind: EgressEventKind::AssistantResponse,
            body_text: body_text.into(),
            created_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.body_text.trim().is_empty(),
            "egress body text is required"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryAttempt {
    pub delivery_attempt_id: DeliveryAttemptId,
    pub egress_event_id: EgressEventId,
    pub state: DeliveryAttemptState,
    pub details: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl DeliveryAttempt {
    pub fn queued(
        delivery_attempt_id: Uuid,
        egress_event_id: EgressEventId,
        now: OffsetDateTime,
    ) -> Self {
        Self {
            delivery_attempt_id: DeliveryAttemptId(delivery_attempt_id),
            egress_event_id,
            state: DeliveryAttemptState::Queued,
            details: String::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn validate(&self) -> Result<()> {
        Ok(())
    }
}
