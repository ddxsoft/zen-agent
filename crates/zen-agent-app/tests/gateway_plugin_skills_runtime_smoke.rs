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
