use anyhow::Result;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;
use zen_agent_app::SubmitPromptInput;
use zen_agent_domain::{
    ApprovalRequiredPayload, ApprovalResolvedPayload, ToolCallCompletedPayload,
    ToolCallRequestedPayload, ToolCallStartedPayload,
};

async fn wait_for_event_kind(
    service: &zen_agent_app::ZenAgentApp,
    session_id: &str,
    kind: &str,
) -> Result<()> {
    timeout(Duration::from_secs(5), async {
        loop {
            let events = service
                .session()
                .list_runtime_events_after(session_id.to_owned(), 0)
                .await?;
            if events.iter().any(|event| event.event_kind == kind) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("timeout waiting for {kind}"))?
}

#[tokio::test]
async fn normal_tool_events_share_the_explicit_turn_and_safe_projection() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let ack = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: r#"tool:native.echo {"text":"hello"}"#.to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");
    wait_for_event_kind(&service, &session.session_id, "ToolCallCompleted").await?;
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;

    let requested: ToolCallRequestedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallRequested")
            .expect("requested")
            .payload_json,
    )?;
    let started: ToolCallStartedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallStarted")
            .expect("started")
            .payload_json,
    )?;
    let completed: ToolCallCompletedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallCompleted")
            .expect("completed")
            .payload_json,
    )?;

    assert_eq!(requested.turn_id, turn_id);
    assert_eq!(started.turn_id, requested.turn_id);
    assert_eq!(completed.turn_id, requested.turn_id);
    assert_eq!(started.tool_call_id, requested.tool_call_id);
    assert_eq!(completed.tool_call_id, requested.tool_call_id);
    let projection = completed
        .output_projection_json
        .expect("display projection");
    assert!(!projection.is_empty());
    assert!(projection.len() <= 16 * 1024);
    Ok(())
}

#[tokio::test]
async fn rejected_tool_completion_keeps_the_explicit_turn() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let ack = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: r#"tool:unknown.tool {"value":"hello"}"#.to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");
    wait_for_event_kind(&service, &session.session_id, "ToolCallCompleted").await?;
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let completed: ToolCallCompletedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallCompleted")
            .expect("completed")
            .payload_json,
    )?;

    assert_eq!(completed.turn_id, turn_id);
    assert_eq!(completed.outcome, "REJECTED");
    assert!(completed.output_projection_json.is_some());
    Ok(())
}

#[tokio::test]
async fn invalid_model_tool_call_keeps_the_explicit_turn_and_projection() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let ack = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: "please request invalid tool call".to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(ack.task_lifecycle_state, "PLANNED");
    wait_for_event_kind(&service, &session.session_id, "ToolCallCompleted").await?;
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let requested: ToolCallRequestedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallRequested")
            .expect("requested")
            .payload_json,
    )?;
    let completed: ToolCallCompletedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallCompleted")
            .expect("completed")
            .payload_json,
    )?;

    assert_eq!(requested.turn_id, turn_id);
    assert_eq!(completed.turn_id, requested.turn_id);
    assert_eq!(completed.tool_call_id, requested.tool_call_id);
    assert_eq!(completed.outcome, "FAILED");
    assert!(completed.output_projection_json.is_some());
    Ok(())
}

#[tokio::test]
async fn executor_failure_keeps_the_explicit_turn_and_projection() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.path().to_path_buf())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    let waiting = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: r#"tool:native.fs.write {"path":"missing/note.txt","content":"blocked"}"#
                .to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "PLANNED");
    wait_for_event_kind(&service, &session.session_id, "ApprovalRequired").await?;
    let approval_id = service
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?
        .into_iter()
        .find(|event| event.event_kind == "ApprovalRequired")
        .map(|event| serde_json::from_str::<ApprovalRequiredPayload>(&event.payload_json))
        .transpose()?
        .expect("approval required")
        .approval_request_id;
    let error = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await
        .expect_err("write without create_dirs fails");
    assert!(error
        .to_string()
        .contains("parent directory does not exist"));
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let requested: ToolCallRequestedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallRequested")
            .expect("requested")
            .payload_json,
    )?;
    let started: ToolCallStartedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ToolCallStarted")
            .expect("started")
            .payload_json,
    )?;
    let completed: ToolCallCompletedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| {
                event.event_kind == "ToolCallCompleted" && event.payload_json.contains("\"FAILED\"")
            })
            .expect("completed")
            .payload_json,
    )?;

    assert_eq!(requested.turn_id, turn_id);
    assert_eq!(started.turn_id, requested.turn_id);
    assert_eq!(completed.turn_id, requested.turn_id);
    assert_eq!(started.tool_call_id, requested.tool_call_id);
    assert_eq!(completed.tool_call_id, requested.tool_call_id);
    assert_eq!(completed.outcome, "FAILED");
    assert!(completed.output_projection_json.is_some());
    Ok(())
}

#[tokio::test]
async fn approval_denied_completion_preserves_turn_and_tool_correlation() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();
    let waiting = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: r#"tool:native.shell.run {"command":"echo hello"}"#.to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "PLANNED");
    wait_for_event_kind(&service, &session.session_id, "ApprovalRequired").await?;
    let approval_id = service
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?
        .into_iter()
        .find(|event| event.event_kind == "ApprovalRequired")
        .map(|event| serde_json::from_str::<ApprovalRequiredPayload>(&event.payload_json))
        .transpose()?
        .expect("approval required")
        .approval_request_id;

    service
        .task()
        .respond_approval(approval_id, "deny".to_owned(), "not safe".to_owned())
        .await?;
    wait_for_event_kind(&service, &session.session_id, "ToolCallCompleted").await?;
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let required: ApprovalRequiredPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ApprovalRequired")
            .expect("required")
            .payload_json,
    )?;
    let resolved: ApprovalResolvedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| event.event_kind == "ApprovalResolved")
            .expect("resolved")
            .payload_json,
    )?;
    let completed: ToolCallCompletedPayload = serde_json::from_str(
        &events
            .iter()
            .find(|event| {
                event.event_kind == "ToolCallCompleted" && event.payload_json.contains("DENIED")
            })
            .expect("completed")
            .payload_json,
    )?;

    assert_eq!(required.turn_id, turn_id);
    assert_eq!(resolved.turn_id, required.turn_id);
    assert_eq!(completed.turn_id, required.turn_id);
    assert_eq!(resolved.tool_call_id, required.tool_call_id);
    assert_eq!(completed.tool_call_id, required.tool_call_id);
    assert_eq!(completed.outcome, "DENIED");
    let projection = completed
        .output_projection_json
        .expect("display projection");
    assert!(!projection.is_empty());
    assert!(projection.len() <= 16 * 1024);
    Ok(())
}
