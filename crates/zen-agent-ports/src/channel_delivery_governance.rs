use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    ChannelDeliveryGovernancePolicy, ChannelDeliveryLimitEvidence, ChannelDeliveryQuotaCharge,
    ChannelDeliveryQuotaChargeId, ChannelDeliveryQuotaUsage, ChannelDeliveryRateWindow, ChannelId,
    DeliveryAttemptId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAdmissionRequest {
    pub delivery_attempt_id: DeliveryAttemptId,
    pub workspace_id: String,
    pub channel_id: ChannelId,
    pub body_bytes: u64,
    pub now: OffsetDateTime,
    pub policy: ChannelDeliveryGovernancePolicy,
}

impl ChannelDeliveryAdmissionRequest {
    pub fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            !self.workspace_id.trim().is_empty(),
            "channel delivery admission workspace id must not be empty"
        );
        anyhow::ensure!(
            self.body_bytes > 0,
            "channel delivery admission body bytes must be positive"
        );
        self.policy.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAdmissionOutcome {
    pub rate: ChannelDeliveryLimitEvidence,
    pub quota: ChannelDeliveryLimitEvidence,
    pub charged_message_count: u64,
    pub charged_body_bytes: u64,
    pub replayed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordChannelDeliveryQuotaChargeRequest {
    pub quota_charge_id: ChannelDeliveryQuotaChargeId,
    pub delivery_attempt_id: DeliveryAttemptId,
    pub workspace_id: String,
    pub channel_id: ChannelId,
    pub message_count: u64,
    pub body_bytes: u64,
    pub created_at: OffsetDateTime,
}

impl RecordChannelDeliveryQuotaChargeRequest {
    pub fn validate(&self) -> Result<()> {
        ChannelDeliveryQuotaCharge {
            quota_charge_id: self.quota_charge_id.clone(),
            delivery_attempt_id: self.delivery_attempt_id.clone(),
            workspace_id: self.workspace_id.clone(),
            channel_id: self.channel_id.clone(),
            message_count: self.message_count,
            body_bytes: self.body_bytes,
            created_at: self.created_at,
        }
        .validate()
    }
}

#[async_trait]
pub trait ChannelDeliveryGovernanceStatePort: Send + Sync {
    async fn upsert_channel_delivery_governance_policy(
        &self,
        channel_id: &ChannelId,
        policy: ChannelDeliveryGovernancePolicy,
        now: OffsetDateTime,
    ) -> Result<ChannelDeliveryGovernancePolicy>;

    async fn get_channel_delivery_governance_policy(
        &self,
        channel_id: &ChannelId,
    ) -> Result<Option<ChannelDeliveryGovernancePolicy>>;

    async fn admit_or_expand_channel_delivery(
        &self,
        request: ChannelDeliveryAdmissionRequest,
    ) -> Result<ChannelDeliveryAdmissionOutcome>;

    async fn upsert_channel_delivery_rate_window(
        &self,
        window: ChannelDeliveryRateWindow,
    ) -> Result<ChannelDeliveryRateWindow>;

    async fn get_channel_delivery_rate_window(
        &self,
        workspace_id: &str,
        channel_id: &ChannelId,
        window_started_at: OffsetDateTime,
    ) -> Result<Option<ChannelDeliveryRateWindow>>;

    async fn record_channel_delivery_quota_charge_if_absent(
        &self,
        request: RecordChannelDeliveryQuotaChargeRequest,
    ) -> Result<bool>;

    async fn get_channel_delivery_quota_usage(
        &self,
        workspace_id: &str,
        channel_id: &ChannelId,
        window_started_at: OffsetDateTime,
        window_ends_at: OffsetDateTime,
    ) -> Result<ChannelDeliveryQuotaUsage>;
}
