use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    Channel, ChannelId, ChannelIdentityBinding, ChannelIdentityBindingId, ChannelThreadBinding,
    DeliveryAttempt, EgressEvent, IngressEvent,
};

#[async_trait]
pub trait ChannelStorePort: Send + Sync {
    async fn upsert_channel(&self, channel: Channel) -> Result<Channel>;
    async fn get_channel(&self, channel_id: &ChannelId) -> Result<Option<Channel>>;
    async fn get_channel_by_adapter_id(&self, adapter_id: &str) -> Result<Option<Channel>>;
    async fn list_channels(&self) -> Result<Vec<Channel>>;
    async fn set_channel_enabled(
        &self,
        channel_id: &ChannelId,
        enabled: bool,
    ) -> Result<Option<Channel>>;
    async fn upsert_identity_binding(
        &self,
        binding: ChannelIdentityBinding,
    ) -> Result<ChannelIdentityBinding>;
    async fn reset_identity_binding(
        &self,
        binding_id: &ChannelIdentityBindingId,
    ) -> Result<Option<ChannelIdentityBinding>>;
    async fn get_identity_binding(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
    ) -> Result<Option<ChannelIdentityBinding>>;
    async fn upsert_thread_binding(
        &self,
        binding: ChannelThreadBinding,
    ) -> Result<ChannelThreadBinding>;
    async fn get_thread_binding(
        &self,
        channel_id: &ChannelId,
        external_thread_id: &str,
    ) -> Result<Option<ChannelThreadBinding>>;
    async fn list_thread_bindings(
        &self,
        channel_id: Option<&ChannelId>,
    ) -> Result<Vec<ChannelThreadBinding>>;
    async fn record_ingress_event(&self, event: IngressEvent) -> Result<IngressEvent>;
    async fn get_ingress_event_by_external_message_id(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<IngressEvent>>;
    async fn record_egress_event(&self, event: EgressEvent) -> Result<EgressEvent>;
    async fn enqueue_delivery_attempt(&self, attempt: DeliveryAttempt) -> Result<DeliveryAttempt>;
    async fn list_delivery_attempts(&self, limit: usize) -> Result<Vec<DeliveryAttempt>>;
}
