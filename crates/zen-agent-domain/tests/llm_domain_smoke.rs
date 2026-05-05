use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, ModelMessage, ModelMessageRole, ModelToolCall, RuntimeEventKind,
    UserPromptSubmittedPayload,
};

#[test]
fn llm_domain_smoke() {
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::system("system"), ModelMessage::user("hello")],
    };
    let final_result = ChatCompletionResult {
        outcome: ChatCompletionOutcome::FinalAssistantMessage {
            assistant_message: ModelMessage::assistant("stub-echo: hello"),
        },
    };
    let tool_result = ChatCompletionResult {
        outcome: ChatCompletionOutcome::ToolCalls {
            tool_calls: vec![ModelToolCall {
                tool_call_id: "tool-call-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                arguments_json: "{\"text\":\"hello\"}".to_owned(),
            }],
        },
    };
    let prompt_payload = UserPromptSubmittedPayload {
        prompt_text: "hello".to_owned(),
    };
    let assistant_payload = AssistantTurnCompletedPayload {
        assistant_text: "stub-echo: hello".to_owned(),
    };

    assert_eq!(request.messages.len(), 2);
    match final_result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.role, ModelMessageRole::Assistant);
            assert_eq!(assistant_message.content, "stub-echo: hello");
            assert_eq!(assistant_message.tool_call_id, None);
        }
        _ => panic!("expected final assistant outcome"),
    }
    match tool_result.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].tool_name, "native.echo");
        }
        _ => panic!("expected tool call outcome"),
    }
    assert_eq!(
        RuntimeEventKind::UserPromptSubmitted.as_str(),
        "UserPromptSubmitted"
    );
    assert_eq!(
        RuntimeEventKind::AssistantTurnCompleted.as_str(),
        "AssistantTurnCompleted"
    );
    assert_eq!(prompt_payload.prompt_text, "hello");
    assert_eq!(assistant_payload.assistant_text, "stub-echo: hello");
}
