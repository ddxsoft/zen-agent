use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, EffectiveToolNamePolicy,
    ModelMessage, ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::ChatModelPort;

#[derive(Clone, Default)]
struct HistoryModel {
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    first_ids: Option<[&'static str; 2]>,
}

#[async_trait]
impl ChatModelPort for HistoryModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut requests = self.requests.lock().unwrap();
        let outcome = if requests.len() < 2 {
            let tool_name = request
                .tools
                .iter()
                .find(|tool| tool.name.starts_with("native_fs_list__"))
                .expect("provider-safe list tool")
                .name
                .clone();
            let ids: &[&str] = if requests.is_empty() {
                self.first_ids
                    .as_ref()
                    .unwrap_or(&["call_first", "call_second"])
            } else {
                &["call_third"]
            };
            ChatCompletionOutcome::ToolCalls {
                tool_calls: ids
                    .iter()
                    .map(|id| ModelToolCall {
                        tool_call_id: id.to_string(),
                        tool_name: tool_name.clone(),
                        arguments_json: r#"{"path":"."}"#.into(),
                    })
                    .collect(),
            }
        } else {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("done"),
            }
        };
        requests.push(request);
        Ok(ChatCompletionResult { outcome })
    }

    fn tool_name_policy(&self) -> EffectiveToolNamePolicy {
        EffectiveToolNamePolicy::ProviderSafeV1
    }

    fn provider_label(&self) -> String {
        "history-test".into()
    }

    fn model_label(&self) -> String {
        "history-test".into()
    }
}

fn tool_history(request: &ChatCompletionRequest) -> Vec<&ModelMessage> {
    request
        .messages
        .iter()
        .filter(|m| !m.tool_calls.is_empty() || m.role == ModelMessageRole::Tool)
        .collect()
}

#[tokio::test]
async fn invalid_batch_ids_fail_before_any_tool_is_dispatched() -> Result<()> {
    for ids in [
        ["call_dup", "call_dup"],
        ["valid", ""],
        ["valid", "bad\ncall"],
    ] {
        let root = tempfile::tempdir()?;
        let model = HistoryModel {
            first_ids: Some(ids),
            ..HistoryModel::default()
        };
        let app = RuntimeTestBuilder::sqlite()
            .with_workspace_root(root.path().into())
            .build_app_with_chat_model(model)
            .await?;
        let session_id = app.session().start_session().await?.session_id;
        let _result = app
            .session()
            .submit_prompt(session_id.clone(), "List files".into())
            .await;
        let events = app
            .session()
            .list_runtime_events_after(session_id, 0)
            .await?;
        assert!(
            !events.iter().any(|e| e.event_kind == "ToolCallRequested"),
            "invalid batch {ids:?} dispatched a tool"
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e.event_kind == "AssistantTurnFailed")
                .count(),
            1
        );
    }
    Ok(())
}

#[tokio::test]
async fn bounded_recheck_never_summarizes_the_active_prompt_or_earlier_live_batches() -> Result<()>
{
    let root = tempfile::tempdir()?;
    let model = HistoryModel::default();
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.path().into())
        .with_frontier_release_default(zen_agent_domain::FrontierRuntimeMode::Bounded)
        .build_app_with_chat_model(model.clone())
        .await?;
    let session_id = app.session().start_session().await?.session_id;
    let prompt = format!("List files. {}", "active-context ".repeat(600));
    app.session()
        .submit_prompt(session_id, prompt.clone())
        .await?;
    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    for (step, request) in requests.iter().enumerate() {
        assert!(
            request
                .messages
                .iter()
                .any(|m| m.role == ModelMessageRole::User && m.content.contains(&prompt)),
            "step {step} lost the current user message"
        );
    }
    assert_eq!(tool_history(&requests[2]).len(), 5);
    Ok(())
}

#[tokio::test]
async fn next_turn_preserves_tool_batches_provider_ids_arguments_and_results() -> Result<()> {
    let root = tempfile::tempdir()?;
    let model = HistoryModel::default();
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.path().into())
        .build_app_with_chat_model(model.clone())
        .await?;
    let session_id = app.session().start_session().await?.session_id;
    for prompt in ["List files", "有哪些能用的技能"] {
        let reply = app
            .session()
            .submit_prompt(session_id.clone(), prompt.into())
            .await?;
        assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    }
    let events = app
        .session()
        .list_runtime_events_after(session_id, 0)
        .await?;
    let requested: Vec<_> = events
        .iter()
        .filter(|e| e.event_kind == "ToolCallRequested")
        .collect();
    assert_eq!(requested.len(), 3, "replay must never execute a tool again");
    assert!(requested
        .iter()
        .all(|e| !e.payload_json.contains("arguments_json")
            && !e.payload_json.contains("input_json")));

    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 4);
    let live = tool_history(&requests[2]);
    assert_eq!(live.len(), 5);
    assert_eq!(live[0].tool_calls.len(), 2);
    assert_eq!(live[3].tool_calls.len(), 1);
    assert_eq!(live[0].tool_calls[0].tool_call_id, "call_first");
    let replay = tool_history(&requests[3]);
    assert_eq!(
        replay.len(),
        live.len(),
        "orphaned tool results on next turn"
    );
    for (old, new) in live.iter().zip(replay.iter()) {
        assert_eq!(new.role, old.role);
        assert_eq!(new.tool_calls, old.tool_calls);
        assert_eq!(new.tool_call_id, old.tool_call_id);
        assert_eq!(new.content, old.content);
    }
    assert_eq!(
        requests[3].messages.last().unwrap().content,
        "有哪些能用的技能"
    );
    Ok(())
}

