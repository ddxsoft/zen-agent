use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    EffectiveToolNamePolicy,
};

pub type ChatModelStream =
    std::pin::Pin<Box<dyn tokio_stream::Stream<Item = Result<ChatModelStreamEvent>> + Send>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionCancellationSafety {
    Cooperative,
    BoundedOnly { max_wait: std::time::Duration },
    Unbounded,
}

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

    async fn stream(&self, request: ChatCompletionRequest) -> Result<ChatModelStream> {
        let completion = self.complete(request).await?;
        let mut events = vec![Ok(ChatModelStreamEvent::MessageStarted)];
        match completion.outcome {
            ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
                events.push(Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: assistant_message.content,
                }));
            }
            ChatCompletionOutcome::ToolCalls { tool_calls } => {
                events.push(Ok(ChatModelStreamEvent::ToolCallsReady { tool_calls }));
            }
        }
        events.push(Ok(ChatModelStreamEvent::MessageEnded {
            finish_reason: Some("complete_fallback".to_owned()),
        }));
        Ok(Box::pin(tokio_stream::iter(events)))
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::Passthrough
    }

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

    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Unbounded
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
