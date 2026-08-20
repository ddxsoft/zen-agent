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
        &error,
        SubmitIngressError::Validation(SubmitIngressValidationError::MissingRequiredField(_))
    ));
    let source = std::error::Error::source(&error).expect("validation error source");
    assert_eq!(
        source.to_string(),
        "submit ingress field external_thread_id is required"
    );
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
    let source = std::error::Error::source(&error).expect("delegated error source");
    assert!(source.to_string().contains("gateway not found"));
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
    let system = zen_agent_app::combined_system_message_content(&captured);
    assert!(system.contains("Loaded skill blocks:"));
    assert!(system.contains("skill.safe-execution"));

    let SubmitIngressResult::Gateway(second) = app
        .channel()
        .submit_ingress(gateway_request(
            "gateway.loopback",
            "unified-gateway",
            "second turn",
        ))
        .await?
    else {
        panic!("expected gateway result");
    };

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

#[tokio::test]
async fn unified_channel_preserves_review_active_and_duplicate_lineage() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;

    let SubmitIngressResult::Channel(review) = app
        .channel()
        .submit_ingress(channel_request(
            "feishu.default",
            "unified-review",
            "unified-thread",
        ))
        .await?
    else {
        panic!("expected channel result");
    };
    assert_eq!(review.binding_state, "REVIEW_NEEDED");
    assert!(review.task_id.is_empty());
    assert!(review.channel_trace_id.is_some());

    app.channel()
        .approve_channel_binding(zen_agent_app::ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "unified-user".to_owned(),
            external_thread_id: "unified-thread".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve unified ingress fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let active_request = channel_request("feishu.default", "unified-active", "unified-thread");
    let SubmitIngressResult::Channel(active) =
        app.channel().submit_ingress(active_request.clone()).await?
    else {
        panic!("expected channel result");
    };
    let SubmitIngressResult::Channel(duplicate) =
        app.channel().submit_ingress(active_request).await?
    else {
        panic!("expected channel result");
    };

    assert_eq!(active.binding_state, "ACTIVE");
    assert!(!active.task_id.is_empty());
    assert!(duplicate.duplicate_ingress);
    assert_eq!(duplicate.task_id, active.task_id);
    assert_eq!(duplicate.channel_trace_id, active.channel_trace_id);
    assert_eq!(app.task().list_tasks().await?.len(), 1);
    assert_eq!(
        app.channel()
            .list_channel_traces(Some("feishu.default"), 10)
            .await?
            .len(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn unified_channel_preserves_im_control_before_task_routing() -> anyhow::Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    app.channel()
        .configure_channel_im_controls(zen_agent_app::ConfigureChannelImControlsRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;
    app.channel()
        .approve_channel_binding(zen_agent_app::ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "unified-user".to_owned(),
            external_thread_id: "unified-control".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve unified control fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let mut request = channel_request(
        "feishu.default",
        "unified-control-message",
        "unified-control",
    );
    request.text = "#zen status".to_owned();

    let SubmitIngressResult::Channel(result) = app.channel().submit_ingress(request).await? else {
        panic!("expected channel result");
    };
    assert!(result.task_id.is_empty());
    assert_eq!(result.command_kind.as_deref(), Some("status"));
    assert_eq!(
        result.command_outcome.as_deref(),
        Some("control.status.ready")
    );
    assert!(app.task().list_tasks().await?.is_empty());
    Ok(())
}
