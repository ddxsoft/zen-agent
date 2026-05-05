use anyhow::Result;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ModelMessage, ModelMessageRole,
};
use zen_agent_ports::ChatModelPort;

#[tokio::test]
async fn stub_chat_model_returns_deterministic_assistant_reply() -> Result<()> {
    let model = zen_agent_adapters::StubChatModel::default();
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![
                ModelMessage::system("system"),
                ModelMessage::user("hello world"),
            ],
            tools: vec![],
        })
        .await?;

    match reply.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.role, ModelMessageRole::Assistant);
            assert_eq!(assistant_message.content, "stub-echo: hello world");
        }
        _ => panic!("expected final assistant reply"),
    }
    Ok(())
}

#[tokio::test]
async fn stub_chat_model_can_request_tool_call() -> Result<()> {
    let model = zen_agent_adapters::StubChatModel::default();
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("please use a tool to echo hello")],
            tools: vec![],
        })
        .await?;

    match reply.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].tool_name, "native.echo");
        }
        _ => panic!("expected tool call reply"),
    }
    Ok(())
}
