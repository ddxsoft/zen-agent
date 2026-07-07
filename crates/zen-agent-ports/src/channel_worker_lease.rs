use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::ChannelDeliveryWorkerLeaseRecord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelWorkerLeaseAcquireRequest {
    pub lease_name: String,
    pub holder_id: String,
    pub now: OffsetDateTime,
    pub ttl: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelWorkerLeaseAcquireResult {
    pub acquired: bool,
    pub record: Option<ChannelDeliveryWorkerLeaseRecord>,
    pub contention_state: String,
    pub backoff_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelWorkerLeaseTickRecordRequest {
    pub lease_name: String,
    pub holder_id: String,
    pub started_at: OffsetDateTime,
    pub finished_at: OffsetDateTime,
    pub result_summary: String,
}

#[async_trait]
pub trait ChannelWorkerLeasePort: Send + Sync {
    async fn acquire_or_renew_channel_delivery_worker_lease(
        &self,
        request: ChannelWorkerLeaseAcquireRequest,
    ) -> Result<ChannelWorkerLeaseAcquireResult>;

    async fn release_channel_delivery_worker_lease(
        &self,
        lease_name: &str,
        holder_id: &str,
        now: OffsetDateTime,
    ) -> Result<()>;

    async fn record_channel_delivery_worker_tick(
        &self,
        request: ChannelWorkerLeaseTickRecordRequest,
    ) -> Result<Option<ChannelDeliveryWorkerLeaseRecord>>;

    async fn get_channel_delivery_worker_lease(
        &self,
        lease_name: &str,
    ) -> Result<Option<ChannelDeliveryWorkerLeaseRecord>>;
}
