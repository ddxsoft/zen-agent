use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_adapters::{CompositeToolRegistry, ToolRegistrySource};
use zen_agent_app::{
    compose_prompt_sections_contract_for_test, compose_prompt_sections_for_test,
    prepare_provider_attempt_for_test, project_legacy_provider_request_for_test,
    ProviderAttemptPreparationTestInput, RuntimeTestBuilder,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ContextPlanningRuntimeMode,
    EffectiveToolNamePolicy, ModelMessage, ModelToolCall, ToolInputSchema,
    ToolNameProjectionSnapshot, ToolSpec,
};
use zen_agent_ports::{ChatModelPort, ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

#[test]
fn shared_section_normalization_preserves_legacy_render_and_metadata_contracts() {
    let fixture = vec![
        ("recovery", "recovery"),
        ("memory", "memory"),
        ("workspace", "workspace"),
        ("profile", "profile"),
        ("knowledge", ""),
    ];
    let legacy_system = compose_prompt_sections_for_test(fixture.clone());
    let (system_message, snapshots, dropped_sections) =
        compose_prompt_sections_contract_for_test(fixture);

    assert_eq!(system_message.as_bytes(), legacy_system.as_bytes());
    assert_eq!(
        snapshots
            .iter()
            .map(|snapshot| snapshot.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["workspace", "memory", "profile", "recovery"]
    );
    assert!(snapshots
        .iter()
        .all(|snapshot| snapshot.state == "selected"));
    assert!(dropped_sections.is_empty());
}

const KEPT: &str = "native.fs.list";
const DROPPED: &str = "native.echo";

#[test]
fn history_wire_names_cannot_shadow_other_tools() -> Result<()> {
    let policy = EffectiveToolNamePolicy::ProviderSafeV1;
    let current = "native.echo";
    let alias =
        ToolNameProjectionSnapshot::build(policy, &[current.into()])?.wire_for_history(current);
    let tool = |name: &str| ToolSpec::native(name, "test", ToolInputSchema::object(vec![]));
    let exchange = |id: &str, name: &str| {
        [
            ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                tool_call_id: id.into(),
                tool_name: name.into(),
                arguments_json: "{}".into(),
            }]),
            ModelMessage::tool(id, Some(name.into()), "result"),
        ]
    };
    let project = |messages: &[ModelMessage], tools: &[ToolSpec]| {
        project_legacy_provider_request_for_test(messages, tools, policy)
    };
    let retired = exchange("old", &alias);
    assert!(project(&retired, &[tool(current)]).is_err());
    assert!(project(&retired[1..], &[tool(current)]).is_err());
    let mut history = retired.to_vec();
    history.extend(exchange("earlier", current));
    assert!(project(&history, &[]).is_err());

    let both = project(&retired, &[tool(current), tool(&alias)])?;
    let replay = both.projection.wire_for_history(&alias);
    assert_ne!(replay, alias);
    assert_eq!(
        both.request.messages.last().unwrap().tool_name.as_ref(),
        Some(&replay)
    );
    Ok(())
}

#[derive(Clone, Default)]
struct ToolSubsetFixture {
    sent: Arc<Mutex<Vec<Vec<String>>>>,
    executed: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl ToolExecutorPort for ToolSubsetFixture {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        self.executed.lock().unwrap().push(request.tool_name);
        Ok(ToolExecutionResult::succeeded("{}"))
    }
}

#[async_trait]
impl ChatModelPort for ToolSubsetFixture {
    fn max_context_units(&self) -> Option<u32> {
        Some(8_192)
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut sent = self.sent.lock().unwrap();
        sent.push(request.tools.iter().map(|tool| tool.name.clone()).collect());
        let outcome = if sent.len() == 1 {
            let catalog = ToolNameProjectionSnapshot::build(
                self.tool_name_policy(),
                &[KEPT.into(), DROPPED.into()],
            )?;
            ChatCompletionOutcome::ToolCalls {
                tool_calls: [catalog.wire_for_history(DROPPED), DROPPED.into()]
                    .into_iter()
                    .enumerate()
                    .map(|(index, tool_name)| ModelToolCall {
                        tool_call_id: format!("dropped-{index}"),
                        tool_name,
                        arguments_json: r#"{"text":"private-argument"}"#.into(),
                    })
                    .collect(),
            }
        } else {
            assert!(request
                .messages
                .iter()
                .flat_map(|message| &message.tool_calls)
                .all(|call| !call.arguments_json.contains("private-argument")));
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("finished"),
            }
        };
        Ok(ChatCompletionResult { outcome })
    }
}

