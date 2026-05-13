use zen_agent_app::{build_sqlite_backed_app_service, ChannelIngressRequest};

#[tokio::test]
async fn channel_ingress_creates_session_then_reuses_thread_binding_idempotently(
) -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service.enable_channel_by_adapter_id("feishu.default").await?;

    let first = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m1".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "hello from feishu".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;
    let second = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m2".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "second message".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;
    let duplicate = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m2".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "second message duplicated".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await?;

    assert!(first.created_session);
    assert!(!second.created_session);
    assert!(!duplicate.created_session);
    assert!(duplicate.duplicate_ingress);
    assert_eq!(first.session_id, second.session_id);
    assert_eq!(second.task_id, duplicate.task_id);

    let diagnostics = service.inspect_session_diagnostics(&first.session_id).await?;
    assert_eq!(
        diagnostics.latest_channel_adapter_id.as_deref(),
        Some("feishu.default")
    );
    assert_eq!(
        diagnostics.latest_channel_thread_id.as_deref(),
        Some("thread-1")
    );
    Ok(())
}
