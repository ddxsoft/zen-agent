use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{
    FeishuHttpFailure, FeishuHttpResponse, FeishuOutboundTransport, ScriptedFeishuHttpClient,
    SqliteRuntimeStateStore, StaticFeishuOutboundSecretResolver,
};
use zen_agent_app::{
    ActivateScheduleIntentRequest, ChannelBindingReviewRequest, ChannelIngressRequest,
    CreateFollowUpRequest, CreateScheduleIntentRequest, CreateStewardshipGoalRequest,
    CreateWatchTriggerRequest, DraftFollowUpResumeRequest, ExecuteScheduledAutomationRunsRequest,
    GrantDelegationScopeRequest,
};
use zen_agent_domain::{
    ChannelDeliveryGovernancePolicy, ChannelPromptEvidenceRecordedPayload, EgressEventId,
    FeishuCallbackEventMode, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, TaskId,
};
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, ChannelStorePort, ChannelTransportRegistryPort,
    StewardshipStorePort,
};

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

#[test]
fn channel_delivery_workflow_bodies_are_extracted_from_service() -> anyhow::Result<()> {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let service = std::fs::read_to_string(format!("{manifest_dir}/src/app/services/channel.rs"))?;
    let delivery =
        std::fs::read_to_string(format!("{manifest_dir}/src/channel/workflow/delivery.rs"))?;

    assert!(delivery.contains("pub async fn queue_channel_assistant_response"));
    assert!(delivery.contains("pub async fn queue_channel_assistant_response_for_thread"));
    assert!(delivery.contains("pub async fn queue_channel_task_completion_delivery"));
    assert!(delivery.contains("pub async fn record_channel_stream_finalized_delivery"));
    assert!(delivery.contains("pub async fn queue_channel_stream_fallback_delivery"));
    assert!(delivery.contains("pub async fn tick_channel_delivery"));
    assert!(delivery.contains("pub async fn tick_channel_transport_delivery"));
    assert!(delivery.contains("pub async fn tick_feishu_delivery"));
    assert!(delivery.contains("async fn apply_delivery_failure"));
    assert!(delivery.contains("async fn mark_feishu_degraded"));
    assert!(!delivery.contains("Channel delivery workflow will move here"));

    let tick_method = service
        .split("pub(crate) async fn tick_channel_delivery")
        .nth(1)
        .expect("service tick_channel_delivery facade")
        .split("pub(crate) async fn tick_channel_transport_delivery")
        .next()
        .expect("tick_channel_delivery section");
    assert!(tick_method.contains("delivery_workflow::tick_channel_delivery"));
    assert!(!tick_method.contains("list_due_delivery_attempts"));
    assert!(!tick_method.contains("render_outbound"));
    assert!(service.contains("pub(crate) async fn record_channel_stream_finalized_delivery"));
    assert!(service.contains("pub(crate) async fn queue_channel_stream_fallback_delivery"));

    Ok(())
}

#[tokio::test]
async fn channel_delivery_outbox_records_queued_attempt_without_changing_task_truth(
) -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .channel()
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
        .channel()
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

    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    assert_eq!(attempts[0].channel_trace_id, result.channel_trace_id);

    let task = service
        .task()
        .get_task(result.task_id.clone())
        .await?
        .expect("task should still exist");
    assert_eq!(task.lifecycle_state, result.task_lifecycle_state);
    Ok(())
}

#[tokio::test]
async fn queue_channel_assistant_response_for_thread_targets_exact_binding() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;

    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:m2-thread-a".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve first thread".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:m2-thread-b".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve second thread".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let bindings = service
        .channel()
        .list_channel_thread_bindings(Some("email.default"))
        .await?;
    let target = bindings
        .iter()
        .find(|binding| binding.external_thread_id == "subject:m2-thread-b")
        .expect("target binding");

    let queued = service
        .channel()
        .queue_channel_assistant_response_for_thread(
            &target.thread_binding_id,
            "reply for thread b".to_owned(),
        )
        .await?;

    assert_eq!(queued.delivery_state, "QUEUED");
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].thread_binding_id, target.thread_binding_id);

    let tick = service
        .channel()
        .tick_channel_transport_delivery("email.default", 10)
        .await?;
    assert_eq!(tick.sent, 1);
    Ok(())
}

