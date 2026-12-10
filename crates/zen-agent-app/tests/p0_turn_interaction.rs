use anyhow::Result;
use async_trait::async_trait;
use serde_json::json;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    InteractionBatch, InteractionKind, InteractionState, ModelMessage, ModelToolCall, SessionId,
    TaskId, TaskLifecycleState, UserId,
};
use zen_agent_ports::{InteractionRecoveryStage, TaskStorePort, TurnInteractionStorePort};

#[path = "support/p0_interaction_fixture.rs"]
mod fixture;
use fixture::seed_interaction;

#[derive(Clone)]
struct ScriptedInteractionModel {
    requests: Arc<Mutex<Vec<zen_agent_domain::ChatCompletionRequest>>>,
    question_first: bool,
    invalid_question: bool,
}

#[async_trait]
impl zen_agent_ports::ChatModelPort for ScriptedInteractionModel {
    async fn complete(
        &self,
        request: zen_agent_domain::ChatCompletionRequest,
    ) -> Result<zen_agent_domain::ChatCompletionResult> {
        use zen_agent_domain::{ChatCompletionOutcome, ChatCompletionResult};
        let question_visible = request
            .tools
            .iter()
            .any(|tool| tool.name == "ask_user_question");
        let mut requests = self.requests.lock().unwrap();
        let first = requests.is_empty();
        requests.push(request);
        let outcome = if first && question_visible {
            let mut question = call("call-question", "ask_user_question");
            question.arguments_json = if self.invalid_question {
                "{}".to_owned()
            } else {
                json!({"question": "Which format?"}).to_string()
            };
            let mut tool_calls = vec![
                call("call-read-a", "native.fs.read"),
                call("call-read-b", "native.fs.list"),
                call("call-write", "native.fs.edit"),
                question,
            ];
            if self.question_first {
                tool_calls.rotate_right(1);
            }
            tool_calls.push(call("call-second-question", "ask_user_question"));
            ChatCompletionOutcome::ToolCalls { tool_calls }
        } else {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("Finished"),
            }
        };
        Ok(ChatCompletionResult { outcome })
    }
}

