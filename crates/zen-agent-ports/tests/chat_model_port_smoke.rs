use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, ModelMessage, ModelMessageRole,
};
use zen_agent_ports::ChatModelPort;

struct NoopChatModel;

#[async_trait]
impl ChatModelPort for NoopChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let last_user = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == ModelMessageRole::User)
            .map(|message| message.content.clone())
            .unwrap_or_default();

        Ok(ChatCompletionResult {
            assistant_message: ModelMessage {
                role: ModelMessageRole::Assistant,
                content: format!("noop: {last_user}"),
            },
        })
    }
}

#[tokio::test]
async fn chat_model_port_smoke() -> Result<()> {
    let model = NoopChatModel;
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage {
                role: ModelMessageRole::User,
                content: "hello".to_owned(),
            }],
        })
        .await?;

    assert_eq!(reply.assistant_message.role, ModelMessageRole::Assistant);
    assert_eq!(reply.assistant_message.content, "noop: hello");
    Ok(())
}