#[tokio::test]
async fn task_completion_queues_channel_delivery_from_prompt_evidence() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:m2-auto-hook".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve auto hook thread".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "m2-auto-hook-msg".to_owned(),
            external_thread_id: "subject:m2-auto-hook".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "please produce a normal answer".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(accepted.task_lifecycle_state, "COMPLETED");
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    assert_eq!(attempts[0].channel_trace_id, accepted.channel_trace_id);
    Ok(())
}

#[tokio::test]
async fn task_completion_uses_thread_binding_id_not_prompt_delivery_target() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;

    let session = service.session().start_session().await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:m2-wrong-thread".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "bind first thread".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:m2-right-thread".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "bind second thread".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let right_binding = service
        .channel()
        .list_channel_thread_bindings(Some("email.default"))
        .await?
        .into_iter()
        .find(|binding| binding.external_thread_id == "subject:m2-right-thread")
        .expect("right thread binding");

    let accepted = service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "m2-right-thread-msg".to_owned(),
            external_thread_id: "subject:m2-right-thread".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "reply to the right thread".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    assert_eq!(accepted.task_lifecycle_state, "COMPLETED");
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(
        attempts[0].thread_binding_id,
        right_binding.thread_binding_id
    );

    let tick = service
        .channel()
        .tick_channel_transport_delivery("email.default", 10)
        .await?;
    assert_eq!(tick.sent, 1);
    Ok(())
}

