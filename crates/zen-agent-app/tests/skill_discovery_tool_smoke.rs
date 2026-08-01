use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::ChatModelPort;

#[derive(Clone)]
struct DiscoveryChatModel;

fn discovery_builder() -> zen_agent_app::RuntimeBuilder {
    let fixture_id = uuid::Uuid::new_v4();
    let database_path =
        std::env::temp_dir().join(format!("zen-agent-discovery-{fixture_id}.sqlite3"));
    let workspace_root = std::env::temp_dir().join(format!("zen-agent-discovery-{fixture_id}"));
    zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!(
            "sqlite://{}",
            database_path.to_string_lossy().replace('\\', "/")
        ))
        .with_workspace_root(workspace_root)
}

#[async_trait]
impl ChatModelPort for DiscoveryChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        if request
            .messages
            .last()
            .is_some_and(|message| message.role == ModelMessageRole::Tool)
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("discovery complete"),
                },
            });
        }
        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == ModelMessageRole::User)
            .map(|message| message.content.as_str())
            .unwrap_or_default();
        let (tool_name, arguments_json) = if prompt.contains("untrusted scope") {
            (
                "skill.preview",
                r#"{"skill_name":"skill.safe-execution","session_id":"UNTRUSTED_SCOPE_SENTINEL","workspace_id":"other"}"#,
            )
        } else if prompt.contains("recommend") {
            (
                "skill.recommend",
                r#"{"query_text":"skill safe execution"}"#,
            )
        } else {
            (
                "skill.preview",
                r#"{"skill_name":"skill.safe-execution","intent_summary":"inspect safety"}"#,
            )
        };
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "discovery-call".to_owned(),
                    tool_name: tool_name.to_owned(),
                    arguments_json: arguments_json.to_owned(),
                }],
            },
        })
    }
}

#[tokio::test]
async fn skill_discovery_tools_route_through_app_capability_without_activation() -> Result<()> {
    let app = discovery_builder()
        .with_skill_discovery_tools_enabled_for_test(true)
        .build_with_chat_model(DiscoveryChatModel)
        .await?;
    let session = app.session().start_session().await?;
    let before = app
        .session_skill_state_for_test(session.session_id.clone())
        .await?;

    let preview_reply = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "preview the safe execution skill".to_owned(),
        )
        .await?;
    assert_eq!(preview_reply.task_lifecycle_state, "WAITING_APPROVAL");
    let preview_completed = app
        .task()
        .respond_approval(
            preview_reply.approval_request_id.expect("preview approval"),
            "approve".to_owned(),
            "governed preview test".to_owned(),
        )
        .await?;
    let preview_calls = app
        .task()
        .list_task_tool_calls(preview_completed.task_id)
        .await?;
    assert_eq!(preview_calls.len(), 1);
    assert_eq!(preview_calls[0].tool_name, "skill.preview");
    assert_eq!(preview_calls[0].lifecycle_state, "SUCCEEDED");
    let preview_output = preview_calls[0]
        .output_json
        .as_deref()
        .expect("preview output");
    assert!(preview_output.contains(r#""contract_kind":"skill_preview""#));
    assert!(preview_output.contains("skill.safe-execution"));
    assert!(preview_output.len() <= zen_agent_app::MAX_SKILL_PREVIEW_TOOL_RESULT_BYTES);

    let recommendation_reply = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "recommend the safe execution skill".to_owned(),
        )
        .await?;
    let recommendation_task_id = match recommendation_reply.approval_request_id {
        Some(approval_id) => {
            app.task()
                .respond_approval(
                    approval_id,
                    "approve".to_owned(),
                    "governed recommendation test".to_owned(),
                )
                .await?
                .task_id
        }
        None => recommendation_reply.task_id,
    };
    let recommendation_calls = app
        .task()
        .list_task_tool_calls(recommendation_task_id)
        .await?;
    let recommendation_output = recommendation_calls[0]
        .output_json
        .as_deref()
        .expect("recommendation output");
    assert!(recommendation_output.contains(r#""contract_kind":"skill_recommendation""#));
    assert!(recommendation_output.contains("skill.safe-execution"));

    for sentinel in [
        "SKILL_BODY_SENTINEL_017_M2",
        "REFERENCE_CONTENT_SENTINEL_017_M2",
        "SCRIPT_COMMAND_SENTINEL_017_M2",
        "CREDENTIAL_VALUE_SENTINEL_017_M2",
        "ABSOLUTE_PATH_SENTINEL_017_M2",
    ] {
        assert!(!preview_output.contains(sentinel));
        assert!(!recommendation_output.contains(sentinel));
    }

    let after = app
        .session_skill_state_for_test(session.session_id.clone())
        .await?;
    assert_eq!(before, after);
    let events = app
        .session_event_watch_runner()
        .list_runtime_events_after_bounded(session.session_id, 0, 128)
        .await?;
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SkillPreviewed"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SkillAttachmentProposed"));
    assert!(events
        .iter()
        .any(|event| event.event_kind == "SkillRecommendationViewed"));
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "SkillAttachmentProposed")
            .count(),
        1
    );
    let event_payloads = events
        .iter()
        .map(|event| event.payload_json.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for sentinel in [
        "SKILL_BODY_SENTINEL_017_M2",
        "REFERENCE_CONTENT_SENTINEL_017_M2",
        "SCRIPT_COMMAND_SENTINEL_017_M2",
        "CREDENTIAL_VALUE_SENTINEL_017_M2",
        "ABSOLUTE_PATH_SENTINEL_017_M2",
    ] {
        assert!(!event_payloads.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn skill_discovery_tool_rejects_untrusted_scope_fields_without_echoing_input() -> Result<()> {
    let app = discovery_builder()
        .with_skill_discovery_tools_enabled_for_test(true)
        .build_with_chat_model(DiscoveryChatModel)
        .await?;
    let session = app.session().start_session().await?;
    let reply = app
        .session()
        .submit_prompt(
            session.session_id,
            "preview with untrusted scope".to_owned(),
        )
        .await?;
    let completed = app
        .task()
        .respond_approval(
            reply.approval_request_id.expect("preview approval"),
            "approve".to_owned(),
            "validation test".to_owned(),
        )
        .await?;
    let calls = app.task().list_task_tool_calls(completed.task_id).await?;
    assert_eq!(calls.len(), 1);
    let output = calls[0].output_json.as_deref().expect("degraded output");
    assert!(output.contains("skill.discovery.validation_failed"));
    assert!(!output.contains("UNTRUSTED_SCOPE_SENTINEL"));
    Ok(())
}
