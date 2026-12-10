use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;
use zen_agent_app::{RuntimeTestBuilder, SubmitPromptInput, TrustedIngressContext};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, InteractionDecision,
    InteractionKind, ModelMessage, ModelMessageRole, ModelToolCall, SessionId, TurnInteraction,
    UserId,
};
use zen_agent_ports::{ChatModelPort, TurnInteractionStorePort};

#[path = "support/p0_interaction_fixture.rs"]
mod fixture;

#[derive(Clone)]
struct PlanModel;

impl PlanModel {
    fn submit_plan(id: &str, markdown: &str, expected_revision: u64) -> ChatCompletionOutcome {
        ChatCompletionOutcome::ToolCalls {
            tool_calls: vec![ModelToolCall {
                tool_call_id: id.to_owned(),
                tool_name: "plan.submit".to_owned(),
                arguments_json:
                    json!({"markdown": markdown, "expected_revision": expected_revision})
                        .to_string(),
            }],
        }
    }
}

#[async_trait]
impl ChatModelPort for PlanModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let last = request
            .messages
            .iter()
            .rfind(|message| message.role == ModelMessageRole::Tool);
        let outcome = match last.and_then(|message| message.tool_call_id.as_deref()) {
            None if request.tools.iter().any(|tool| tool.name == "plan.submit") => {
                let ChatCompletionOutcome::ToolCalls { mut tool_calls } =
                    Self::submit_plan("plan-a", "Plan A", 0)
                else {
                    unreachable!()
                };
                tool_calls.push(ModelToolCall {
                    tool_call_id: "must-skip-write".to_owned(),
                    tool_name: "native.fs.write".to_owned(),
                    arguments_json: json!({"path": "blocked.txt", "content": "test"}).to_string(),
                });
                ChatCompletionOutcome::ToolCalls { tool_calls }
            }
            Some("must-skip-write") => {
                let result: Value = serde_json::from_str(&last.unwrap().content)?;
                assert_eq!(result["reason_code"], "interaction.batch_skipped");
                let review = request
                    .messages
                    .iter()
                    .find(|message| message.tool_call_id.as_deref() == Some("plan-a"))
                    .unwrap();
                let review: Value = serde_json::from_str(&review.content)?;
                assert_eq!(review["status"], "returned");
                assert_eq!(review["feedback"], "Add tests");
                Self::submit_plan("plan-b", "Plan B with tests", 1)
            }
            Some("plan-b") => {
                let review: Value = serde_json::from_str(&last.unwrap().content)?;
                assert_eq!(review["status"], "approved");
                assert!(!request.tools.iter().any(|tool| tool.name == "plan.submit"));
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("Finished"),
                }
            }
            _ => ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("Plan tool unavailable"),
            },
        };
        Ok(ChatCompletionResult { outcome })
    }
}

fn approve(plan: &TurnInteraction) -> InteractionDecision {
    InteractionDecision::ApprovePlan {
        plan_id: plan.payload["plan_id"].as_str().unwrap().to_owned(),
        plan_revision: plan.payload["plan_revision"].as_u64().unwrap(),
        digest: plan.payload["digest"].as_str().unwrap().to_owned(),
    }
}

#[tokio::test]
async fn review_survives_restart_and_returns_then_approves_an_immutable_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("runtime.db")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let build = || async {
        RuntimeTestBuilder::sqlite()
            .with_database_url(&url)
            .build_app_with_chat_model(PlanModel)
            .await
    };
    let app = build().await?;
    let session = app.session().start_session().await?;
    let id = SessionId(Uuid::parse_str(&session.session_id)?);
    let owner = UserId::local_single_user();
    app.set_session_plan_mode(&id, true).await?;
    let loopback = "127.0.0.1:8080".parse()?;
    let ingress = TrustedIngressContext::local_loopback_control_plane(loopback, Some(loopback))?
        .with_interaction_capabilities(vec![InteractionKind::PlanReview]);
    let reply = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id,
                turn_id: None,
                prompt_text: "Make a plan".to_owned(),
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
    drop(app);
    let app = build().await?;
    assert!(app.is_session_plan_mode(&id).await?);
    let a = app.pending_turn_interaction(&id, owner).await?.unwrap();
    assert_eq!(a.payload["markdown"], "Plan A");
    assert_eq!(
        app.set_session_plan_mode(&id, false)
            .await
            .unwrap_err()
            .to_string(),
        "interaction.plan_review_pending"
    );
    let InteractionDecision::ApprovePlan {
        plan_id,
        plan_revision,
        digest,
    } = approve(&a)
    else {
        unreachable!()
    };
    assert_eq!(plan_revision, 1);
    app.resolve_turn_interaction(
        &id,
        owner,
        &a.interaction_id,
        a.revision,
        InteractionDecision::ReturnPlan {
            plan_id,
            plan_revision,
            digest,
            feedback: "Add tests".to_owned(),
        },
    )
    .await?;
    assert!(app.is_session_plan_mode(&id).await?);
    assert!(app.resume_one_turn_interaction().await?);
    let b = app.pending_turn_interaction(&id, owner).await?.unwrap();
    assert_eq!(b.binding.turn_id, a.binding.turn_id);
    assert_eq!(b.payload["plan_revision"], 2);
    assert_ne!(b.payload["digest"], a.payload["digest"]);
    for stale_id in [&a.interaction_id, &b.interaction_id] {
        let error = app
            .resolve_turn_interaction(&id, owner, stale_id, b.revision, approve(&a))
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("interaction.revision_conflict"),
            "{error}"
        );
    }
    app.resolve_turn_interaction(&id, owner, &b.interaction_id, b.revision, approve(&b))
        .await?;
    assert!(!app.is_session_plan_mode(&id).await?);
    assert!(app.resume_one_turn_interaction().await?);
    assert_eq!(
        app.task()
            .get_task(reply.task_id)
            .await?
            .unwrap()
            .lifecycle_state,
        "COMPLETED"
    );
    Ok(())
}