#[tokio::test]
async fn stream_finalized_records_sent_attempt_and_task_link() -> anyhow::Result<()> {
    let fixture = build_stream_delivery_fixture("m4-stream-finalized").await?;
    let task_id = TaskId(Uuid::new_v4());
    let evidence = fixture.channel_prompt_evidence(&task_id, "m4-stream-finalized-msg");

    let first = fixture
        .service
        .channel()
        .record_channel_stream_finalized_delivery(
            task_id.clone(),
            evidence.clone(),
            "final assistant reply".to_owned(),
            "sha256:stream-finalized-payload".to_owned(),
        )
        .await?
        .expect("stream sent snapshot");
    let second = fixture
        .service
        .channel()
        .queue_channel_stream_fallback_delivery(
            task_id,
            evidence,
            "final assistant reply".to_owned(),
            "stream_finalize_failed".to_owned(),
        )
        .await?
        .expect("existing link");

    assert_eq!(first.delivery_attempt_id, second.delivery_attempt_id);
    assert_eq!(first.delivery_state, "SENT");
    assert_eq!(
        fixture
            .service
            .channel()
            .list_channel_delivery_attempts(10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn stream_fallback_queues_atomic_attempt_under_same_task_link() -> anyhow::Result<()> {
    let fixture = build_stream_delivery_fixture("m4-stream-fallback").await?;
    let task_id = TaskId(Uuid::new_v4());
    let evidence = fixture.channel_prompt_evidence(&task_id, "m4-stream-fallback-msg");

    let fallback = fixture
        .service
        .channel()
        .queue_channel_stream_fallback_delivery(
            task_id.clone(),
            evidence.clone(),
            "final assistant reply".to_owned(),
            "stream_finalize_failed".to_owned(),
        )
        .await?
        .expect("fallback queued");
    let duplicate = fixture
        .service
        .channel()
        .record_channel_stream_finalized_delivery(
            task_id,
            evidence,
            "final assistant reply".to_owned(),
            "sha256:stream-finalized-payload".to_owned(),
        )
        .await?
        .expect("existing fallback link");

    assert_eq!(fallback.delivery_attempt_id, duplicate.delivery_attempt_id);
    assert_eq!(fallback.delivery_state, "QUEUED");
    assert_eq!(
        fixture
            .service
            .channel()
            .list_channel_delivery_attempts(10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn task_completion_delivery_idempotency_covers_stream_sent() -> anyhow::Result<()> {
    let fixture = build_stream_delivery_fixture("m4-stream-sent").await?;
    let task_id = TaskId(Uuid::new_v4());
    let evidence = fixture.channel_prompt_evidence(&task_id, "m4-stream-sent-msg");

    let sent = fixture
        .service
        .channel()
        .record_channel_stream_finalized_delivery(
            task_id.clone(),
            evidence.clone(),
            "stream final".to_owned(),
            "sha256:m4-stream-sent".to_owned(),
        )
        .await?
        .expect("stream sent");
    let atomic = fixture
        .service
        .channel()
        .queue_channel_task_completion_delivery(task_id, evidence, "stream final".to_owned())
        .await?
        .expect("linked");

    assert_eq!(sent.delivery_attempt_id, atomic.delivery_attempt_id);
    assert_eq!(sent.delivery_state, "SENT");
    assert_eq!(
        fixture
            .service
            .channel()
            .list_channel_delivery_attempts(10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn delivery_retry_schedules_next_attempt_then_degrades_when_exhausted() -> anyhow::Result<()>
{
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    let session = service.session().start_session().await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "user@example.com".to_owned(),
            external_thread_id: "subject:retry".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "approved delivery retry path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .queue_channel_assistant_response(&session.session_id, "simulate:render-failure".to_owned())
        .await?;

    let first = service.channel().tick_channel_delivery(10).await?;
    assert_eq!(first.processed_attempts, 1);
    assert_eq!(first.retry_scheduled, 1);
    assert_eq!(first.degraded, 0);

    let second = service.channel().tick_channel_delivery(10).await?;
    assert_eq!(second.retry_scheduled, 1);

    let third = service.channel().tick_channel_delivery(10).await?;
    assert_eq!(third.degraded, 1);

    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "DEGRADED");
    assert!(attempts[0].terminal_reason.contains("retry exhausted"));
    Ok(())
}

#[tokio::test]
async fn delivery_degraded_does_not_rewrite_task_terminal_state() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .channel()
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
        .channel()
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
    let before = service
        .task()
        .get_task(result.task_id.clone())
        .await?
        .unwrap();

    service
        .channel()
        .queue_channel_assistant_response(&result.session_id, "simulate:render-failure".to_owned())
        .await?;
    service.channel().tick_channel_delivery(10).await?;
    service.channel().tick_channel_delivery(10).await?;
    service.channel().tick_channel_delivery(10).await?;

    let after = service.task().get_task(result.task_id).await?.unwrap();
    assert_eq!(after.lifecycle_state, before.lifecycle_state);
    Ok(())
}

#[tokio::test]
async fn delivery_worker_lease_allows_only_one_ticker_holder() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;

    let first = service
        .channel()
        .tick_channel_delivery_under_worker_lease(
            "worker-a".to_owned(),
            time::Duration::seconds(30),
            10,
            vec!["feishu.default".to_owned()],
        )
        .await?;
    assert!(first.lease_acquired);
    assert_eq!(first.contention_state, "created");

    let second = service
        .channel()
        .tick_channel_delivery_under_worker_lease(
            "worker-b".to_owned(),
            time::Duration::seconds(30),
            10,
            vec!["feishu.default".to_owned()],
        )
        .await?;
    assert!(!second.lease_acquired);
    assert_eq!(second.contention_state, "held_by_other_process");
    assert_eq!(
        second.backoff_reason.as_deref(),
        Some("lease_held_by_other_process")
    );
    assert_eq!(
        second.last_tick_result_summary,
        first.last_tick_result_summary
    );
    Ok(())
}

#[tokio::test]
async fn stale_delivery_worker_lease_can_be_reacquired() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;

    let first = service
        .channel()
        .tick_channel_delivery_under_worker_lease(
            "worker-a".to_owned(),
            time::Duration::seconds(1),
            10,
            vec![],
        )
        .await?;
    assert!(first.lease_acquired);

    std::thread::sleep(std::time::Duration::from_millis(1_100));

    let second = service
        .channel()
        .tick_channel_delivery_under_worker_lease(
            "worker-b".to_owned(),
            time::Duration::seconds(30),
            10,
            vec![],
        )
        .await?;
    assert!(second.lease_acquired);
    assert_eq!(second.contention_state, "stale_reacquired");
    assert_eq!(second.holder_summary.as_deref(), Some("holder:***er-b"));
    Ok(())
}

#[tokio::test]
async fn delivery_worker_lease_uses_feishu_transport_for_feishu_adapter() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_worker_lease_sent"}}"#,
            )),
    );
    let service = build_app_with_feishu_transport(adapter.clone()).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_worker_lease_chat",
    )
    .await?;

    let tick = service
        .channel()
        .tick_channel_delivery_under_worker_lease(
            "worker-a".to_owned(),
            time::Duration::seconds(30),
            10,
            vec!["feishu.default".to_owned()],
        )
        .await?;

    assert!(tick.lease_acquired);
    assert_eq!(adapter.http_calls().len(), 2);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "SENT");
    Ok(())
}

