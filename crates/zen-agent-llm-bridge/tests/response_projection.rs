use taiyi_llm_core::{LlmAssistantMessage, LlmContentBlock, LlmResponse, LlmToolCall};
use zen_agent_domain::{ChatCompletionOutcome, NormalizedProviderError};
use zen_agent_llm_bridge::project::llm_response_to_chat_result;

#[test]
fn projects_text_response_to_final_assistant_message() {
    let result = llm_response_to_chat_result(response_with(
        vec![LlmContentBlock::Text("Done.".to_owned())],
        vec![],
    ))
    .expect("text response should project");

    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "Done.");
            assert!(assistant_message.tool_calls.is_empty());
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[test]
fn projects_tool_call_response_preserving_ids_names_and_argument_json() {
    let result = llm_response_to_chat_result(response_with(
        vec![],
        vec![LlmToolCall {
            id: "call_1".to_owned(),
            name: "read_file".to_owned(),
            arguments_json: serde_json::json!({"path": "Cargo.toml"}),
        }],
    ))
    .expect("tool call response should project");

    match result.outcome {
        ChatCompletionOutcome::ToolCalls { tool_calls } => {
            assert_eq!(tool_calls[0].tool_call_id, "call_1");
            assert_eq!(tool_calls[0].tool_name, "read_file");
            assert_eq!(tool_calls[0].arguments_json, r#"{"path":"Cargo.toml"}"#);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[test]
fn projects_thinking_plus_text_response_without_failing() {
    let result = llm_response_to_chat_result(response_with(
        vec![
            LlmContentBlock::Thinking("internal plan".to_owned()),
            LlmContentBlock::Text("Final answer.".to_owned()),
        ],
        vec![],
    ))
    .expect("thinking + text response should project");

    match result.outcome {
        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => {
            assert_eq!(assistant_message.content, "Final answer.");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[test]
fn rejects_empty_response_without_tool_calls_as_schema_mismatch() {
    let error = llm_response_to_chat_result(response_with(vec![], vec![]))
        .expect_err("empty response should be rejected");
    let normalized = error
        .downcast_ref::<NormalizedProviderError>()
        .expect("error should preserve normalized provider error");

    assert_eq!(normalized.category, "schema_mismatch");
}

fn response_with(content: Vec<LlmContentBlock>, tool_calls: Vec<LlmToolCall>) -> LlmResponse {
    LlmResponse {
        message: LlmAssistantMessage {
            content,
            tool_calls,
        },
        usage: None,
        finish_reason: None,
        raw_provider_response: None,
    }
}
