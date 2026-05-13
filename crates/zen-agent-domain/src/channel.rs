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
    Active,
    Reset,
}

impl ChannelIdentityBindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Reset => "RESET",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelThreadBindingState {
    Active,
    Closed,
}

impl ChannelThreadBindingState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Closed => "CLOSED",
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
        ensure!(!self.adapter_id.trim().is_empty(), "channel adapter id is required");
        ensure!(!self.capabilities.is_empty(), "channel capabilities are required");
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
        ensure!(!self.workspace_id.trim().is_empty(), "workspace id is required");
        Ok(())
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
        ensure!(!self.workspace_id.trim().is_empty(), "workspace id is required");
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
        ensure!(!self.body_text.trim().is_empty(), "egress body text is required");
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
