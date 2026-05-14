use zen_agent_app::{
    build_sqlite_backed_app_service, ChannelBindingReviewRequest, ChannelIngressRequest,
};

#[tokio::test]
async fn channel_delivery_outbox_records_queued_attempt_without_changing_task_truth(
) -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            external_thread_id: "subject:demo".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approved delivery path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let result = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "mail-1".to_owned(),
            external_thread_id: "subject:demo".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            text: "please draft a reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let queued = service
        .queue_channel_assistant_response(&result.session_id, "draft response body".to_owned())
        .await?;
    assert_eq!(queued.delivery_state, "QUEUED");

    let attempts = service.list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");

    let task = service
        .get_task(result.task_id.clone())
        .await?
        .expect("task should still exist");
    assert_eq!(task.lifecycle_state, result.task_lifecycle_state);
    Ok(())
}

#[tokio::test]
async fn delivery_retry_schedules_next_attempt_then_degrades_when_exhausted() -> anyhow::Result<()>
{
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            external_thread_id: "subject:retry".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approved delivery retry path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let result = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "mail-retry-1".to_owned(),
            external_thread_id: "subject:retry".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            text: "please draft a retry reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    service
        .queue_channel_assistant_response(&result.session_id, "simulate:render-failure".to_owned())
        .await?;

    let first = service.tick_channel_delivery(10).await?;
    assert_eq!(first.processed_attempts, 1);
    assert_eq!(first.retry_scheduled, 1);
    assert_eq!(first.degraded, 0);

    let second = service.tick_channel_delivery(10).await?;
    assert_eq!(second.retry_scheduled, 1);

    let third = service.tick_channel_delivery(10).await?;
    assert_eq!(third.degraded, 1);

    let attempts = service.list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "DEGRADED");
    assert!(attempts[0].terminal_reason.contains("retry exhausted"));
    Ok(())
}

#[tokio::test]
async fn delivery_degraded_does_not_rewrite_task_terminal_state() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            external_thread_id: "subject:truth".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approved delivery truth path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let result = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "mail-truth-1".to_owned(),
            external_thread_id: "subject:truth".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            text: "please draft a reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    let before = service.get_task(result.task_id.clone()).await?.unwrap();

    service
        .queue_channel_assistant_response(&result.session_id, "simulate:render-failure".to_owned())
        .await?;
    service.tick_channel_delivery(10).await?;
    service.tick_channel_delivery(10).await?;
    service.tick_channel_delivery(10).await?;

    let after = service.get_task(result.task_id).await?.unwrap();
    assert_eq!(after.lifecycle_state, before.lifecycle_state);
    Ok(())
}
