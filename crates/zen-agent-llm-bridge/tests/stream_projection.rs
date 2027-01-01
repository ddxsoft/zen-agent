use std::collections::BTreeMap;

use taiyi_llm_core::{LlmError, LlmFailureKind, LlmFinishReason, LlmStreamEvent, LlmUsage};
use zen_agent_llm_bridge::stream::{project_stream_event, ZenAgentStreamProjection};

#[test]
fn projects_text_delta_usage_and_finish_reason() {
    assert_eq!(
        project_stream_event(LlmStreamEvent::MessageStart),
        Some(ZenAgentStreamProjection::MessageStarted)
    );
    assert_eq!(
        project_stream_event(LlmStreamEvent::TextDelta("Hel".to_string())),
        Some(ZenAgentStreamProjection::AssistantTextDelta {
            delta: "Hel".to_string()
        })
    );
    assert_eq!(
        project_stream_event(LlmStreamEvent::Usage(LlmUsage {
            input_tokens: Some(8),
            output_tokens: Some(2),
            total_tokens: Some(10),
            ..Default::default()
        })),
        Some(ZenAgentStreamProjection::Usage {
            input_tokens: Some(8),
            output_tokens: Some(2),
            total_tokens: Some(10),
        })
    );
    assert_eq!(
        project_stream_event(LlmStreamEvent::MessageEnd {
            finish_reason: Some(LlmFinishReason::Stop),
        }),
        Some(ZenAgentStreamProjection::MessageEnded {
            finish_reason: Some("stop".to_owned())
        })
    );
}

#[test]
fn tool_arguments_delta_round_trips_by_tool_call_id() {
    let events = vec![
        LlmStreamEvent::ToolCallStart {
            id: "call-search-1".to_owned(),
            name: "web_search".to_owned(),
        },
        LlmStreamEvent::ToolCallArgumentsDelta {
            id: "call-search-1".to_owned(),
            delta: "{\"query\"".to_owned(),
        },
        LlmStreamEvent::ToolCallArgumentsDelta {
            id: "call-search-1".to_owned(),
            delta: ":\"taiyi llm\"}".to_owned(),
        },
        LlmStreamEvent::ToolCallEnd {
            id: "call-search-1".to_owned(),
        },
    ];

    let mut assembled = BTreeMap::<String, String>::new();
    for event in events {
        if let Some(ZenAgentStreamProjection::ToolCallArgumentsDelta { id, delta }) =
            project_stream_event(event)
        {
            assembled.entry(id).or_default().push_str(&delta);
        }
    }

    assert_eq!(
        assembled.get("call-search-1").map(String::as_str),
        Some(r#"{"query":"taiyi llm"}"#)
    );
}

#[test]
fn projects_stream_provider_error_without_secret_payload() {
    let projection = zen_agent_llm_bridge::stream::project_stream_error(LlmError::provider(
        LlmFailureKind::Transient,
        Some("openai-compatible".to_owned()),
        Some("gpt-4o-mini".to_owned()),
        Some(502),
        Some("upstream closed stream after partial output".to_owned()),
        None,
    ));

    assert_eq!(
        projection,
        ZenAgentStreamProjection::ProviderError {
            failure_kind: "transient".to_owned(),
            status: Some(502),
            retry_after_ms: None,
            diagnostic: Some("upstream closed stream after partial output".to_owned()),
        }
    );
    assert!(!format!("{projection:?}").contains("api_key"));
    assert!(!format!("{projection:?}").contains("Bearer "));
}
