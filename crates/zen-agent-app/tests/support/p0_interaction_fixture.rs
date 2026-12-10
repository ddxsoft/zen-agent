use anyhow::Result;
use serde_json::json;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ApprovalSource, ExecutionOrigin, InteractionBinding, InteractionCheckpoint, InteractionId,
    InteractionKind, InteractionModelRoute, ModelMessage, ModelToolCall, NewTurnInteraction,
    SessionId, SessionLifecycleState, SessionRecord, TaskId, TaskLifecycleState, TaskRecord,
    UserId,
};
use zen_agent_ports::{SessionStorePort, TaskStorePort};

fn make_call(id: &str, name: &str) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.to_owned(),
        tool_name: name.to_owned(),
        arguments_json: "{}".to_owned(),
    }
}

pub async fn seed_interaction(
    store: &SqliteRuntimeStateStore,
    now: OffsetDateTime,
) -> Result<NewTurnInteraction> {
    let session = SessionRecord {
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        owner_id: UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    };
    store.create_session(session.clone()).await?;
    let task = TaskRecord {
        task_id: TaskId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
        turn_id: Uuid::new_v4().to_string(),
        workspace_id: session.workspace_id.clone(),
        input_text: "Choose a format".to_owned(),
        lifecycle_state: TaskLifecycleState::Executing,
        created_at: now,
        updated_at: now,
    };
    store.create_task(task.clone()).await?;

    Ok(NewTurnInteraction {
        interaction_id: InteractionId(Uuid::new_v4()),
        binding: InteractionBinding {
            owner_id: session.owner_id,
            workspace_id: session.workspace_id,
            session_id: session.session_id,
            task_id: task.task_id,
            turn_id: task.turn_id,
            tool_call_id: "call-1".to_owned(),
        },
        kind: InteractionKind::Question,
        payload: json!({"question": "Which format?"}),
        plan_mode_default: false,
        checkpoint: InteractionCheckpoint {
            prompt_mode: zen_agent_domain::InteractionPromptMode::Normal,
            origin: ExecutionOrigin::LocalInteractive,
            project_id: None,
            route: InteractionModelRoute {
                route_id: "primary".to_owned(),
                provider: "scripted".to_owned(),
                model: "test-model".to_owned(),
                profile_id: None,
            },
            capabilities: vec![InteractionKind::Question],
            approval_source: ApprovalSource::ExistingClient,
            remaining_model_steps: 2,
            unknown_or_invisible_reject_count: 1,
            next_event_sequence: 8,
            messages: vec![
                ModelMessage::user("Choose a format"),
                ModelMessage::assistant_tool_calls(vec![
                    make_call("write", "native.fs.write"),
                    make_call("call-1", "ask_user_question"),
                ]),
            ],
        },
        expires_at: now + Duration::hours(24),
    })
}
