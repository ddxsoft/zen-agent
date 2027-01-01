use anyhow::Result;
use async_trait::async_trait;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc::Sender;
use tokio_stream::wrappers::ReceiverStream;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, ChatModelStreamEvent, EffectiveToolNamePolicy,
    NormalizedProviderError, ToolNameProjectionSnapshot,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ChatModelPort, ChatModelStream, ModelRouteDescriptor,
};

#[derive(Clone)]
struct PartialFailureStreamModel;

#[async_trait]
impl ChatModelPort for PartialFailureStreamModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("streaming path should be used")
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::MessageStarted),
            Ok(ChatModelStreamEvent::AssistantTextDelta {
                delta: "答".to_owned(),
            }),
            Ok(ChatModelStreamEvent::ToolCallStarted {
                id: "call-1".to_owned(),
                name: "native_fs_list__abc".to_owned(),
            }),
            Ok(ChatModelStreamEvent::ToolCallArgumentsDelta {
                id: "call-1".to_owned(),
                delta: "{\"path\":".to_owned(),
            }),
            Err(anyhow::anyhow!("stream reset")),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "attempt-test".to_owned(),
            model: "partial-failure".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }
}

#[derive(Clone)]
struct UnknownCompletedToolFailureStreamModel;

#[async_trait]
impl ChatModelPort for UnknownCompletedToolFailureStreamModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("streaming path should be used")
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::ToolCallStarted {
                id: "call-unknown".to_owned(),
                name: "invented_tool_name".to_owned(),
            }),
            Ok(ChatModelStreamEvent::ToolCallArgumentsDelta {
                id: "call-unknown".to_owned(),
                delta: "{}".to_owned(),
            }),
            Ok(ChatModelStreamEvent::ToolCallEnded {
                id: "call-unknown".to_owned(),
            }),
            Err(anyhow::anyhow!("trailing reset")),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        PartialFailureStreamModel.capability_metadata()
    }
}

#[derive(Clone, Default)]
struct KnownReadyToolFailureStreamModel {
    calls: Arc<Mutex<u32>>,
}

#[async_trait]
impl ChatModelPort for KnownReadyToolFailureStreamModel {
    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("streaming path should be used")
    }

    async fn stream(&self, request: ChatCompletionRequest) -> Result<ChatModelStream> {
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        if *calls > 1 {
            return Ok(Box::pin(tokio_stream::iter(vec![
                Ok(ChatModelStreamEvent::AssistantTextDelta {
                    delta: "recovered".to_owned(),
                }),
                Ok(ChatModelStreamEvent::MessageEnded {
                    finish_reason: Some("stop".to_owned()),
                }),
            ])));
        }
        let projection =
            ToolNameProjectionSnapshot::build(self.tool_name_policy(), &["native.echo".into()])?;
        let tool_name = projection
            .wire_for_canonical("native.echo")
            .unwrap()
            .to_owned();
        assert!(request.tools.iter().any(|tool| tool.name == tool_name));
        Ok(Box::pin(tokio_stream::iter(vec![
            Ok(ChatModelStreamEvent::ToolCallsReady {
                tool_calls: vec![zen_agent_domain::ModelToolCall {
                    tool_call_id: "call-known".to_owned(),
                    tool_name,
                    arguments_json: serde_json::json!({ "text": "tool-ok" }).to_string(),
                }],
            }),
            Err(anyhow::anyhow!("trailing reset")),
        ])))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        PartialFailureStreamModel.capability_metadata()
    }
}

#[derive(Clone, Default)]
struct IdleStreamModel {
    stream_guards: Arc<Mutex<Vec<Sender<Result<ChatModelStreamEvent>>>>>,
}

#[async_trait]
impl ChatModelPort for IdleStreamModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        unreachable!("streaming path should be used")
    }

    async fn stream(&self, _request: ChatCompletionRequest) -> Result<ChatModelStream> {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        self.stream_guards
            .lock()
            .expect("stream guard lock")
            .push(tx);
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        PartialFailureStreamModel.capability_metadata()
    }

    fn primary_route(&self) -> ModelRouteDescriptor {
        ModelRouteDescriptor::from_provider_status(
            "primary",
            "attempt-test",
            "idle-stream",
            true,
            true,
            None,
            Duration::from_secs(1),
            Duration::from_millis(20),
        )
    }
}

