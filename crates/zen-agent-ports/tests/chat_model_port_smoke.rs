use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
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

        if last_user.contains("tool") {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "noop-tool-call".to_owned(),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: "{\"text\":\"hello\"}".to_owned(),
                    }],
                },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(format!("noop: {last_user}")),
            },
        })
    }
}

#[tokio::test]
async fn chat_model_port_smoke() -> Result<()> {
    let model = NoopChatModel;
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello")],
        })
        .await?;

    match reply.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.role, ModelMessageRole::Assistant);
            assert_eq!(assistant_message.content, "noop: hello");
        }
        _ => panic!("expected final assistant reply"),
    }
    Ok(())
}

#[tokio::test]
async fn chat_model_port_can_return_tool_calls() -> Result<()> {
    let model = NoopChatModel;
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("please use tool")],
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
