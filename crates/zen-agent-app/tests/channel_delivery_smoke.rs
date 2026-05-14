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
