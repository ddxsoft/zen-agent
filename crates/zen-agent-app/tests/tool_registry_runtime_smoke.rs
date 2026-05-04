use anyhow::Result;

#[tokio::test]
async fn submit_prompt_executes_registered_native_tool_without_echo_hardcoding() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"tool_mode\":\"native\""));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_routes_legacy_tool_through_compatibility_adapter() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(tool_calls[0].tool_name, "legacy.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"compatibility_adapter\":\"p4-m3\""));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_marks_task_failed_when_tool_is_not_registered() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:unknown.tool {\"text\":\"hello\"}".to_owned(),
        )
        .await
        .expect_err("unknown tool should fail");

    assert!(err.to_string().contains("unsupported tool: unknown.tool"));

    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task_id = session.latest_task_id.expect("failed task id");
    let task = service
        .get_task(task_id)
        .await?
        .expect("failed task should persist");

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(
        service
            .list_task_tool_calls(task.task_id.clone())
            .await?
            .len(),
        0
    );
    Ok(())
}
