use anyhow::Result;
use zen_agent_domain::{ChatCompletionRequest, ModelMessage, ModelMessageRole};
use zen_agent_ports::ChatModelPort;

#[tokio::test]
async fn stub_chat_model_returns_deterministic_assistant_reply() -> Result<()> {
    let model = zen_agent_adapters::StubChatModel::default();
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![
                ModelMessage {
                    role: ModelMessageRole::System,
                    content: "system".to_owned(),
                },
                ModelMessage {
                    role: ModelMessageRole::User,
                    content: "hello world".to_owned(),
                },
            ],
        })
        .await?;

    assert_eq!(reply.assistant_message.role, ModelMessageRole::Assistant);
    assert_eq!(reply.assistant_message.content, "stub-echo: hello world");
    Ok(())
}
