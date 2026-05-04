use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, RuntimeEventKind, UserPromptSubmittedPayload,
};

#[test]
fn llm_domain_smoke() {
    let request = ChatCompletionRequest {
        messages: vec![
            ModelMessage {
                role: ModelMessageRole::System,
                content: "system".to_owned(),
            },
            ModelMessage {
                role: ModelMessageRole::User,
                content: "hello".to_owned(),
            },
        ],
    };
    let result = ChatCompletionResult {
        assistant_message: ModelMessage {
            role: ModelMessageRole::Assistant,
            content: "stub-echo: hello".to_owned(),
        },
    };
    let prompt_payload = UserPromptSubmittedPayload {
        prompt_text: "hello".to_owned(),
    };
    let assistant_payload = AssistantTurnCompletedPayload {
        assistant_text: "stub-echo: hello".to_owned(),
    };

    assert_eq!(request.messages.len(), 2);
    assert_eq!(result.assistant_message.role, ModelMessageRole::Assistant);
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