#[tokio::test]
async fn legacy_journal_pairs_local_ids_and_never_replays_foreign_inputs() -> Result<()> {
    let root = tempfile::tempdir()?;
    let model = HistoryModel::default();
    let fixture = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.path().into())
        .build_with_chat_model(model.clone())
        .await?;
    let app = fixture.app;
    let session_id = app.session().start_session().await?.session_id;
    app.session()
        .submit_prompt(session_id.clone(), "List files".into())
        .await?;
    // Only edit this fixture's disposable database, to simulate an old journal
    // with no provider ID and one result belonging to a different task.
    let db = sqlx::SqlitePool::connect(&fixture.database_url).await?;
    let edits = sqlx::query(
        "UPDATE runtime_events SET payload_json=json_remove(payload_json, '$.provider_tool_call_id') \
         WHERE session_id=? AND event_kind='ToolCallRequested'"
    ).bind(&session_id).execute(&db).await?;
    assert_eq!(edits.rows_affected(), 3);
    sqlx::query(
        "UPDATE runtime_events SET payload_json=json_remove(payload_json, '$.tool_input_digests') \
         WHERE session_id=? AND event_kind='ModelCallCompleted'",
    )
    .bind(&session_id)
    .execute(&db)
    .await?;
    sqlx::query(
        "UPDATE runtime_events SET payload_json=json_set(payload_json, '$.task_id', 'unrelated') \
         WHERE sequence_no=(SELECT MAX(sequence_no) FROM runtime_events WHERE session_id=? AND event_kind='ToolCallCompleted') \
         AND session_id=?"
    ).bind(&session_id).bind(&session_id).execute(&db).await?;
    sqlx::query(
        "UPDATE runtime_events SET event_kind='ToolCallFailed', \
         payload_json=json_set(payload_json, '$.outcome', 'FAILED', '$.output_json', 'tool-failed') \
         WHERE sequence_no=(SELECT MIN(sequence_no) FROM runtime_events WHERE session_id=? AND event_kind='ToolCallCompleted') \
         AND session_id=?"
    ).bind(&session_id).bind(&session_id).execute(&db).await?;
    db.close().await;
    app.session()
        .submit_prompt(session_id, "有哪些能用的技能".into())
        .await?;
    let requests = model.requests.lock().unwrap();
    let history = tool_history(&requests[3]);
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].tool_calls.len(), 2);
    assert_eq!(history[1].content, "tool-failed");
    for (call, result) in history[0].tool_calls.iter().zip(&history[1..]) {
        uuid::Uuid::parse_str(&call.tool_call_id)?;
        assert_eq!(result.tool_call_id.as_ref(), Some(&call.tool_call_id));
        assert_eq!(call.arguments_json, "{}");
    }
    Ok(())
}

#[tokio::test]
async fn replays_no_local_rewrites_or_unverified_legacy_arguments() -> Result<()> {
    let root = tempfile::tempdir()?;
    let model = HistoryModel::default();
    let fixture = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.path().into())
        .build_with_chat_model(model.clone())
        .await?;
    let session_id = fixture.app.session().start_session().await?.session_id;
    fixture
        .app
        .session()
        .submit_prompt(session_id.clone(), "List files".into())
        .await?;
    let db = sqlx::SqlitePool::connect(&fixture.database_url).await?;
    // Simulate the execution record after a local pre-tool hook changed the input.
    let changes = sqlx::query("UPDATE tool_calls SET input_json=? WHERE session_id=?")
        .bind(r#"{"path":"LOCAL_ONLY_REWRITE"}"#)
        .bind(&session_id)
        .execute(&db)
        .await?;
    assert_eq!(changes.rows_affected(), 3);
    db.close().await;
    fixture
        .app
        .session()
        .submit_prompt(session_id, "check history".into())
        .await?;
    let requests = model.requests.lock().unwrap();
    let history = tool_history(&requests[3]);
    assert_eq!(history.len(), 5);
    for call in history.iter().flat_map(|m| &m.tool_calls) {
        assert_eq!(
            call.arguments_json, "{}",
            "never send a local rewrite back to the provider"
        );
    }
    Ok(())
}

#[tokio::test]
async fn direct_operator_tool_does_not_become_a_model_call() -> Result<()> {
    let root = tempfile::tempdir()?;
    let model = HistoryModel::default();
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.path().into())
        .build_app_with_chat_model(model.clone())
        .await?;
    let session = app.session().start_session().await?;
    app.session()
        .submit_prompt(
            session.session_id.clone(),
            r#"tool:native.fs.list {"path":"."}"#.into(),
        )
        .await?;
    let before = model.requests.lock().unwrap().len();
    app.session()
        .submit_prompt(session.session_id, "What happened?".into())
        .await?;
    let requests = model.requests.lock().unwrap();
    assert!(tool_history(&requests[before]).is_empty());
    Ok(())
}
