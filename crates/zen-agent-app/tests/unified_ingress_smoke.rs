use zen_agent_app::{
    SubmitIngressError, SubmitIngressRequest, SubmitIngressResult, SubmitIngressValidationError,
};

fn gateway_request(adapter_id: &str, thread: &str, text: &str) -> SubmitIngressRequest {
    SubmitIngressRequest {
        ingress_kind: "gateway".to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_message_id: None,
        external_thread_id: thread.to_owned(),
        external_user_id: None,
        text: text.to_owned(),
        attachments_json: None,
        skill_names: vec![],
    }
}

fn channel_request(adapter_id: &str, message: &str, thread: &str) -> SubmitIngressRequest {
    SubmitIngressRequest {
        ingress_kind: "channel".to_owned(),
        adapter_id: adapter_id.to_owned(),
        external_message_id: Some(message.to_owned()),
        external_thread_id: thread.to_owned(),
        external_user_id: Some("unified-user".to_owned()),
        text: "hello from unified channel".to_owned(),
        attachments_json: Some("[]".to_owned()),
        skill_names: vec![],
    }
}

#[tokio::test]
async fn invalid_unified_request_returns_typed_validation_error_before_side_effects(
) -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let mut request = gateway_request("gateway.loopback", "thread-invalid", "hello");
    request.external_thread_id = " ".to_owned();

    let error = app.channel().submit_ingress(request).await.unwrap_err();
    assert!(matches!(
        error,
        SubmitIngressError::Validation(SubmitIngressValidationError::MissingRequiredField(_))
    ));
    assert!(app.task().list_tasks().await?.is_empty());
    assert!(app
        .channel()
        .list_channel_traces(None, 10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn delegated_gateway_failure_does_not_fall_back_to_channel() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;

    let error = app
        .channel()
        .submit_ingress(gateway_request("feishu.default", "gateway-only", "hello"))
        .await
        .unwrap_err();
    assert!(matches!(&error, SubmitIngressError::Delegated(_)));
    assert!(error.to_string().contains("gateway not found"));
    assert!(app
        .channel()
        .list_channel_traces(None, 10)
        .await?
        .is_empty());
    assert!(app.task().list_tasks().await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn delegated_channel_failure_does_not_fall_back_to_gateway() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let error = app
        .channel()
        .submit_ingress(channel_request(
            "gateway.loopback",
            "channel-only",
            "thread-only",
        ))
        .await
        .unwrap_err();
    assert!(matches!(&error, SubmitIngressError::Delegated(_)));
    assert!(error
        .to_string()
        .contains("channel not found: gateway.loopback"));
    assert!(app.task().list_tasks().await?.is_empty());
    Ok(())
}

#[allow(dead_code)]
fn result_arms_remain_route_specific(result: SubmitIngressResult) {
    match result {
        SubmitIngressResult::Gateway(gateway) => {
            let _ = gateway.applied_skills;
        }
        SubmitIngressResult::Channel(channel) => {
            let _ = channel.channel_trace_id;
        }
    }
}

#[tokio::test]
async fn unified_gateway_preserves_create_reuse_and_skill_semantics() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let mut request = gateway_request("gateway.loopback", "unified-gateway", "summarize this");
    request.skill_names = vec!["skill.safe-execution".to_owned()];

    let SubmitIngressResult::Gateway(first) = app.channel().submit_ingress(request).await? else {
        panic!("expected gateway result");
    };
    let captured = app.captured_messages_for_test();
    assert!(captured[0].content.contains("Loaded skill blocks:"));
    assert!(captured[0].content.contains("skill.safe-execution"));

    let second = app
        .channel()
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "unified-gateway".to_owned(),
            "second turn".to_owned(),
            vec![],
        )
        .await?;

    assert!(first.created_session);
    assert!(!second.created_session);
    assert_eq!(first.session_id, second.session_id);
    assert_eq!(first.applied_skills, ["skill.safe-execution"]);
    assert!(!first.task_id.is_empty());
    assert!(!second.task_id.is_empty());
    Ok(())
}

#[tokio::test]
async fn unified_gateway_preserves_interrupted_session_rejection() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let SubmitIngressResult::Gateway(first) = app
        .channel()
        .submit_ingress(gateway_request(
            "gateway.loopback",
            "unified-interrupted",
            "first turn",
        ))
        .await?
    else {
        panic!("expected gateway result");
    };
    app.session().interrupt_session(first.session_id).await?;

    let error = app
        .channel()
        .submit_ingress(gateway_request(
            "gateway.loopback",
            "unified-interrupted",
            "must fail",
        ))
        .await
        .unwrap_err();
    assert!(matches!(&error, SubmitIngressError::Delegated(_)));
    assert!(error.to_string().contains("session interrupted"));
    Ok(())
}
