use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, MemoryRecord,
    ModelMessage,
};
use zen_agent_ports::ChatModelPort;

pub(crate) fn render_memory_context(memories: &[MemoryRecord]) -> String {
    if memories.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nKnown memory blocks:\n");
    for memory in memories {
        rendered.push_str(&format!(
            "- {} MEMORY | {}: {}\n",
            memory.scope.as_str(),
            memory.title,
            memory.content
        ));
    }
    rendered
}

pub trait CapturedMessagesPort {
    fn captured_messages(&self) -> Vec<ModelMessage>;
}

#[derive(Debug, Clone, Default)]
pub struct RecordingChatModel {
    last_messages: Arc<Mutex<Vec<ModelMessage>>>,
}

#[async_trait]
impl ChatModelPort for RecordingChatModel {
    async fn complete(
        &self,
        request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        *self
            .last_messages
            .lock()
            .expect("recording model mutex poisoned") = request.messages.clone();

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("captured"),
            },
        })
    }
}

impl CapturedMessagesPort for RecordingChatModel {
    fn captured_messages(&self) -> Vec<ModelMessage> {
        self.last_messages
            .lock()
            .expect("recording model mutex poisoned")
            .clone()
    }
}
