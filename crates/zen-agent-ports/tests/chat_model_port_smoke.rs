use anyhow::Result;
use async_trait::async_trait;
use std::time::Duration;
use tokio_stream::StreamExt;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent,
    EffectiveToolNamePolicy, ModelMessage, ModelMessageRole, ModelToolCall, ToolInputSchema,
    ToolSpec,
};
use zen_agent_ports::{ChatModelPort, ModelAttemptContext, ModelRouteDescriptor};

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
            tools: vec![ToolSpec::native(
                "native.echo",
                "Echoes text",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            )],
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
async fn complete_attempt_with_usage_defaults_to_existing_completion_without_usage() -> Result<()> {
    let model = NoopChatModel;
    let route = ModelRouteDescriptor::from_provider_status(
        "primary",
        "configured",
        "configured",
        true,
        false,
        None,
        Duration::from_secs(1),
        Duration::from_secs(1),
    );
    let attempt = ModelAttemptContext::for_route("turn", "call", 1, 0, None, &route);
    let result = model
        .complete_attempt_with_usage(
            ChatCompletionRequest {
                messages: vec![ModelMessage::user("hello")],
                tools: Vec::new(),
            },
            &attempt,
        )
        .await?;
    assert!(result.usage.is_none());
    assert!(matches!(
        result.completion.outcome,
        ChatCompletionOutcome::FinalAssistantMessage { .. }
    ));
    Ok(())
}

#[tokio::test]
async fn chat_model_port_can_return_tool_calls() -> Result<()> {
    let model = NoopChatModel;
    let reply = model
        .complete(ChatCompletionRequest {
            messages: vec![ModelMessage::user("please use tool")],
            tools: vec![ToolSpec::native(
                "native.echo",
                "Echoes text",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            )],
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

#[tokio::test]
async fn chat_model_port_request_exposes_structured_tool_replay() -> Result<()> {
    let request = ChatCompletionRequest {
        messages: vec![
            ModelMessage::user("hello"),
            ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                tool_call_id: "call-1".to_owned(),
                tool_name: "native.echo".to_owned(),
                arguments_json: "{\"text\":\"hello\"}".to_owned(),
            }]),
            ModelMessage::tool(
                "call-1",
                Some("native.echo".to_owned()),
                "{\"echoed_text\":\"hello\"}",
            ),
        ],
        tools: vec![ToolSpec::native(
            "native.echo",
            "Echoes text",
            ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
        )],
    };

    assert_eq!(request.tools.len(), 1);
    assert_eq!(request.messages[1].role, ModelMessageRole::Assistant);
    assert_eq!(request.messages[1].tool_calls.len(), 1);
    assert_eq!(request.messages[2].role, ModelMessageRole::Tool);
    assert_eq!(request.messages[2].tool_call_id.as_deref(), Some("call-1"));
    Ok(())
}

#[tokio::test]
async fn chat_model_port_exposes_normalized_capability_metadata() -> Result<()> {
    let model = NoopChatModel;
    let capabilities = model.capability_metadata();

    assert_eq!(capabilities.provider, "configured");
    assert_eq!(capabilities.model, "configured");
    assert_eq!(capabilities.streaming_state, "unknown");
    assert_eq!(capabilities.tool_calls_state, "supported");
    assert!(capabilities.max_context_units.is_none());
    assert_eq!(
        model.tool_name_policy(),
        EffectiveToolNamePolicy::Passthrough
    );
    Ok(())
}

#[tokio::test]
async fn chat_model_port_default_stream_wraps_final_complete_result() -> Result<()> {
    let model = NoopChatModel;
    let events = model
        .stream(ChatCompletionRequest {
            messages: vec![ModelMessage::user("hello stream")],
            tools: Vec::new(),
        })
        .await?
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<Vec<_>>>()?;

    assert_eq!(
        events,
        vec![
            ChatModelStreamEvent::MessageStarted,
            ChatModelStreamEvent::AssistantTextDelta {
                delta: "noop: hello stream".to_owned(),
            },
            ChatModelStreamEvent::MessageEnded {
                finish_reason: Some("complete_fallback".to_owned()),
            },
        ]
    );
    Ok(())
}

#[tokio::test]
async fn chat_model_port_default_stream_wraps_tool_call_complete_result() -> Result<()> {
    let model = NoopChatModel;
    let events = model
        .stream(ChatCompletionRequest {
            messages: vec![ModelMessage::user("please use tool")],
            tools: vec![ToolSpec::native(
                "native.echo",
                "Echoes text",
                ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
            )],
        })
        .await?
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<Vec<_>>>()?;

    match events.as_slice() {
        [ChatModelStreamEvent::MessageStarted, ChatModelStreamEvent::ToolCallsReady { tool_calls }, ChatModelStreamEvent::MessageEnded { finish_reason }] =>
        {
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].tool_call_id, "noop-tool-call");
            assert_eq!(tool_calls[0].tool_name, "native.echo");
            assert_eq!(finish_reason.as_deref(), Some("complete_fallback"));
        }
        other => panic!("unexpected stream events: {other:?}"),
    }
    Ok(())
}
