use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, EffectiveToolNamePolicy,
    ModelMessage, ModelMessageRole, ModelToolCall,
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
        .submit_prompt(started.session_id.clone(), "please call a tool".to_owned())
        .await?;

    assert_eq!(reply.assistant_text, "recovered after invalid tool name");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(!reply
        .assistant_text
        .contains("policy rejected tool: native"));

    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native");
    assert_eq!(tool_calls[0].lifecycle_state, "FAILED");
    assert_eq!(
        tool_calls[0].tool_call_id, PROVIDER_TOOL_CALL_ID,
        "journal/record should keep provider tool_call_id"
    );
    let output = tool_calls[0].output_json.as_deref().expect("reject output");
    assert!(output.contains("unknown_or_invisible_tool"));
    assert!(output.contains("not a visible tool"));
    let payload: serde_json::Value = serde_json::from_str(output)?;
    let suggested = payload["suggested_exact_names"]
        .as_array()
        .expect("suggested_exact_names");
    let suggested_names: Vec<&str> = suggested
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert!(
        !suggested_names.is_empty()
            && suggested_names
                .iter()
                .all(|name| name.contains("__") && !name.contains('.')),
        "expected provider-safe suggestions, got {suggested_names:?}"
    );
    let callable_names = payload["callable_tool_names"]
        .as_array()
        .expect("callable_tool_names");
    assert!(callable_names.iter().all(|name| {
        name.as_str()
            .is_some_and(|name| name.contains("__") && !name.contains('.'))
    }));
    assert!(
        payload.get("did_you_mean").is_none() || payload["did_you_mean"].is_null(),
        "default multi-tool registry must not set did_you_mean"
    );
    assert!(
        output.contains("Prefer one of suggested_exact_names")
            || output.contains("will not auto-rename")
            || output.contains("Do not use toolset")
    );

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

#[tokio::test]
async fn correct_visible_tool_name_still_executes() -> Result<()> {
    let model = CorrectNativeEchoChatModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "please echo hello".to_owned())
        .await?;

    assert_eq!(reply.assistant_text, "echo path succeeded");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert_eq!(model.call_count(), 2);
    Ok(())
}

#[tokio::test]
async fn exact_name_hardening_is_request_scoped() -> Result<()> {
    let model = LiteralNativeThenRecoverChatModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), "please call a tool".to_owned())
        .await?;
    assert_eq!(reply.assistant_text, "recovered after invalid tool name");

    let requests = model.captured_requests();
    assert!(requests.len() >= 2);
    let first = &requests[0];
    assert!(!first.tools.is_empty());
    for tool in &first.tools {
        assert!(
            tool.description.contains("exact name"),
            "missing exact-name hardening for {}: {}",
            tool.name,
            tool.description
        );
        assert!(
            tool.description.contains(&tool.name),
            "description should cite tool name {}: {}",
            tool.name,
            tool.description
        );
    }
    let note_needle = "Do not call toolset or namespace prefixes";
    let first_note_count = first
        .messages
        .iter()
        .filter(|message| message.content.contains(note_needle))
        .count();
    assert_eq!(
        first_note_count, 1,
        "strengthened TOOL_USE_EXACT_NAME_NOTE must appear exactly once on first complete"
    );
    assert!(
        first
            .messages
            .iter()
            .any(|message| message.content.contains("native")
                && message.content.contains("will not auto-rename")),
        "note should forbid native prefix and deny auto-rename"
    );

    let second = &requests[1];
    let second_note_count = second
        .messages
        .iter()
        .filter(|message| message.content.contains(note_needle))
        .count();
    assert_eq!(
        second_note_count, 1,
        "durable turn messages must not accumulate duplicate exact-name notes; got {}",
        second_note_count
    );

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let durable_note_hits = events
        .iter()
        .filter(|event| event.payload_json.contains(note_needle))
        .count();
    assert_eq!(
        durable_note_hits, 0,
        "exact-name note must not land in durable runtime event payloads"
    );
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

/// Visible registered tools that are truly policy-denied must keep policy semantics
/// (not reclassified as `unknown_or_invisible_tool`). Covered in depth by
/// `tool_approval_runtime_smoke` / `policy_budget_sandbox_runtime_smoke`.
#[tokio::test]
async fn visible_tool_policy_deny_keeps_policy_rejected_semantics() -> Result<()> {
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
        .expect_err("unknown operator tool remains policy-denied");

    let message = err.to_string();
    assert!(message.contains("policy rejected tool: unknown.tool"));
    assert!(!message.contains("unknown_or_invisible_tool"));
    Ok(())
}