#[tokio::test]
async fn delivery_worker_lease_renews_while_slow_tick_is_in_flight() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(
        ScriptedFeishuHttpClient::new()
            .push_delayed_response(
                std::time::Duration::from_millis(1_200),
                FeishuHttpResponse::json(
                    200,
                    r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
                ),
            )
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_worker_lease_slow_sent"}}"#,
            )),
    );
    let service = build_app_with_feishu_transport(adapter).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_worker_lease_slow_chat",
    )
    .await?;

    let first_service = service.clone();
    let first = tokio::spawn(async move {
        first_service
            .channel()
            .tick_channel_delivery_under_worker_lease(
                "worker-a".to_owned(),
                time::Duration::seconds(1),
                10,
                vec!["feishu.default".to_owned()],
            )
            .await
    });

    tokio::time::sleep(std::time::Duration::from_millis(1_050)).await;
    let second = service
        .channel()
        .tick_channel_delivery_under_worker_lease(
            "worker-b".to_owned(),
            time::Duration::seconds(5),
            10,
            vec!["feishu.default".to_owned()],
        )
        .await?;

    let first = first.await??;
    assert!(first.lease_acquired);
    assert!(!second.lease_acquired);
    assert_eq!(second.contention_state, "held_by_other_process");
    assert_eq!(
        second.backoff_reason.as_deref(),
        Some("lease_held_by_other_process")
    );
    Ok(())
}

#[tokio::test]
async fn channel_message_trigger_ready_only_queues_completion_delivery() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .channel()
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

    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "No delivery side effect".to_owned(),
            success_criteria: "follow-up becomes ready only".to_owned(),
            stewardship_scope: "channel".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "draft later".to_owned(),
        })
        .await?;
    service
        .stewardship()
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
        .channel()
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

    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");

    let ready = service.stewardship().list_ready_follow_ups(10).await?;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].follow_up_task_id, follow_up.follow_up_task_id);
    Ok(())
}

#[tokio::test]
async fn email_transport_send_tick_uses_delivery_outbox_lifecycle() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    let session = service.session().start_session().await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "approve pilot sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let queued = service
        .channel()
        .queue_channel_assistant_response(&session.session_id, "pilot reply".to_owned())
        .await?;
    assert_eq!(queued.delivery_state, "QUEUED");

    let tick = service
        .channel()
        .tick_channel_transport_delivery("email.default", 10)
        .await?;
    assert_eq!(tick.sent, 1);
    assert_eq!(tick.degraded, 0);

    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "SENT");
    assert!(!attempts[0].adapter_payload_hash.is_empty());
    assert_eq!(
        attempts[0].provider_message_id_summary.as_deref(),
        Some("provider:***ault")
    );
    assert!(!attempts[0]
        .provider_message_id_summary
        .as_deref()
        .unwrap_or_default()
        .contains("fixture-send-email.default"));
    Ok(())
}

