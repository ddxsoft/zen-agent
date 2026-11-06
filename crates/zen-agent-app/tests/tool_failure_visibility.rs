use anyhow::Result;
use zen_agent_app::RuntimeTestBuilder;

#[tokio::test]
async fn unconfigured_shell_is_not_offered_to_the_model() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let tools = app.list_visible_tools_for_model().await?;
    assert!(!tools.iter().any(|t| t.name == "native.shell.run"));
    assert!(tools.iter().any(|t| t.name == "native.echo"));
    Ok(())
}

#[tokio::test]
async fn unconfigured_shell_fails_before_asking_for_approval() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let session = app.session().start_session().await?;
    let result = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            r#"tool:native.shell.run {"command":"echo must-not-execute"}"#.into(),
        )
        .await;
    assert!(
        result.is_err(),
        "unavailable execution must not request approval"
    );
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    assert!(!events.iter().any(|e| e.event_kind == "ApprovalRequired"));
    assert!(!events.iter().any(|e| e.event_kind == "ToolCallStarted"));
    let receipt = events
        .iter()
        .find(|e| e.event_kind == "ToolCallCompleted")
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(&receipt.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;
    assert_eq!(output["not_executed"], true);
    assert_eq!(output["reason"], "sandbox.backend_unavailable");
    assert_eq!(
        events
            .iter()
            .filter(|e| e.event_kind == "AssistantTurnFailed")
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn approved_tool_failure_has_one_visible_terminal_and_releases_the_turn() -> Result<()> {
    let root = tempfile::tempdir()?;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(root.path().into())
        .build_app()
        .await?;
    let session = app.session().start_session().await?;
    let waiting = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            r#"tool:native.fs.write {"path":"missing/note.txt","content":"blocked"}"#.into(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let err = app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "local regression".into(),
        )
        .await;
    assert!(err.is_err());
    let events = app
        .session()
        .list_runtime_events_after(session.session_id.clone(), 0)
        .await?;
    let terminal: Vec<_> = events
        .iter()
        .filter(|e| e.event_kind == "AssistantTurnFailed")
        .collect();
    assert_eq!(
        terminal.len(),
        1,
        "failed tool must leave an assistant failure for TUI replay"
    );
    let payload: serde_json::Value = serde_json::from_str(&terminal[0].payload_json)?;
    assert_eq!(payload["task_id"], waiting.task_id);
    assert!(!payload["display_message"].as_str().unwrap().is_empty());
    assert!(!payload["display_message"]
        .as_str()
        .unwrap()
        .contains("parent directory"));
    let task_failure = events
        .iter()
        .find(|e| e.event_kind == "TaskStateChanged" && e.payload_json.contains("FAILED"))
        .unwrap();
    assert!(terminal[0].sequence_no > task_failure.sequence_no);
    let next = app
        .session()
        .submit_prompt(
            session.session_id,
            r#"tool:native.echo {"text":"after failure"}"#.into(),
        )
        .await?;
    assert_eq!(next.task_lifecycle_state, "COMPLETED");
    assert!(!root.path().join("missing/note.txt").exists());
    Ok(())
}
