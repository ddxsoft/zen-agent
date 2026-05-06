use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult};

#[async_trait]
pub trait ChatModelPort: Send + Sync {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult>;

    fn provider_label(&self) -> String {
        "configured".to_owned()
    }

    fn model_label(&self) -> String {
        "configured".to_owned()
    }

    fn supports_tools(&self) -> bool {
        true
    }

    fn max_context_units(&self) -> Option<u32> {
        None
    }
}