#[tokio::test]
async fn only_rendered_tools_are_callable() -> Result<()> {
    let fixture = ToolSubsetFixture::default();
    let tools = vec![
        ToolSpec::native(KEPT, "list", ToolInputSchema::object(vec![])),
        ToolSpec::native(
            DROPPED,
            "schema ".repeat(8_192),
            ToolInputSchema::object(vec![]),
        ),
    ];
    let catalog = ToolNameProjectionSnapshot::build(
        fixture.tool_name_policy(),
        &[KEPT.into(), DROPPED.into()],
    )?;
    let kept_wire = catalog.wire_for_history(KEPT);
    let dropped_wire = catalog.wire_for_history(DROPPED);
    let prepared = prepare_provider_attempt_for_test(ProviderAttemptPreparationTestInput {
        messages: vec![
            ModelMessage::user("earlier"),
            ModelMessage::assistant_tool_calls(vec![ModelToolCall {
                tool_call_id: "earlier-call".into(),
                tool_name: DROPPED.into(),
                arguments_json: "{}".into(),
            }]),
            ModelMessage::tool("earlier-call", Some(DROPPED.into()), "result"),
            ModelMessage::user("next"),
        ],
        tools: tools.clone(),
        route: fixture.primary_route(),
        tool_name_policy: fixture.tool_name_policy(),
        mode: ContextPlanningRuntimeMode::Planned,
        pipeline_enabled: true,
        policy_max_context_units: None,
    })
    .await
    .expect("planned request");
    assert_eq!(prepared.request.tools.len(), 1);
    assert_eq!(prepared.request.tools[0].name, kept_wire);
    assert!(prepared.request.messages.iter().any(|message| {
        message
            .tool_calls
            .iter()
            .any(|call| call.tool_name == dropped_wire)
    }));
    assert!(prepared.request.messages.iter().any(|message| {
        message.tool_call_id.as_deref() == Some("earlier-call")
            && message.tool_name.as_ref() == Some(&dropped_wire)
    }));

    let registry = CompositeToolRegistry::from_sources(vec![ToolRegistrySource {
        source_name: "subset".into(),
        tools,
    }]);
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_tooling_for_test(registry, fixture.clone(), fixture.clone())
        .await?;
    let session = app.session().start_session().await?;
    let reply = app
        .session()
        .submit_prompt(session.session_id, "next".into())
        .await;
    let sent = fixture.sent.lock().unwrap().clone();
    assert_eq!(sent[0], [kept_wire]);
    assert_eq!(fixture.executed.lock().unwrap().len(), 0);
    assert_eq!(prepared.tool_name_projection.callable_wire_names(), sent[0]);
    assert_eq!(prepared.canonical_tools.len(), 1);
    assert_eq!(prepared.canonical_tools[0].name, KEPT);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], sent[0]);
    let calls = app.task().list_task_tool_calls(reply?.task_id).await?;
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert_eq!(call.lifecycle_state, "FAILED");
        assert_ne!(call.tool_name, DROPPED);
        assert_ne!(call.tool_name, dropped_wire);
        let payload: serde_json::Value =
            serde_json::from_str(call.output_json.as_deref().unwrap())?;
        assert_eq!(payload["error"], "unknown_or_invisible_tool");
        assert_eq!(payload["callable_tool_names"], serde_json::json!(sent[0]));
        assert_eq!(payload["visible_tool_names"], serde_json::json!([KEPT]));
    }
    Ok(())
}
