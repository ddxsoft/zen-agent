use anyhow::{ensure, Result};
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::KnowledgeFeedbackStorePort;

/// Internal callers supply a trusted owner; no origin/workspace model argument.
pub struct KnowledgeFeedbackService {
    store: Arc<dyn KnowledgeFeedbackStorePort>,
    enabled: tokio::sync::RwLock<bool>,
}
impl KnowledgeFeedbackService {
    pub fn new(store: Arc<dyn KnowledgeFeedbackStorePort>) -> Self {
        Self {
            store,
            enabled: tokio::sync::RwLock::new(false),
        }
    }
    pub async fn set_enabled(&self, enabled: bool) {
        *self.enabled.write().await = enabled;
    }
    pub async fn agent_feedback(
        &self,
        owner: &RetrievalOwner,
        input: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt> {
        self.feedback(owner, KnowledgeFeedbackOrigin::AgentObservation, input)
            .await
    }
    // Only the trusted local control-plane path may call this entry (M3-T3).
    pub(crate) async fn user_feedback(
        &self,
        owner: &RetrievalOwner,
        input: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt> {
        self.feedback(owner, KnowledgeFeedbackOrigin::UserFeedback, input)
            .await
    }
    pub async fn usage(&self, owner: &RetrievalOwner, days: u8) -> Result<KnowledgeUsageReport> {
        let enabled = self.enabled.read().await;
        ensure!(*enabled, "knowledge.feedback_disabled");
        validate_knowledge_feedback_owner(owner)?;
        let query = KnowledgeUsageQuery {
            workspace_id: owner.workspace_id.clone(),
            days,
        };
        query.validate()?;
        let report = self.store.usage(&query).await.map_err(safe_error)?;
        ensure!(
            report.sources.len() <= 20
                && serde_json::to_vec(&report)?.len() <= KNOWLEDGE_USAGE_MAX_BYTES,
            "knowledge.feedback_report_capacity_exceeded"
        );
        Ok(report)
    }
    async fn feedback(
        &self,
        owner: &RetrievalOwner,
        origin: KnowledgeFeedbackOrigin,
        input: &KnowledgeFeedbackInput,
    ) -> Result<KnowledgeFeedbackReceipt> {
        // Disable waits for pending explicit writes; it never deletes labels.
        let enabled = self.enabled.read().await;
        ensure!(*enabled, "knowledge.feedback_disabled");
        validate_knowledge_feedback_owner(owner)?;
        input.validate()?;
        let receipt = self
            .store
            .record_feedback(owner, origin, input)
            .await
            .map_err(safe_error)?;
        ensure!(receipt.stored, "knowledge.feedback_write_unconfirmed");
        Ok(receipt)
    }
}
fn safe_error(error: anyhow::Error) -> anyhow::Error {
    let code = error.to_string();
    if code.starts_with("knowledge.feedback_")
        && code.len() <= 96
        && code
            .bytes()
            .all(|c| c.is_ascii_lowercase() || b"._".contains(&c))
    {
        anyhow::anyhow!(code)
    } else {
        anyhow::anyhow!("knowledge.feedback_store_unavailable")
    }
}
