use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::ChatModelPort;

const PROVIDER_TOOL_CALL_ID: &str = "11111111-1111-4111-8111-111111111111";

#[tokio::test]
async fn model_path_recovers_literal_native_tool_name_without_policy_reject() -> Result<()> {
    let model = LiteralNativeThenRecoverChatModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please call a tool".to_owned(),
        )
        .await?;

    assert_eq!(reply.assistant_text, "recovered after invalid tool name");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(!reply.assistant_text.contains("policy rejected tool: native"));

    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native");
    assert_eq!(tool_calls[0].lifecycle_state, "FAILED");
    assert_eq!(
        tool_calls[0].tool_call_id,
        PROVIDER_TOOL_CALL_ID,
        "journal/record should keep provider tool_call_id"
    );
    let output = tool_calls[0]
        .output_json
        .as_deref()
        .expect("reject output");
    assert!(output.contains("unknown_or_invisible_tool"));
    assert!(output.contains("not a visible tool"));

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"ToolCallRequested"));
    assert!(event_types.contains(&"ToolCallCompleted"));
    assert!(
        !event_types.contains(&"BudgetCharged"),
        "unknown/invisible reject must not charge budget"
    );
    assert!(
        !events.iter().any(|event| {
            event.event_kind == "PolicyDecisionRecorded"
                && event.payload_json.contains("native")
                && event.payload_json.contains("reject")
        }),
        "gate must run before policy for literal native"
    );

    let completed = events
        .iter()
        .find(|event| event.event_kind == "ToolCallCompleted")
        .expect("ToolCallCompleted");
    let payload: serde_json::Value = serde_json::from_str(&completed.payload_json)?;
    assert_eq!(payload["tool_call_id"], PROVIDER_TOOL_CALL_ID);
    assert_eq!(payload["tool_name"], "native");
    assert_eq!(payload["outcome"], "REJECTED");

    assert_eq!(model.call_count(), 2);
    Ok(())
}

/// Operator `tool:` path keeps gate off (`visible_tool_names: None`).
/// Full regression lives in `tool_approval_runtime_smoke` (`tool:unknown.tool`).
#[tokio::test]
async fn operator_unknown_tool_still_policy_rejects() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:unknown.tool {"value":"hello"}"#.to_owned(),
        )
        .await
        .expect_err("operator unknown tool should remain policy rejected");

    assert!(err
        .to_string()
        .contains("policy rejected tool: unknown.tool"));
    Ok(())
}

#[derive(Clone, Default)]
struct LiteralNativeThenRecoverChatModel {
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

impl LiteralNativeThenRecoverChatModel {
    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ChatModelPort for LiteralNativeThenRecoverChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let call_index = self.calls.fetch_add(1, Ordering::SeqCst);
        self.requests
            .lock()
            .expect("requests mutex")
            .push(request.clone());

        if call_index == 0 {
            assert!(
                !request.tools.is_empty(),
                "first completion should advertise tools"
            );
            assert!(
                request
                    .tools
                    .iter()
                    .any(|tool| tool.name == "native.fs.list" || tool.name == "native.echo"),
                "visible tools should include native.fs.list or native.echo; got {:?}",
                request
                    .tools
                    .iter()
                    .map(|tool| tool.name.as_str())
                    .collect::<Vec<_>>()
            );
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: PROVIDER_TOOL_CALL_ID.to_owned(),
                        tool_name: "native".to_owned(),
                        arguments_json: "{}".to_owned(),
                    }],
                },
            });
        }

        let last = request
            .messages
            .last()
            .expect("second completion should include tool result message");
        assert_eq!(last.role, ModelMessageRole::Tool);
        assert_eq!(
            last.tool_call_id.as_deref(),
            Some(PROVIDER_TOOL_CALL_ID),
            "tool result must reuse provider tool_call_id"
        );
        assert!(
            last.content.contains("unknown_or_invisible_tool"),
            "tool result missing contract error: {}",
            last.content
        );
        assert!(
            last.content.contains("not a visible tool"),
            "tool result missing guidance: {}",
            last.content
        );

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("recovered after invalid tool name"),
            },
        })
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "visible-tool-contract".to_owned()
    }
}
