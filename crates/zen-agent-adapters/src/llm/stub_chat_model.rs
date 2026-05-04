use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, ModelMessage, ModelMessageRole,
};
use zen_agent_ports::ChatModelPort;

#[derive(Debug, Default, Clone)]
pub struct StubChatModel;

#[async_trait]
impl ChatModelPort for StubChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|item| item.role == ModelMessageRole::User)
            .map(|item| item.content.clone())
            .unwrap_or_default();

        Ok(ChatCompletionResult {
            assistant_message: ModelMessage {
                role: ModelMessageRole::Assistant,
                content: format!("stub-echo: {prompt}"),
            },
        })
    }
}
