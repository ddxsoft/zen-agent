use taiyi_llm_core::{LlmFinishReason, LlmStreamEvent, LlmUsage};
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