#[tokio::test]
async fn stream_failure_reports_committed_text_and_incomplete_tool_fragment() -> Result<()> {
    let database_url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!(
                "zen-agent-model-attempt-{}.db",
                uuid::Uuid::new_v4()
            ))
            .display()
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_app_with_chat_model(PartialFailureStreamModel)
        .await?;
    let started = service.session().start_session().await?;

    let error = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await
        .expect_err("stream failure should fail the turn");
    let rendered = error.to_string();
    assert!(rendered.contains("visible_text_units=1"));
    assert!(rendered.contains("incomplete_tool_fragment=true"));

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 1)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "AssistantDelta")
            .count(),
        1
    );
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ToolCallStarted"));
    let interrupted = events
        .iter()
        .find(|event| event.event_kind == "AssistantTurnInterrupted")
        .expect("interrupted terminal event");
    let payload: zen_agent_domain::AssistantTurnInterruptedPayload =
        serde_json::from_str(&interrupted.payload_json)?;
    assert_eq!(payload.partial_text, "答");
    assert!(payload.partial_output_preserved);
    let interrupted_index = events
        .iter()
        .position(|event| event.event_kind == "AssistantTurnInterrupted")
        .expect("interrupted index");
    assert_eq!(events[interrupted_index + 1].event_kind, "TaskStateChanged");
    Ok(())
}

#[tokio::test]
async fn completed_unknown_tool_name_is_not_retained_as_attempt_evidence() -> Result<()> {
    let database_url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!(
                "zen-agent-model-attempt-{}.db",
                uuid::Uuid::new_v4()
            ))
            .display()
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_app_with_chat_model(UnknownCompletedToolFailureStreamModel)
        .await?;
    let started = service.session().start_session().await?;

    let error = service
        .session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await
        .expect_err("trailing stream error should fail the turn");
    let rendered = error.to_string();
    assert!(rendered.contains("completed_tool_calls=0"));
    assert!(rendered.contains("incomplete_tool_fragment=false"));
    Ok(())
}

#[tokio::test]
async fn completed_callable_tool_is_retained_when_stream_fails_afterward() -> Result<()> {
    let database_url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!(
                "zen-agent-model-attempt-{}.db",
                uuid::Uuid::new_v4()
            ))
            .display()
    );
    let model = KnownReadyToolFailureStreamModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await?;
    assert_eq!(*model.calls.lock().expect("calls lock"), 2);
    assert_eq!(result.assistant_text, "recovered");
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ToolCallStarted")
            .count(),
        1
    );
    let completed = events
        .iter()
        .find(|event| event.event_kind == "ToolCallCompleted")
        .expect("the accepted wire name must be decoded before dispatch");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&completed.payload_json)?["tool_name"],
        "native.echo"
    );
    Ok(())
}

#[tokio::test]
async fn stream_idle_timeout_is_normalized_and_has_empty_attempt_evidence() -> Result<()> {
    let database_url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!(
                "zen-agent-model-attempt-{}.db",
                uuid::Uuid::new_v4()
            ))
            .display()
    );
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .build_app_with_chat_model(IdleStreamModel::default())
        .await?;
    let started = service.session().start_session().await?;

    let error = service
        .session()
        .submit_prompt(started.session_id, "hello".to_owned())
        .await
        .expect_err("idle stream should time out");
    assert!(error.chain().any(|cause| {
        cause
            .downcast_ref::<NormalizedProviderError>()
            .is_some_and(|normalized| normalized.category == "timeout")
    }));
    let rendered = error.to_string();
    assert!(rendered.contains("model stream idle timeout after 20 ms"));
    assert!(rendered.contains("visible_text_units=0"));
    assert!(rendered.contains("completed_tool_calls=0"));
    assert!(rendered.contains("incomplete_tool_fragment=false"));
    Ok(())
}