#[tokio::test]
async fn feishu_transport_send_tick_remains_disabled_for_m1_foundation() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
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
    let _accepted = service
        .channel()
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

    let tick = service
        .channel()
        .tick_channel_transport_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.retry_scheduled, 1);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(
        attempts[0].last_error,
        "channel.registry.outbound_requires_feishu_tick"
    );
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_does_not_create_delivery_attempt() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(ScriptedFeishuHttpClient::new().push_response(
        FeishuHttpResponse::json(200, r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#),
    ));
    let service = build_app_with_feishu_transport(adapter.clone()).await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_delivery_config("feishu.production"))
        .await?;

    let snapshot = service
        .channel()
        .run_feishu_transport_check(zen_agent_app::FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    assert_eq!(snapshot.reason_code, "channel.feishu.delivery.ready");
    assert!(service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_tick_sends_queued_text_for_enabled_channel_and_approved_thread(
) -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_fixture_sent"}}"#,
            )),
    );
    let service = build_app_with_feishu_transport(adapter.clone()).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_fixture_chat",
    )
    .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.sent, 1);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "SENT");
    assert!(attempts[0].adapter_payload_hash.starts_with("sha256:"));
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_tick_blocks_disabled_channel_without_adapter_call() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(ScriptedFeishuHttpClient::new());
    let service = build_app_with_feishu_transport(adapter.clone()).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_disabled_chat",
    )
    .await?;
    service
        .channel()
        .disable_channel_by_adapter_id("feishu.default")
        .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.degraded, 1);
    assert!(adapter.http_calls().is_empty());
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(
        attempts[0].terminal_reason,
        "channel.feishu.delivery.config_missing"
    );
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_tick_blocks_missing_config() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(ScriptedFeishuHttpClient::new());
    let service = build_app_with_feishu_transport(adapter.clone()).await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    let session = service.session().start_session().await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_missing_config".to_owned(),
            external_thread_id: "oc_missing_config".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "approve missing config fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .queue_channel_assistant_response(&session.session_id, "fixture reply".to_owned())
        .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.degraded, 1);
    assert!(adapter.http_calls().is_empty());
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(
        attempts[0].terminal_reason,
        "channel.feishu.delivery.config_missing"
    );
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_tick_blocks_network_egress_denied() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(ScriptedFeishuHttpClient::new());
    let service = build_app_with_feishu_transport(adapter.clone()).await?;
    let mut config = feishu_delivery_config("feishu.default");
    config.network_egress_policy_ref = None;
    setup_feishu_queued_delivery_with_config(&service, config, "oc_blocked").await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.degraded, 1);
    assert!(adapter.http_calls().is_empty());
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(
        attempts[0].terminal_reason,
        "channel.feishu.delivery.network_egress_denied"
    );
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_rate_limit_schedules_retry() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                429,
                r#"{"code":99991429,"msg":"too many requests"}"#,
            )),
    );
    let service = build_app_with_feishu_transport(adapter).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_rate_limited",
    )
    .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.retry_scheduled, 1);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "RETRY_SCHEDULED");
    assert_eq!(
        attempts[0].last_error,
        "channel.feishu.delivery.rate_limited"
    );
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_timeout_schedules_retry() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(
        ScriptedFeishuHttpClient::new().push_failure(FeishuHttpFailure::Timeout),
    );
    let service = build_app_with_feishu_transport(adapter).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_timeout",
    )
    .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.retry_scheduled, 1);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].last_error, "channel.feishu.delivery.timeout");
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_schema_mismatch_marks_degraded() -> anyhow::Result<()> {
    let adapter = feishu_send_adapter(
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
            ))
            .push_response(FeishuHttpResponse::json(200, r#"{"code":0,"data":{}}"#)),
    );
    let service = build_app_with_feishu_transport(adapter).await?;
    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_schema",
    )
    .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;

    assert_eq!(tick.degraded, 1);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(
        attempts[0].terminal_reason,
        "channel.feishu.delivery.schema_mismatch"
    );
    Ok(())
}

#[tokio::test]
async fn draft_resume_does_not_enqueue_channel_delivery() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "DRAFT_ONLY")
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "No delivery side effect".to_owned(),
            success_criteria: "draft exists only".to_owned(),
            stewardship_scope: "draft".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id,
            session_id: session.session_id,
            action_summary: "create draft only".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .manual_resume_follow_up(&follow_up.follow_up_task_id, "ready".to_owned())
        .await?;

    let before = service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .len();
    let draft = service
        .stewardship()
        .draft_resume_follow_up(DraftFollowUpResumeRequest {
            follow_up_task_id: follow_up.follow_up_task_id,
            operator_reason: "no delivery".to_owned(),
        })
        .await?;
    let after = service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .len();

    assert_eq!(draft.status, "DRAFT_CREATED");
    assert_eq!(before, after);
    Ok(())
}

