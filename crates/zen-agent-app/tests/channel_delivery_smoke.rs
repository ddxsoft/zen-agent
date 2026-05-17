use zen_agent_app::{
    build_sqlite_backed_app_service, ChannelBindingReviewRequest, ChannelIngressRequest,
    CreateFollowUpRequest, CreateStewardshipGoalRequest, CreateWatchTriggerRequest,
    DraftFollowUpResumeRequest,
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

#[tokio::test]
async fn channel_message_trigger_ready_does_not_enqueue_or_tick_delivery() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "ready@example.com".to_owned(),
            external_thread_id: "subject:ready-only".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approved ready-only path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "No delivery side effect".to_owned(),
            success_criteria: "follow-up becomes ready only".to_owned(),
            stewardship_scope: "channel".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "draft later".to_owned(),
        })
        .await?;
    service
        .create_watch_trigger(CreateWatchTriggerRequest {
            goal_id: goal.goal_id,
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            kind: "CHANNEL_MESSAGE".to_owned(),
            due_at: None,
            channel_adapter_id: Some("email.default".to_owned()),
            external_thread_id: Some("subject:ready-only".to_owned()),
            task_id: None,
        })
        .await?;

    service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "mail-ready-1".to_owned(),
            external_thread_id: "subject:ready-only".to_owned(),
            external_user_id: "ready@example.com".to_owned(),
            text: "mark ready only".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert!(service.list_channel_delivery_attempts(10).await?.is_empty());
    let tick = service.tick_channel_delivery(10).await?;
    assert_eq!(tick.processed_attempts, 0);
    assert_eq!(tick.retry_scheduled, 0);
    assert_eq!(tick.degraded, 0);

    let ready = service.list_ready_follow_ups(10).await?;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].follow_up_task_id, follow_up.follow_up_task_id);
    Ok(())
}

#[tokio::test]
async fn email_transport_send_tick_uses_delivery_outbox_lifecycle() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve pilot sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let accepted = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "send-pilot-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "please reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let queued = service
        .queue_channel_assistant_response(&accepted.session_id, "pilot reply".to_owned())
        .await?;
    assert_eq!(queued.delivery_state, "QUEUED");

    let tick = service
        .tick_channel_transport_delivery("email.default", 10)
        .await?;
    assert_eq!(tick.sent, 1);
    assert_eq!(tick.degraded, 0);

    let attempts = service.list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "SENT");
    assert!(!attempts[0].adapter_payload_hash.is_empty());
    Ok(())
}

#[tokio::test]
async fn draft_resume_does_not_enqueue_channel_delivery() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service
        .set_workspace_autonomy_level("default", "DRAFT_ONLY")
        .await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "No delivery side effect".to_owned(),
            success_criteria: "draft exists only".to_owned(),
            stewardship_scope: "draft".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id,
            session_id: session.session_id,
            action_summary: "create draft only".to_owned(),
        })
        .await?;
    service
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;

    let before = service.list_channel_delivery_attempts(10).await?.len();
    let draft = service
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id,
            operator_reason: "no delivery".to_owned(),
        })
        .await?;
    let after = service.list_channel_delivery_attempts(10).await?.len();

    assert_eq!(draft.status, "DRAFT_CREATED");
    assert_eq!(before, after);
    Ok(())
}
