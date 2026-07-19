use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::SubmitPromptInput;
use zen_agent_domain::{
    ApprovalRequiredPayload, ApprovalResolvedPayload, ToolCallCompletedPayload,
    ToolCallRequestedPayload, ToolCallStartedPayload,
};

#[tokio::test]
async fn normal_tool_events_share_the_explicit_turn_and_safe_projection() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let turn_id = Uuid::new_v4().to_string();

    service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: r#"tool:native.echo {"text":"hello"}"#.to_owned(),
            skill_names: Vec::new(),
        })
        .await?;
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

    let error = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: r#"tool:unknown.tool {"value":"hello"}"#.to_owned(),
            skill_names: Vec::new(),
        })
        .await
        .expect_err("unknown tool is rejected");
    assert!(error.to_string().contains("policy rejected tool"));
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

    let error = service
        .session()
        .submit_prompt_with_input(SubmitPromptInput {
            session_id: session.session_id.clone(),
            turn_id: Some(turn_id.clone()),
            prompt_text: "please request invalid tool call".to_owned(),
            skill_names: Vec::new(),
        })
        .await
        .expect_err("invalid model tool call is rejected");
    assert!(error.to_string().contains("missing tool name"));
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
    let error = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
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

    service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "deny".to_owned(),
            "not safe".to_owned(),
        )
        .await?;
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