#[tokio::test]
async fn delegated_delivery_revalidates_revoked_scope_before_adapter() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m5-delegated-revocation");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Delegated delivery revocation".to_owned(),
            success_criteria: "revocation blocks queued delivery".to_owned(),
            stewardship_scope: "channel send".to_owned(),
        })
        .await?;
    let scope = service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id,
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["CHANNEL_SEND".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec!["email.default".to_owned()],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "queue delegated delivery".to_owned(),
        })
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "delegated@example.com".to_owned(),
            external_thread_id: "subject:delegated".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "delegated delivery fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .queue_delegated_channel_response(
            &session.session_id,
            "default".to_owned(),
            scope.delegation_scope_id.clone(),
            "delegated update".to_owned(),
        )
        .await?;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .get_channel_by_adapter_id("email.default")
        .await?
        .expect("email channel");
    store
        .upsert_channel_delivery_governance_policy(
            &channel.channel_id,
            ChannelDeliveryGovernancePolicy {
                enforcement_enabled: true,
                rate_window_seconds: 60,
                rate_max_messages: 100,
                rate_max_body_bytes: 100_000,
                quota_window_seconds: 3_600,
                quota_max_messages: 1_000,
                quota_max_body_bytes: 1_000_000,
            },
            OffsetDateTime::now_utc(),
        )
        .await?;
    service
        .autonomy()
        .revoke_delegation_scope(&scope.delegation_scope_id, "revoked after queue".to_owned())
        .await?;

    let tick = service.channel().tick_channel_delivery(10).await?;
    assert_eq!(tick.failed, 1);
    assert_eq!(tick.sent, 0);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state, "FAILED");
    assert_eq!(
        attempts[0].governance_reason_code.as_deref(),
        Some("channel.delivery.delegation_denied")
    );
    Ok(())
}
#[tokio::test]
async fn scoped_auto_scheduled_send_enters_delivery_outbox_with_matching_delegation(
) -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-send");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    service
        .autonomy()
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
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.delivery_queued_count, 1);
    let attempts = service.channel().list_channel_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].state, "QUEUED");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let egress = store
        .get_egress_event(&EgressEventId(uuid::Uuid::parse_str(
            &attempts[0].egress_event_id,
        )?))
        .await?
        .expect("scheduled egress");
    assert_eq!(egress.delivery_purpose.as_str(), "scheduled");
    assert!(egress
        .delivery_reference_id
        .as_deref()
        .is_some_and(|reference| reference.starts_with("schedule_intent:")));
    let source = egress.source_evidence.expect("scheduled source evidence");
    assert_eq!(source.workspace_id, "default");
    assert_eq!(source.source_reference_id, egress.delivery_reference_id);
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
    let execution = store
        .get_scheduled_automation_execution(&runs[0].scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        attempts[0].delivery_attempt_id,
        zen_agent_domain::scheduled_action_uuid(&execution.action_identity, "delivery-attempt")
            .to_string()
    );
    let channel = store
        .get_channel_by_adapter_id("email.default")
        .await?
        .expect("email channel");
    store
        .upsert_channel_delivery_governance_policy(
            &channel.channel_id,
            ChannelDeliveryGovernancePolicy {
                enforcement_enabled: true,
                rate_window_seconds: 60,
                rate_max_messages: 100,
                rate_max_body_bytes: 100_000,
                quota_window_seconds: 3_600,
                quota_max_messages: 1_000,
                quota_max_body_bytes: 1_000_000,
            },
            OffsetDateTime::now_utc(),
        )
        .await?;
    let delivery = service.channel().tick_channel_delivery(10).await?;
    assert_eq!(delivery.sent, 1);
    assert_eq!(delivery.failed, 0);
    Ok(())
}

#[tokio::test]
async fn scoped_auto_scheduled_send_without_delegation_is_blocked() -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m6-scheduled-send-no-delegation");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.blocked_count, 1);
    assert!(service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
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
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    service
        .autonomy()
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
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.blocked_count, 1);
    assert!(service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    assert!(runs[0].blocked_reason.contains("prompt guard"));
    Ok(())
}

