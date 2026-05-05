use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::GatewaySessionBindingRecord;

#[async_trait]
pub trait GatewayBindingStorePort: Send + Sync {
    async fn get_binding(
        &self,
        gateway_name: &str,
        external_thread_id: &str,
    ) -> Result<Option<GatewaySessionBindingRecord>>;

    async fn upsert_binding(
        &self,
        binding: GatewaySessionBindingRecord,
    ) -> Result<GatewaySessionBindingRecord>;
}
