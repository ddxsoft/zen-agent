use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult};

#[async_trait]
pub trait ChatModelPort: Send + Sync {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult>;
}
