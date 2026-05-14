use anyhow::Result;

#[tokio::test]
async fn gateway_ingress_creates_then_reuses_service_owned_session() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;

    let first = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-1".to_owned(),
            "hello from gateway".to_owned(),
            vec![],
        )
        .await?;
    let second = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-1".to_owned(),
            "second turn".to_owned(),
            vec![],
        )
        .await?;

    assert!(first.created_session);
    assert!(!second.created_session);
    assert_eq!(first.session_id, second.session_id);
    Ok(())
}

#[tokio::test]
async fn gateway_ingress_attaches_skill_context_before_model_call() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;

    let _ = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-2".to_owned(),
            "summarize this".to_owned(),
            vec!["skill.safe-execution".to_owned()],
        )
        .await?;

    let captured = service.captured_messages_for_test();
    assert!(captured[0].content.contains("Loaded skill blocks:"));
    assert!(captured[0].content.contains("skill.safe-execution"));
    Ok(())
}

#[tokio::test]
async fn direct_submit_prompt_attaches_selected_skill_context_before_model_call() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    let _ = service
        .submit_prompt_with_skills(
            started.session_id.clone(),
            "summarize this".to_owned(),
            vec!["skill.safe-execution".to_owned()],
        )
        .await?;

    let captured = service.captured_messages_for_test();
    assert!(captured[0].content.contains("Loaded skill blocks:"));
    assert!(captured[0].content.contains("skill.safe-execution"));
    Ok(())
}

#[tokio::test]
async fn runtime_threads_tools_and_tool_replay_into_follow_up_model_request() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;
    let requests = service.captured_requests_for_test();

    assert_eq!(reply.assistant_text, "tool-finished: hello");
    assert_eq!(requests.len(), 2);
    assert!(requests[0]
        .tools
        .iter()
        .any(|tool| tool.name == "native.echo"));
    assert_eq!(requests[1].messages.len(), requests[0].messages.len() + 2);
    assert_eq!(
        requests[1].messages[requests[1].messages.len() - 2]
            .tool_calls
            .len(),
        1
    );
    assert_eq!(
        requests[1].messages[requests[1].messages.len() - 1]
            .tool_call_id
            .as_deref(),
        Some("recording-tool-call-1")
    );
    Ok(())
}