#[tokio::test]
async fn scheduled_channel_handoff_failure_persists_retry_without_duplicate_delivery(
) -> anyhow::Result<()> {
    let db_url = temp_sqlite_database_url("m3-scheduled-send-retry");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_app()
        .await?;
    let (goal_id, trigger_id) = create_scoped_channel_schedule(&service, &db_url).await?;
    service
        .autonomy()
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["CHANNEL_SEND".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec!["email.default".to_owned()],
            starts_at: OffsetDateTime::now_utc() - Duration::minutes(1),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "allow retry evidence".to_owned(),
        })
        .await?;
    let due = force_recurring_trigger_due(&db_url, &trigger_id).await?;
    service
        .stewardship()
        .evaluate_follow_up_triggers(due + Duration::minutes(1), 10)
        .await?;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let trigger = store
        .get_watch_trigger(&zen_agent_domain::WatchTriggerId(uuid::Uuid::parse_str(
            &trigger_id,
        )?))
        .await?
        .expect("trigger");
    let mut follow_up = store
        .get_follow_up(&trigger.follow_up_task_id)
        .await?
        .expect("follow-up");
    follow_up.session_id = zen_agent_domain::SessionId(uuid::Uuid::new_v4());
    store.upsert_follow_up(follow_up).await?;
    let tick = service
        .stewardship()
        .execute_scheduled_automation_runs(ExecuteScheduledAutomationRunsRequest {
            workspace_id: "default".to_owned(),
            now: due + Duration::minutes(2),
            limit: 10,
        })
        .await?;

    assert_eq!(tick.retry_scheduled_count, 1);
    assert_eq!(tick.delivery_queued_count, 0);
    assert!(service
        .channel()
        .list_channel_delivery_attempts(10)
        .await?
        .is_empty());
    let runs = store
        .list_scheduled_automation_runs_for_goal(
            &zen_agent_domain::StewardshipGoalId(uuid::Uuid::parse_str(&goal_id)?),
            10,
        )
        .await?;
    let execution = store
        .get_scheduled_automation_execution(&runs[0].scheduled_automation_run_id)
        .await?
        .expect("execution");
    assert_eq!(
        execution.execution_state,
        zen_agent_domain::SchedulerExecutionState::RetryScheduled
    );
    assert_eq!(execution.attempt_count, 1);
    assert!(execution.next_attempt_at.is_some());
    Ok(())
}
async fn create_scoped_channel_schedule(
    service: &zen_agent_app::ZenAgentApp,
    db_url: &str,
) -> anyhow::Result<(String, String)> {
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    service
        .autonomy()
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Scheduled channel send".to_owned(),
            success_criteria: "send is queued only".to_owned(),
            stewardship_scope: "scheduled channel".to_owned(),
        })
        .await?;
    let intent = service
        .stewardship()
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
        .stewardship()
        .approve_schedule_intent(&intent.schedule_intent_id, "operator approved".to_owned())
        .await?
        .expect("approved");
    let activated = service
        .stewardship()
        .activate_schedule_intent(ActivateScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            operator_note: "activate recurring trigger".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .get_follow_up(&activated.follow_up_task_id)
        .await?
        .expect("follow-up");
    service
        .channel()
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

struct StreamDeliveryFixture {
    service: zen_agent_app::ZenAgentApp,
    external_thread_id: String,
    thread_binding_id: String,
}

impl StreamDeliveryFixture {
    fn channel_prompt_evidence(
        &self,
        task_id: &TaskId,
        external_message_id: &str,
    ) -> ChannelPromptEvidenceRecordedPayload {
        ChannelPromptEvidenceRecordedPayload {
            task_id: task_id.0.to_string(),
            channel_trace_id: None,
            adapter_id: "email.default".to_owned(),
            channel_kind: "EMAIL".to_owned(),
            risk_class: "ASYNC_PERSONAL".to_owned(),
            external_message_id: external_message_id.to_owned(),
            external_thread_id: self.external_thread_id.clone(),
            external_user_id: "pilot@example.com".to_owned(),
            identity_binding_id: None,
            thread_binding_id: Some(self.thread_binding_id.clone()),
            binding_state: "ACTIVE".to_owned(),
            attachment_skipped_reason: None,
            ingress_diagnostic_id: None,
            source_ingress_event_id: None,
            delivery_target: Some("email.default:email:wrong-thread".to_owned()),
        }
    }
}

async fn build_stream_delivery_fixture(name: &str) -> anyhow::Result<StreamDeliveryFixture> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    let external_thread_id = format!("subject:{name}");
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: external_thread_id.clone(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve stream delivery fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let thread_binding_id = service
        .channel()
        .list_channel_thread_bindings(Some("email.default"))
        .await?
        .into_iter()
        .find(|binding| binding.external_thread_id == external_thread_id)
        .expect("fixture thread binding")
        .thread_binding_id;

    Ok(StreamDeliveryFixture {
        service,
        external_thread_id,
        thread_binding_id,
    })
}

#[tokio::test]
async fn registry_resolves_email_fixture_transport() -> anyhow::Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;

    let snapshot = service
        .channel()
        .poll_channel_transport("email.default", None, 20)
        .await?;
    assert_eq!(snapshot.adapter_id, "email.default");
    assert_eq!(snapshot.polled_messages, 1);
    assert_eq!(snapshot.next_cursor.as_deref(), Some("fixture-mail-2"));

    let support = include_str!("../src/channel/workflow/transport_support.rs");
    assert!(!support.contains("EmailChannelAdapter::new"));
    assert!(!support.contains("FeishuChannelAdapter::new"));
    Ok(())
}

