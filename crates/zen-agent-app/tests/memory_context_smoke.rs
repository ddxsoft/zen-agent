use anyhow::Result;

#[tokio::test]
async fn submit_prompt_injects_user_workspace_and_session_memory_into_system_context() -> Result<()>
{
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .remember_user_memory("user-name".to_owned(), "The user is ddxso.".to_owned())
        .await?;
    service
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "workspace".to_owned(),
            "This repository is zen-agent.".to_owned(),
        )
        .await?;
    service
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "current-focus".to_owned(),
            "Current milestone is p4-m1.".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "hello".to_owned())
        .await?;

    assert!(captured[0].content.contains("USER MEMORY"));
    assert!(captured[0].content.contains("WORKSPACE MEMORY"));
    assert!(captured[0].content.contains("SESSION MEMORY"));
    Ok(())
}
