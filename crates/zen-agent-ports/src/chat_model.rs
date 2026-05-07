use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatModelCapabilityMetadata {
    pub provider: String,
    pub model: String,
    pub streaming_state: String,
    pub streaming_unsupported_reason: Option<String>,
    pub tool_calls_state: String,
    pub tool_calls_unsupported_reason: Option<String>,
    pub max_context_units: Option<u32>,
}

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

    fn supports_streaming(&self) -> bool {
        false
    }

    fn max_context_units(&self) -> Option<u32> {
        None
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: self.provider_label(),
            model: self.model_label(),
            streaming_state: "unknown".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: if self.supports_tools() {
                "supported".to_owned()
            } else {
                "unsupported".to_owned()
            },
            tool_calls_unsupported_reason: None,
            max_context_units: self.max_context_units(),
        }
    }
}