#[tokio::test]
async fn registry_resolves_feishu_delivery_transport() -> anyhow::Result<()> {
    let http = zen_agent_adapters::ScriptedFeishuHttpClient::new()
        .push_response(zen_agent_adapters::FeishuHttpResponse::json(
            200,
            r#"{"code":0,"tenant_access_token":"t-fixture-token"}"#,
        ))
        .push_response(zen_agent_adapters::FeishuHttpResponse::json(
            200,
            r#"{"code":0,"data":{"message_id":"om_registry_sent"}}"#,
        ));
    let feishu_transport = zen_agent_adapters::FeishuOutboundTransport::new(
        zen_agent_adapters::StaticFeishuOutboundSecretResolver::new()
            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
        http,
    );
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_outbound_for_test(std::sync::Arc::new(feishu_transport.clone()));
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_channel_transport_registry(std::sync::Arc::new(registry))
        .build_app()
        .await?;

    setup_feishu_queued_delivery_with_config(
        &service,
        feishu_delivery_config("feishu.default"),
        "oc_registry_delivery",
    )
    .await?;

    let tick = service
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;
    assert_eq!(tick.sent, 1);
    assert_eq!(feishu_transport.http_calls().len(), 2);
    Ok(())
}

#[tokio::test]
async fn registry_resolves_real_feishu_text_draft_adapter_when_enabled() -> anyhow::Result<()> {
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default();
    let capability = registry.stream_capability("feishu.default").await?;
    assert!(capability.supported);
    assert_eq!(capability.reason_code, "channel.stream.supported");
    Ok(())
}

#[tokio::test]
async fn stream_unsupported_adapter_uses_atomic_outbox() -> anyhow::Result<()> {
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default();
    let capability = registry.stream_capability("email.default").await?;
    assert!(!capability.supported);
    assert_eq!(capability.reason_code, "channel.stream.unsupported_adapter");
    assert!(registry
        .resolve_stream_transport("email.default")
        .await?
        .is_none());
    Ok(())
}

fn feishu_delivery_config(adapter_id: &str) -> FeishuChannelConfig {
    let now = OffsetDateTime::now_utc();
    FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:default".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential.channel.feishu.app_secret".to_owned(),
        verification_token_ref: "credential.channel.feishu.verification_token".to_owned(),
        encrypt_key_ref: Some("credential.channel.feishu.encrypt_key".to_owned()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust.channel.feishu.egress".to_owned()),
        trust_policy_ref: Some("trust.channel.feishu.source".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

async fn setup_feishu_queued_delivery_with_config(
    service: &zen_agent_app::ZenAgentApp,
    config: FeishuChannelConfig,
    external_thread_id: &str,
) -> anyhow::Result<
    FeishuOutboundTransport<StaticFeishuOutboundSecretResolver, ScriptedFeishuHttpClient>,
> {
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
        .upsert_feishu_channel_config(config)
        .await?;
    let session = service.session().start_session().await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_fixture_sender".to_owned(),
            external_thread_id: external_thread_id.to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "approve feishu delivery path".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .queue_channel_assistant_response(&session.session_id, "fixture reply".to_owned())
        .await?;
    Ok(feishu_send_adapter(ScriptedFeishuHttpClient::new()))
}

fn feishu_send_adapter(
    http: ScriptedFeishuHttpClient,
) -> FeishuOutboundTransport<StaticFeishuOutboundSecretResolver, ScriptedFeishuHttpClient> {
    FeishuOutboundTransport::new(
        StaticFeishuOutboundSecretResolver::new()
            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
        http,
    )
}

async fn build_app_with_feishu_transport(
    transport: FeishuOutboundTransport<
        StaticFeishuOutboundSecretResolver,
        ScriptedFeishuHttpClient,
    >,
) -> anyhow::Result<zen_agent_app::ZenAgentApp> {
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_outbound_for_test(std::sync::Arc::new(transport));
    zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_channel_transport_registry(std::sync::Arc::new(registry))
        .build_app()
        .await
}
