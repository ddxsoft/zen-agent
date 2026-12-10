use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use uuid::Uuid;
use zen_agent_app::{RuntimeTestBuilder, SubmitPromptInput};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall, SessionId, TodoWriteInput, TodoWriteOutcome, UserId,
};
use zen_agent_ports::{ChatModelPort, TurnInteractionStorePort};

#[derive(Clone, Default)]
struct TodoModel {
    results: Arc<Mutex<Vec<Value>>>,
}

#[async_trait]
impl ChatModelPort for TodoModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        if let Some(result) = request
            .messages
            .last()
            .filter(|item| item.role == ModelMessageRole::Tool)
        {
            self.results
                .lock()
                .unwrap()
                .push(serde_json::from_str(&result.content)?);
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("Finished"),
                },
            });
        }
        let prompt = &request
            .messages
            .iter()
            .rfind(|item| item.role == ModelMessageRole::User)
            .unwrap()
            .content;
        let input = prompt
            .split_once("TODO INPUT ")
            .unwrap()
            .1
            .lines()
            .next()
            .unwrap();
        if request.tools.iter().any(|tool| tool.name == "todo.write") {
            Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: Uuid::new_v4().to_string(),
                        tool_name: "todo.write".to_owned(),
                        arguments_json: input.to_owned(),
                    }],
                },
            })
        } else {
            Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("Todo tool unavailable"),
                },
            })
        }
    }
}

#[tokio::test]
async fn model_updates_todo_by_revision_and_plan_mode_hides_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let model = TodoModel::default();
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .build_app_with_chat_model(model.clone())
        .await?;
    let session = app.session().start_session().await?;
    let id = SessionId(Uuid::parse_str(&session.session_id)?);
    let submit = async |value: Value| {
        app.session()
            .submit_prompt_with_input(SubmitPromptInput {
                session_id: session.session_id.clone(),
                turn_id: None,
                prompt_text: format!("TODO INPUT {value}"),
                skill_names: Vec::new(),
            })
            .await
    };
    submit(
        json!({"expected_revision":0,"items":[{"id":"test","text":"Verify","status":"pending"}]}),
    )
    .await?;
    assert_eq!(
        model
            .results
            .lock()
            .unwrap()
            .last()
            .and_then(|value| value["revision"].as_u64()),
        Some(1)
    );
    submit(json!({"expected_revision":0,"items":[]})).await?;
    assert_eq!(
        model.results.lock().unwrap().last().unwrap()["current_revision"],
        1
    );
    for (items, reason) in [
        (
            vec![json!({"id":"a","text":"A","status":"unknown"})],
            "todo.invalid_input",
        ),
        (
            vec![json!({"id":"a","text":"A","status":"pending"}); 2],
            "todo.duplicate_id",
        ),
        (
            vec![json!({"id":"a","text":"A","status":"pending"}); 21],
            "todo.too_many_items",
        ),
        (
            vec![json!({"id":"a","text":"界".repeat(171),"status":"pending"})],
            "todo.invalid_text",
        ),
    ] {
        submit(json!({"expected_revision":1,"items":items})).await?;
        assert_eq!(
            model.results.lock().unwrap().last().unwrap()["reason_code"],
            reason
        );
    }
    submit(json!({"expected_revision":1,"items":[]})).await?;
    assert_eq!(model.results.lock().unwrap().last().unwrap()["revision"], 2);
    app.set_session_plan_mode(&id, true).await?;
    let planned = submit(json!({"expected_revision":2,"items":[]})).await?;
    assert_eq!(planned.assistant_text, "Todo tool unavailable");
    assert_eq!(model.results.lock().unwrap().last().unwrap()["revision"], 2);
    let owner = UserId::local_single_user();
    assert!(app
        .execution_todo(&id, UserId(Uuid::new_v4()))
        .await
        .is_err());
    drop(app);
    let rebuilt = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .build_app_with_chat_model(model)
        .await?;
    let snapshot = rebuilt.execution_todo(&id, owner).await?.unwrap();
    assert_eq!(snapshot.revision, 2);
    assert!(snapshot.items.is_empty());
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &id,
        &session.workspace_id,
        &store,
        &store,
        &zen_agent_core::ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;
    assert!(context.compressed_block.is_some());
    assert_eq!(rebuilt.execution_todo(&id, owner).await?, Some(snapshot));
    Ok(())
}

#[tokio::test]
async fn concurrent_replacements_commit_one_snapshot_and_one_event() -> Result<()> {
    use zen_agent_ports::RuntimeEventStorePort;

    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("runtime.db")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(&url)
        .build_app_with_chat_model(TodoModel::default())
        .await?;
    let session = SessionId(Uuid::parse_str(
        &app.session().start_session().await?.session_id,
    )?);
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let update = |id| -> Result<TodoWriteInput> {
        Ok(serde_json::from_value(
            json!({"expected_revision":0,"items":[{"id":id,"text":"Item","status":"pending"}]}),
        )?)
    };
    let (left, right) = tokio::join!(
        store.write_execution_todo(&session, update("left")?, false),
        store.write_execution_todo(&session, update("right")?, false),
    );
    let (winner, conflict) = match (left?, right?) {
        (TodoWriteOutcome::Updated(winner), TodoWriteOutcome::Conflict(conflict))
        | (TodoWriteOutcome::Conflict(conflict), TodoWriteOutcome::Updated(winner)) => {
            (winner, conflict)
        }
        _ => panic!("concurrent replacements should have one winner"),
    };
    assert_eq!(winner, conflict);
    let events = store.list_session_events(&session).await?;
    let changed = events
        .iter()
        .filter(|event| {
            event.event_kind == zen_agent_domain::RuntimeEventKind::ExecutionTodoChanged
        })
        .collect::<Vec<_>>();
    assert_eq!(changed.len(), 1);
    assert_eq!(
        serde_json::from_str::<zen_agent_domain::ExecutionTodo>(&changed[0].payload_json)?,
        winner
    );
    assert_eq!(store.execution_todo(&session).await?, Some(winner));
    Ok(())
}