#[tokio::test]
async fn budget_three_sequential_unknown_tool_names_fail_closed() -> Result<()> {
    let model = SequentialUnknownToolBudgetChatModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(started.session_id.clone(), "please call tools".to_owned())
        .await
        .expect_err("third sequential unknown tool should fail-closed");

    let message = err.to_string();
    assert!(
        message.contains("unknown_or_invisible_tool"),
        "error missing contract marker: {message}"
    );
    assert!(
        message.contains("not a visible tool"),
        "error missing guidance: {message}"
    );
    assert_eq!(
        model.call_count(),
        3,
        "model should be called three times before fail-closed"
    );

    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task = service
        .task()
        .get_task(session.latest_task_id.expect("task id"))
        .await?
        .expect("task");
    assert_eq!(task.lifecycle_state, "FAILED");
    let tool_calls = service
        .task()
        .list_task_tool_calls(task.task_id.clone())
        .await?;
    assert_eq!(tool_calls.len(), 3);
    Ok(())
}

#[tokio::test]
async fn budget_same_batch_third_unknown_tool_fails_without_continue() -> Result<()> {
    let model = SameBatchUnknownToolBudgetChatModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(started.session_id.clone(), "please call tools".to_owned())
        .await
        .expect_err("same-batch third unknown tool should fail-closed");

    let message = err.to_string();
    assert!(message.contains("unknown_or_invisible_tool"));
    assert!(message.contains("not a visible tool"));
    assert_eq!(
        model.call_count(),
        1,
        "must not Continue to another model call after same-batch budget breach"
    );

    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task = service
        .task()
        .get_task(session.latest_task_id.expect("task id"))
        .await?
        .expect("task");
    assert_eq!(task.lifecycle_state, "FAILED");
    let tool_calls = service
        .task()
        .list_task_tool_calls(task.task_id.clone())
        .await?;
    assert_eq!(
        tool_calls.len(),
        3,
        "all three same-batch rejects should be recorded before fail-closed"
    );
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

    fn captured_requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests.lock().expect("requests mutex").clone()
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
                    .all(|tool| !tool.name.contains(".") && tool.name.contains("__")),
                "provider-visible tools should use safe aliases; got {:?}",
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

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "visible-tool-contract".to_owned()
    }
}

#[derive(Clone, Default)]
struct CorrectNativeEchoChatModel {
    calls: Arc<AtomicUsize>,
}

impl CorrectNativeEchoChatModel {
    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ChatModelPort for CorrectNativeEchoChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let call_index = self.calls.fetch_add(1, Ordering::SeqCst);
        if call_index == 0 {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "44444444-4444-4444-8444-444444444444".to_owned(),
                        tool_name: request
                            .tools
                            .iter()
                            .find(|tool| {
                                tool.description
                                    .starts_with("Echo text through the native Rust tool path.")
                            })
                            .expect("runtime request should expose native.echo")
                            .name
                            .clone(),
                        arguments_json: serde_json::json!({ "text": "hello" }).to_string(),
                    }],
                },
            });
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("echo path succeeded"),
            },
        })
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "visible-tool-correct-name".to_owned()
    }
}

#[derive(Clone, Default)]
struct SequentialUnknownToolBudgetChatModel {
    calls: Arc<AtomicUsize>,
}

impl SequentialUnknownToolBudgetChatModel {
    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ChatModelPort for SequentialUnknownToolBudgetChatModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let call_index = self.calls.fetch_add(1, Ordering::SeqCst);
        let tool_call_id = format!("22222222-2222-4222-8222-22222222222{call_index}");
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id,
                    tool_name: format!("native-bad-{call_index}"),
                    arguments_json: "{}".to_owned(),
                }],
            },
        })
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "visible-tool-budget-sequential".to_owned()
    }
}

#[derive(Clone, Default)]
struct SameBatchUnknownToolBudgetChatModel {
    calls: Arc<AtomicUsize>,
}

impl SameBatchUnknownToolBudgetChatModel {
    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ChatModelPort for SameBatchUnknownToolBudgetChatModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let call_index = self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(
            call_index, 0,
            "same-batch budget breach must not Continue to another model call"
        );
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![
                    ModelToolCall {
                        tool_call_id: "33333333-3333-4333-8333-333333333331".to_owned(),
                        tool_name: "native-batch-1".to_owned(),
                        arguments_json: "{}".to_owned(),
                    },
                    ModelToolCall {
                        tool_call_id: "33333333-3333-4333-8333-333333333332".to_owned(),
                        tool_name: "native-batch-2".to_owned(),
                        arguments_json: "{}".to_owned(),
                    },
                    ModelToolCall {
                        tool_call_id: "33333333-3333-4333-8333-333333333333".to_owned(),
                        tool_name: "native-batch-3".to_owned(),
                        arguments_json: "{}".to_owned(),
                    },
                ],
            },
        })
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "visible-tool-budget-batch".to_owned()
    }
}
