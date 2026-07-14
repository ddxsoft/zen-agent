use anyhow::Result;
use zen_agent_app::{ConfigureChannelImControlsRequest, RuntimeTestBuilder};

#[tokio::test]
async fn configure_controls_updates_channel_local_default_off_policy() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let channels = app.channel().ensure_builtin_channel_seeds().await?;
    let feishu = channels
        .into_iter()
        .find(|channel| channel.adapter_id == "feishu.default")
        .expect("feishu seed");
    assert!(!feishu.im_controls_enabled);

    let configured = app
        .channel()
        .configure_channel_im_controls(ConfigureChannelImControlsRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;
    assert!(configured.im_controls_enabled);
    Ok(())
}

#[tokio::test]
async fn exact_control_routes_before_task_and_replays_duplicate() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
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
            external_user_id: "control-user".to_owned(),
            external_thread_id: "control-thread".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "control test".to_owned(),
            operator_id: "test".to_owned(),
        })
        .await?;
    let request = |text: &str| zen_agent_app::ChannelIngressRequest {
        adapter_id: "feishu.default".to_owned(),
        external_message_id: "control-status".to_owned(),
        external_thread_id: "control-thread".to_owned(),
        external_user_id: "control-user".to_owned(),
        text: text.to_owned(),
        attachments_json: "[]".to_owned(),
        cursor: None,
        received_at: None,
        skill_names: vec![],
    };
    let first = app
        .channel()
        .submit_channel_ingress(request("#zen status"))
        .await?;
    assert!(first.task_id.is_empty());
    assert_eq!(first.command_kind.as_deref(), Some("status"));
    assert_eq!(
        first.command_outcome.as_deref(),
        Some("control.status.ready")
    );
    let diagnostics = app
        .channel()
        .list_channel_ingress_diagnostics(Some("feishu.default"), 10)
        .await?;
    assert_eq!(diagnostics[0].command_kind.as_deref(), Some("status"));
    assert_eq!(
        diagnostics[0].command_outcome.as_deref(),
        Some("control.status.ready")
    );
    let trace = app
        .channel()
        .inspect_channel_trace(first.channel_trace_id.as_deref().expect("trace"))
        .await?;
    assert_eq!(
        trace.command_outcome.as_deref(),
        Some("control.status.ready")
    );
    assert!(trace.egress_event_id.is_some());
    let second = app
        .channel()
        .submit_channel_ingress(request("#zen status"))
        .await?;
    assert!(second.duplicate_ingress);
    assert_eq!(second.channel_trace_id, first.channel_trace_id);
    assert_eq!(second.command_kind, first.command_kind);
    assert_eq!(second.command_outcome, first.command_outcome);
    Ok(())
}

#[tokio::test]
async fn exact_control_disabled_is_a_complete_no_task_result() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    let result = app
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "control-disabled".to_owned(),
            external_thread_id: "control-thread".to_owned(),
            external_user_id: "control-user".to_owned(),
            text: "#zen stop".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    assert!(result.task_id.is_empty());
    assert_eq!(result.command_kind.as_deref(), Some("stop"));
    assert_eq!(result.command_outcome.as_deref(), Some("control.disabled"));
    Ok(())
}