async fn seed_plan(
    store: &zen_agent_adapters::SqliteRuntimeStateStore,
    now: time::OffsetDateTime,
) -> Result<zen_agent_domain::NewTurnInteraction> {
    let mut plan = fixture::seed_interaction(store, now).await?;
    plan.kind = InteractionKind::PlanReview;
    plan.checkpoint.capabilities = vec![InteractionKind::PlanReview];
    plan.payload = json!({"markdown": "Change only after approval"});
    plan.checkpoint.messages.truncate(1);
    let ChatCompletionOutcome::ToolCalls { tool_calls } =
        PlanModel::submit_plan(&plan.binding.tool_call_id, "Change only after approval", 0)
    else {
        unreachable!()
    };
    plan.checkpoint
        .messages
        .push(ModelMessage::assistant_tool_calls(tool_calls));
    store.set_plan_mode(&plan.binding.session_id, true).await?;
    Ok(plan)
}

async fn review_store(
    dir: &tempfile::TempDir,
) -> Result<zen_agent_adapters::SqliteRuntimeStateStore> {
    let path = dir.path().join("state.db");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await
}

#[tokio::test]
async fn manual_exit_and_plan_submission_follow_transaction_order() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = review_store(&dir).await?;
    let now = time::OffsetDateTime::now_utc();
    for exit_first in [true, false] {
        let plan = seed_plan(&store, now).await?;
        let session = &plan.binding.session_id;
        let barrier = tokio::sync::Barrier::new(2);
        let exit = async {
            if !exit_first {
                barrier.wait().await;
            }
            let result = store.set_plan_mode(session, false).await;
            if exit_first {
                barrier.wait().await;
            }
            result
        };
        let submit = async {
            if exit_first {
                barrier.wait().await;
            }
            let result = store.pause_for_interaction(&plan, None, now).await;
            if !exit_first {
                barrier.wait().await;
            }
            result
        };
        let (exit, submit) = tokio::join!(exit, submit);
        if exit_first {
            exit?;
            assert_eq!(
                submit.unwrap_err().to_string(),
                "interaction.plan_mode_inactive"
            );
            assert!(!store.plan_mode(session, true).await?);
        } else {
            submit?;
            assert_eq!(
                exit.unwrap_err().to_string(),
                "interaction.plan_review_pending"
            );
            assert!(store.plan_mode(session, false).await?);
            let expiry = plan.expires_at + time::Duration::seconds(1);
            let claim = store
                .claim_interaction(expiry, expiry + time::Duration::seconds(5))
                .await?
                .unwrap();
            assert_eq!(
                claim.interaction.state,
                zen_agent_domain::InteractionState::Expired
            );
            assert!(store.plan_mode(session, false).await?);
            store.set_plan_mode(session, false).await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn decisions_are_fenced_and_cancelling_keeps_plan_mode() -> Result<()> {
    use zen_agent_domain::{InteractionState, PlanReview};
    let dir = tempfile::tempdir()?;
    let store = review_store(&dir).await?;
    let now = time::OffsetDateTime::now_utc();
    let plan = seed_plan(&store, now).await?;
    let session = &plan.binding.session_id;
    let owner = plan.binding.owner_id;
    store.pause_for_interaction(&plan, None, now).await?;
    let pending = store.pending_interaction(session, owner).await?.unwrap();
    let review: PlanReview = serde_json::from_value(pending.payload.clone())?;
    let (_, approve) = approve(&pending).for_plan(&review)?;
    let (_, return_plan) = InteractionDecision::ReturnPlan {
        plan_id: review.plan_id.clone(),
        plan_revision: review.plan_revision,
        digest: review.digest.clone(),
        feedback: "Add tests".to_owned(),
    }
    .for_plan(&review)?;
    let barrier = tokio::sync::Barrier::new(2);
    let resolve = async |decision: &Value| {
        barrier.wait().await;
        store
            .resolve_interaction(
                session,
                owner,
                &pending.interaction_id,
                pending.revision,
                InteractionState::Resolved,
                decision,
                now,
            )
            .await
    };
    let (approved, returned) = tokio::join!(resolve(&approve), resolve(&return_plan));
    assert_ne!(approved.is_ok(), returned.is_ok());
    assert_eq!(store.plan_mode(session, true).await?, returned.is_ok());

    let plan = seed_plan(&store, now).await?;
    let session = &plan.binding.session_id;
    store.pause_for_interaction(&plan, None, now).await?;
    assert!(store
        .cancel_interaction_turn(
            session,
            owner,
            &plan.binding.turn_id,
            "cancel-plan",
            "Cancel test plan",
            now
        )
        .await?
        .is_some());
    assert!(store.plan_mode(session, false).await?);
    Ok(())
}
