use time::{Duration, OffsetDateTime};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    build_sqlite_backed_app_service, build_sqlite_backed_app_service_with_database_url,
    ActivateScheduleIntentRequest, ChannelBindingReviewRequest, ChannelIngressRequest,
    CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
    CreateWatchTriggerRequest, DraftFollowUpResumeRequest, ExecuteScheduledAutomationRunsRequest,
    GrantDelegationScopeRequest,
};
use zen_agent_ports::StewardshipStorePort;

#[test]
fn feishu_callback_m2_does_not_enable_transport_send() {
    let callback_adapter = include_str!("../../zen-agent-adapters/src/channels/feishu_callback.rs");
    assert!(!callback_adapter.contains("/open-apis/im/v1/messages"));
    assert!(!callback_adapter.contains("send_message"));
}

#[test]
fn feishu_callback_m2_does_not_exchange_tenant_access_token() {
    let callback_adapter = include_str!("../../zen-agent-adapters/src/channels/feishu_callback.rs");
    let service_http = include_str!("../../../bins/zen-agent-service/src/http.rs");
    assert!(!callback_adapter.contains("tenant_access_token"));
    assert!(!service_http.contains("tenant_access_token"));
}

#[test]
fn feishu_callback_m2_does_not_enqueue_delivery_attempt() {
    let workflow = include_str!("../src/channel/workflow/feishu_callback.rs");
    assert!(!workflow.contains("enqueue_delivery_attempt"));
    assert!(!workflow.contains("create_delivery_attempt"));
}

#[test]
fn feishu_callback_m2_does_not_mutate_scheduler_state() {
    let workflow = include_str!("../src/channel/workflow/feishu_callback.rs");
    assert!(!workflow.contains("upsert_watch_trigger"));
    assert!(!workflow.contains("upsert_schedule"));
    assert!(!workflow.contains("execute_scheduled"));
}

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
async fn feishu_transport_send_tick_remains_disabled_for_m1_foundation() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "feishu-user-1".to_owned(),
            external_thread_id: "thread-m1-boundary".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve fixture user".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let accepted = service
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "feishu-m1-boundary-msg".to_owned(),
            external_thread_id: "thread-m1-boundary".to_owned(),
            external_user_id: "feishu-user-1".to_owned(),
            text: "please reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    service
        .queue_channel_assistant_response(&accepted.session_id, "fixture reply".to_owned())
        .await?;

    let err = service
        .tick_channel_transport_delivery("feishu.default", 10)
        .await
        .expect_err("Feishu production transport must stay disabled in M1");

    assert!(err
        .to_string()
        .contains("transport pilot not enabled for channel: feishu.default"));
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

#[tokio::test]
async fn scoped_auto_scheduled_send_enters_delivery_outbox_with_matching_delegation(
) -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-send");
    let service = build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    service
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["CHANNEL_SEND".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec!["email.default".to_owned()],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow scheduled send".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.delivery_queued_count, 1);
    let attempts = service.list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert_eq!(runs[0].state.as_str(), "DELIVERY_QUEUED");
    assert_eq!(
        runs[0].delivery_attempt_id.as_deref(),
        Some(attempts[0].delivery_attempt_id.as_str())
    );
    Ok(())
}

#[tokio::test]
async fn scoped_auto_scheduled_send_without_delegation_is_blocked() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-send-no-delegation");
    let service = build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.blocked_count, 1);
    assert!(service.list_channel_delivery_attempts(10).await?.is_empty());
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert_eq!(runs[0].state.as_str(), "BLOCKED");
    assert!(runs[0].blocked_reason.contains("delegation"));
    Ok(())
}

#[tokio::test]
async fn prompt_guard_review_blocks_scoped_auto_scheduled_send() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-send-guard");
    let service = build_sqlite_backed_app_service_with_database_url(&db_url).await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    service
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["CHANNEL_SEND".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec!["email.default".to_owned()],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow scheduled send".to_owned(),
        })
        .await?;
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            &trigger_id,
        )?))
        .await?
        .expect("trigger");
    let mut intent = store
        .get_schedule_intent(&trigger.origin_schedule_intent_id.expect("intent"))
        .await?
        .expect("intent");
    intent.prompt_guard_verdict = "REVIEW".to_owned();
    store.upsert_schedule_intent(intent).await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.blocked_count, 1);
    assert!(service.list_channel_delivery_attempts(10).await?.is_empty());
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert!(runs[0].blocked_reason.contains("prompt guard"));
    Ok(())
}

async fn create_scoped_channel_schedule(
    service: &zen_agent_app::SqliteSessionRuntimeAppService,
    db_url: &str,
) -> anyhow::Result<(String, String)> {
    service.ensure_builtin_channel_seeds().await?;
    service
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Scheduled channel send".to_owned(),
            success_criteria: "send is queued only".to_owned(),
            stewardship_scope: "scheduled channel".to_owned(),
        })
        .await?;
    let intent = service
        .create_schedule_intent(CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC scheduled channel update".to_owned(),
            target_channel_id: Some("email.default".to_owned()),
            allowed_tools: vec![],
            required_autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        })
        .await?;
    service
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring trigger".to_owned(),
        })
        .await?;
    let follow_up = service
        .get_follow_up(&activated.follow_up_task_id)
        .await?
        .expect("follow-up");
    service
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "scheduled@example.com".to_owned(),
            external_thread_id: "subject:scheduled".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(follow_up.session_id),
            reason: "approve scheduled delivery path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let store = SqliteRuntimeStateStore::connect(db_url).await?;
    let mut trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            &activated.watch_trigger_id,
        )?))
        .await?
        .expect("trigger");
    trigger.channel_adapter_id = "email.default".to_owned();
    trigger.external_thread_id = "subject:scheduled".to_owned();
    store.upsert_watch_trigger(trigger).await?;
    Ok((goal.goal_id, activated.watch_trigger_id))
}

async fn force_recurring_trigger_due(
    db_url: &str,
    trigger_id: &str,
) -> anyhow::Result<OffsetDateTime> {
    let store = SqliteRuntimeStateStore::connect(db_url).await?;
    let mut trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            trigger_id,
        )?))
        .await?
        .expect("trigger");
    let due = OffsetDateTime::now_utc() - Duration::minutes(5);
    trigger.due_at = Some(due);
    trigger.next_due_at = Some(due);
    store.upsert_watch_trigger(trigger).await?;
    Ok(due)
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
