use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, ModelMessage, ModelMessageRole, ModelToolCall, RuntimeEventKind,
    ToolInputSchema, ToolSpec, UserPromptSubmittedPayload,
};

#[test]
fn llm_domain_smoke() {
    let request = ChatCompletionRequest {
        messages: vec![ModelMessage::system("system"), ModelMessage::user("hello")],
        tools: vec![ToolSpec::native(
            "native.echo",
            "Echoes text",
            ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
        )],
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
        turn_id: String::new(),
        prompt_text: "hello".to_owned(),
    };
    let assistant_payload = AssistantTurnCompletedPayload {
        task_id: String::new(),
        turn_id: String::new(),
        assistant_text: "stub-echo: hello".to_owned(),
    };
    let assistant_tool_replay = ModelMessage::assistant_tool_calls(vec![ModelToolCall {
        tool_call_id: "tool-call-1".to_owned(),
        tool_name: "native.echo".to_owned(),
        arguments_json: "{\"text\":\"hello\"}".to_owned(),
    }]);
    let tool_result_message = ModelMessage::tool(
        "tool-call-1",
        Some("native.echo".to_owned()),
        "{\"echoed_text\":\"hello\"}",
    );

    assert_eq!(request.messages.len(), 2);
    assert_eq!(request.tools.len(), 1);
    assert_eq!(request.tools[0].name, "native.echo");
    match final_result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.role, ModelMessageRole::Assistant);
            assert_eq!(assistant_message.content, "stub-echo: hello");
            assert_eq!(assistant_message.tool_call_id, None);
            assert!(assistant_message.tool_calls.is_empty());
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
    assert_eq!(assistant_tool_replay.role, ModelMessageRole::Assistant);
    assert!(assistant_tool_replay.content.is_empty());
    assert_eq!(assistant_tool_replay.tool_calls.len(), 1);
    assert_eq!(
        assistant_tool_replay.tool_calls[0].tool_call_id,
        "tool-call-1"
    );
    assert_eq!(tool_result_message.role, ModelMessageRole::Tool);
    assert_eq!(
        tool_result_message.tool_call_id.as_deref(),
        Some("tool-call-1")
    );
}