#[tokio::test]
async fn actual_model_loop_resumes_the_same_provider_batch_after_reopen() -> Result<()> {
    use zen_agent_app::{RuntimeTestBuilder, SubmitPromptInput, TrustedIngressContext};
    use zen_agent_domain::{InteractionDecision, ModelMessageRole};
    for question_first in [true, false] {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join("runtime.db")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let model = ScriptedInteractionModel {
            requests: Arc::default(),
            question_first,
            invalid_question: false,
        };
        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(&url)
            .build_app_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?;
        let id = SessionId(Uuid::parse_str(&session.session_id)?);
        let owner = UserId::local_single_user();
        let turn = Uuid::new_v4().to_string();
        let loopback = "127.0.0.1:8080".parse()?;
        let ingress =
            TrustedIngressContext::local_loopback_control_plane(loopback, Some(loopback))?
                .with_interaction_capabilities(vec![InteractionKind::Question]);
        let reply = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.session_id,
                    turn_id: Some(turn.clone()),
                    prompt_text: "Choose an output format.".to_owned(),
                    skill_names: Vec::new(),
                },
                ingress,
            )
            .await?;
        assert_eq!(reply.task_lifecycle_state, "WAITING_INTERACTION");
        assert!(app
            .task()
            .list_task_tool_calls(reply.task_id.clone())
            .await?
            .is_empty());
        let pending = app.pending_turn_interaction(&id, owner).await?.unwrap();
        assert_eq!(pending.binding.turn_id, turn);
        drop(app);

        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(&url)
            .build_app_with_chat_model(model.clone())
            .await?;
        app.resolve_turn_interaction(
            &id,
            owner,
            &pending.interaction_id,
            pending.revision,
            InteractionDecision::AnswerText {
                text: "Markdown".to_owned(),
            },
        )
        .await?;
        assert!(app.resume_one_turn_interaction().await?);
        assert_eq!(
            app.task()
                .get_task(reply.task_id.clone())
                .await?
                .unwrap()
                .lifecycle_state,
            "COMPLETED"
        );
        let requests = model.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let messages = &requests[1].messages;
        let batch = messages
            .iter()
            .find(|message| !message.tool_calls.is_empty())
            .unwrap();
        let result_messages: Vec<_> = messages
            .iter()
            .filter(|message| message.role == ModelMessageRole::Tool)
            .collect();
        assert_eq!(result_messages.len(), batch.tool_calls.len());
        for (result, call) in result_messages.iter().zip(&batch.tool_calls) {
            assert_eq!(
                result.tool_call_id.as_deref(),
                Some(call.tool_call_id.as_str())
            );
            let result: serde_json::Value = serde_json::from_str(&result.content)?;
            if call.tool_call_id == "call-question" {
                assert_eq!(result["text"], "Markdown");
            } else {
                assert_eq!(result["reason_code"], "interaction.batch_skipped");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn invalid_first_question_returns_error_without_executing_siblings() -> Result<()> {
    use zen_agent_app::{RuntimeTestBuilder, SubmitPromptInput, TrustedIngressContext};
    use zen_agent_domain::ModelMessageRole;

    let model = ScriptedInteractionModel {
        requests: Arc::default(),
        question_first: false,
        invalid_question: true,
    };
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let session = app.session().start_session().await?;
    let loopback = "127.0.0.1:8080".parse()?;
    let ingress = TrustedIngressContext::local_loopback_control_plane(loopback, Some(loopback))?
        .with_interaction_capabilities(vec![InteractionKind::Question]);
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id,
                turn_id: None,
                prompt_text: "Choose an output format.".to_owned(),
                skill_names: Vec::new(),
            },
            ingress,
        )
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(app
        .task()
        .list_task_tool_calls(reply.task_id)
        .await?
        .is_empty());
    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let results = requests[1]
        .messages
        .iter()
        .filter(|message| message.role == ModelMessageRole::Tool);
    let reason_codes = results
        .map(|message| {
            let body: serde_json::Value = serde_json::from_str(&message.content)?;
            Ok((
                message.tool_call_id.as_deref().unwrap(),
                body["reason_code"].as_str().unwrap().to_owned(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(reason_codes.len(), 5);
    for (id, reason) in reason_codes {
        assert_eq!(
            reason,
            if id == "call-question" {
                "interaction.invalid_input"
            } else {
                "interaction.batch_skipped"
            }
        );
    }
    Ok(())
}

fn call(id: &str, name: &str) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.to_owned(),
        tool_name: name.to_owned(),
        arguments_json: "{}".to_owned(),
    }
}

#[test]
fn interaction_batch_keeps_one_result_per_provider_id_in_original_order() -> Result<()> {
    let question = call("question", "ask_user_question");
    let write = call("write", "native.workspace.write_file");
    let reads = [call("read-1", "read"), call("read-2", "read")];
    for pair in [[question.clone(), write.clone()], [write, question.clone()]] {
        let mut calls = Vec::from(reads.clone());
        calls.extend(pair);
        calls.push(call("extra", "plan.submit"));
        let mut inspected = Vec::new();
        let batch = InteractionBatch::select(&calls, |tool| {
            inspected.push(tool.tool_call_id.clone());
            matches!(tool.tool_name.as_str(), "ask_user_question" | "plan.submit")
        })?
        .expect("one interaction is visible");
        assert_eq!(inspected.last().map(String::as_str), Some("question"));
        assert_eq!(batch.interactive_call(), &question);

        let result = ModelMessage::tool(
            "question",
            Some(question.tool_name.clone()),
            json!({"status": "answered", "option_id": "yes"}).to_string(),
        );
        let results = batch.complete(result.clone())?;
        assert_eq!(results.len(), calls.len());
        for (message, declared) in results.iter().zip(&calls) {
            assert_eq!(
                message.tool_call_id.as_deref(),
                Some(declared.tool_call_id.as_str())
            );
            assert_eq!(
                message.tool_name.as_deref(),
                Some(declared.tool_name.as_str())
            );
            if declared == &question {
                assert_eq!(message, &result);
            } else {
                let payload: serde_json::Value = serde_json::from_str(&message.content)?;
                assert_eq!(payload["reason_code"], "interaction.batch_skipped");
            }
        }

        let invalid = ModelMessage::tool("question", Some(question.tool_name.clone()), "invalid");
        assert_eq!(batch.complete(invalid)?.len(), calls.len());
        assert!(batch
            .complete(ModelMessage::tool("other", None, "forged"))
            .is_err());
    }
    Ok(())
}

#[test]
fn interaction_batch_requires_visibility_and_unique_provider_ids() -> Result<()> {
    let question = call("same-id", "ask_user_question");
    let write = call("same-id", "write");
    assert!(InteractionBatch::select(std::slice::from_ref(&question), |_| false)?.is_none());
    assert!(
        InteractionBatch::select(&[write, question], |tool| tool.tool_name
            == "ask_user_question")
        .is_err()
    );
    Ok(())
}

#[tokio::test]
async fn interaction_decision_and_recovery_survive_reopen_with_fencing() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let database = dir.path().join("runtime.db");
    let url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::now_utc();
    let interaction = seed_interaction(&store, now).await?;
    let id = &interaction.interaction_id;
    let binding = &interaction.binding;
    store.pause_for_interaction(&interaction, None, now).await?;
    let task = store.get_task(&binding.task_id).await?.unwrap();
    assert_eq!(task.lifecycle_state, TaskLifecycleState::WaitingInteraction);
    drop(store);

    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let pending = store
        .pending_interaction(&binding.session_id, binding.owner_id)
        .await?
        .unwrap();
    assert_eq!(pending.interaction_id, *id);
    assert_eq!(pending.state, InteractionState::Pending);
    let mut next_task = task;
    next_task.task_id = TaskId(Uuid::new_v4());
    next_task.turn_id = Uuid::new_v4().to_string();
    next_task.lifecycle_state = TaskLifecycleState::Queued;
    assert_eq!(
        store
            .create_task(next_task.clone())
            .await
            .unwrap_err()
            .to_string(),
        "turn.session_busy"
    );
    let other_session = SessionId(Uuid::new_v4());
    let decision = json!({"status": "answered", "text": "Markdown"});
    let cancelled = json!({"status": "cancelled"});
    assert!(store
        .resolve_interaction(
            &other_session,
            binding.owner_id,
            id,
            0,
            InteractionState::Resolved,
            &decision,
            now
        )
        .await
        .is_err());
    let (a, b) = tokio::join!(
        store.resolve_interaction(
            &binding.session_id,
            binding.owner_id,
            id,
            0,
            InteractionState::Resolved,
            &decision,
            now
        ),
        store.resolve_interaction(
            &binding.session_id,
            binding.owner_id,
            id,
            0,
            InteractionState::Cancelled,
            &cancelled,
            now
        ),
    );
    assert_ne!(a.is_ok(), b.is_ok());

    let until = now + Duration::seconds(30);
    let (a, b) = tokio::join!(
        store.claim_interaction(now, until),
        store.claim_interaction(now, until)
    );
    let (a, b) = (a?, b?);
    assert_ne!(a.is_some(), b.is_some());
    let abandoned = a.or(b).unwrap();
    assert_eq!(abandoned.stage, InteractionRecoveryStage::DecisionRecorded);
    let reacquired = store
        .claim_interaction(until, until + Duration::seconds(30))
        .await?
        .unwrap();
    assert!(reacquired.generation > abandoned.generation);
    assert!(store
        .record_interaction_result(&abandoned, until)
        .await
        .is_err());
    let result = store.record_interaction_result(&reacquired, until).await?;
    assert_eq!(
        store.record_interaction_result(&reacquired, until).await?,
        result
    );

    let later = until + Duration::seconds(30);
    let reacquired = store
        .claim_interaction(later, later + Duration::seconds(30))
        .await?
        .unwrap();
    assert_eq!(
        reacquired.stage,
        InteractionRecoveryStage::ToolResultRecorded
    );
    assert_eq!(
        store.record_interaction_result(&reacquired, later).await?,
        result
    );
    store
        .mark_interaction_model_started(&reacquired, later)
        .await?;
    assert!(store
        .mark_interaction_model_started(&reacquired, later)
        .await
        .is_err());
    let later = later + Duration::seconds(30);
    let next = store
        .claim_interaction(later, later + Duration::seconds(30))
        .await?
        .unwrap();
    assert_eq!(next.stage, InteractionRecoveryStage::ModelStartRecorded);
    store.fail_ambiguous_interaction(&next, later).await?;
    assert_eq!(
        store
            .get_task(&binding.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        TaskLifecycleState::Failed
    );
    assert!(store
        .claim_interaction(later + Duration::minutes(1), later + Duration::minutes(2))
        .await?
        .is_none());
    store.create_task(next_task).await?;
    Ok(())
}

#[tokio::test]
async fn whole_turn_cancel_removes_queued_work_and_expiry_rejects_late_decisions() -> Result<()> {
    use zen_agent_ports::RuntimeEventStorePort;

    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
    let cancelled = seed_interaction(&store, now).await?;
    let binding = &cancelled.binding;
    let decision = json!({"status": "answered", "text": "Markdown"});
    store.pause_for_interaction(&cancelled, None, now).await?;
    store
        .resolve_interaction(
            &binding.session_id,
            binding.owner_id,
            &cancelled.interaction_id,
            0,
            InteractionState::Resolved,
            &decision,
            now,
        )
        .await?;
    let claim = store
        .claim_interaction(now, now + Duration::seconds(30))
        .await?
        .unwrap();
    let cancelled_sequence = store
        .cancel_interaction_turn(
            &binding.session_id,
            binding.owner_id,
            &binding.turn_id,
            "cancel-fixture",
            "Cancel test turn",
            now,
        )
        .await?
        .expect("parked turn cancels");
    let events = store.list_session_events(&binding.session_id).await?;
    let terminal = events.last().expect("terminal event");
    assert_eq!(terminal.sequence_no as u64, cancelled_sequence);
    assert_eq!(
        terminal.event_kind,
        zen_agent_domain::RuntimeEventKind::TurnCancelled
    );
    let payload: zen_agent_domain::TurnCancelledPayload =
        serde_json::from_str(&terminal.payload_json)?;
    assert_eq!(payload.cancel_request_id, "cancel-fixture");
    assert_eq!(payload.turn_id, binding.turn_id);
    assert_eq!(
        store
            .get_task(&binding.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        TaskLifecycleState::Canceled
    );
    assert!(store.record_interaction_result(&claim, now).await.is_err());
    assert!(store
        .claim_interaction(
            cancelled.expires_at,
            cancelled.expires_at + Duration::seconds(30)
        )
        .await?
        .is_none());

    let expired = seed_interaction(&store, now).await?;
    store.pause_for_interaction(&expired, None, now).await?;
    let binding = &expired.binding;
    let (resolution, claim) = tokio::join!(
        store.resolve_interaction(
            &binding.session_id,
            binding.owner_id,
            &expired.interaction_id,
            0,
            InteractionState::Resolved,
            &decision,
            expired.expires_at
        ),
        store.claim_interaction(
            expired.expires_at,
            expired.expires_at + Duration::seconds(30)
        ),
    );
    assert_eq!(
        resolution.unwrap_err().to_string(),
        "interaction.revision_conflict"
    );
    let claim = claim.unwrap().unwrap();
    assert_eq!(claim.interaction.state, InteractionState::Expired);
    assert_eq!(
        store
            .record_interaction_result(&claim, expired.expires_at)
            .await?,
        json!({"status": "expired"})
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_opens_pre_interaction_database_without_changing_existing_tasks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let database = dir.path().join("runtime.db");
    let url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::now_utc();
    let seeded = seed_interaction(&store, now).await?;
    let before = store.get_task(&seeded.binding.task_id).await?.unwrap();
    drop(store);

    let old_database = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("DROP TABLE turn_interactions")
        .execute(&old_database)
        .await?;
    old_database.close().await;

    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let after = store.get_task(&seeded.binding.task_id).await?.unwrap();
    assert_eq!(before.lifecycle_state, after.lifecycle_state);
    assert_eq!(before.turn_id, after.turn_id);
    assert!(store
        .pending_interaction(&seeded.binding.session_id, seeded.binding.owner_id)
        .await?
        .is_none());
    store.pause_for_interaction(&seeded, None, now).await?;
    Ok(())
}
