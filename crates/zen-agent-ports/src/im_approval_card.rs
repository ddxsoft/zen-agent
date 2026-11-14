use anyhow::Result;
use async_trait::async_trait;
use std::collections::BTreeSet;
use time::OffsetDateTime;
use zen_agent_domain::{ApprovalScope, RedactedApprovalSummary, ScopedApprovalRequestId, UserId};

#[derive(Clone)]
pub struct ImCardRecipient {
    pub provider: String,
    pub app_id: String,
    pub tenant_key: String,
    pub open_id: String,
}

#[derive(Clone)]
pub struct ApprovalCardSend {
    pub request_id: ScopedApprovalRequestId,
    pub approver_user_id: UserId,
    pub recipient: ImCardRecipient,
    pub summary: RedactedApprovalSummary,
    pub legal_scopes: BTreeSet<ApprovalScope>,
    pub expires_at: OffsetDateTime,
    pub expected_updated_at: OffsetDateTime,
    pub card_nonce: String,
}

pub struct ApprovalCardUpdate {
    pub request_id: ScopedApprovalRequestId,
    pub approver_user_id: UserId,
    pub provider: String,
    pub provider_message_id: String,
    pub terminal_state: String,
    pub expected_updated_at: OffsetDateTime,
}

pub struct ApprovalCardDelivery {
    pub provider_message_id: String,
}

#[async_trait]
pub trait ImApprovalCardPort: Send + Sync {
    async fn send_card(&self, send: ApprovalCardSend) -> Result<ApprovalCardDelivery>;
    async fn update_card(&self, update: ApprovalCardUpdate) -> Result<ApprovalCardDelivery>;
}
