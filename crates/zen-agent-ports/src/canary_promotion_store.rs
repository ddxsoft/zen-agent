use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::CanaryPromotionRecord;

#[async_trait]
pub trait CanaryPromotionStorePort: Send + Sync {
    async fn append_canary_promotion_record(&self, record: CanaryPromotionRecord) -> Result<()>;

    async fn get_canary_promotion_record(
        &self,
        record_id: String,
    ) -> Result<Option<CanaryPromotionRecord>>;

    async fn list_canary_promotion_records_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> Result<Vec<CanaryPromotionRecord>>;
}
