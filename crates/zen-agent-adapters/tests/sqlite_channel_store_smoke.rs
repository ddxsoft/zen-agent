use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelCapability, ChannelId,
    ChannelIdentityBinding, ChannelIdentityBindingState, ChannelIngressDiagnostic,
    ChannelIngressDiagnosticId, ChannelKind, ChannelRiskClass, ChannelState, ChannelThreadBinding,
    DeliveryAttempt, DeliveryAttemptState, EgressEvent, IngressEvent, SessionId,
    SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{ChannelStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_channel_store_persists_channel_bindings_events_and_delivery_across_reopen(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-store");
    let now = OffsetDateTime::now_utc();

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = first
        .create_session(SessionRecord {
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let channel = first
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.default",
            ChannelRiskClass::TeamCollaboration,
            vec![
                ChannelCapability::InboundText,
                ChannelCapability::OutboundText,
            ],
            now,
        ))
        .await?;
    let enabled = first
        .set_channel_enabled(&channel.channel_id, true)
        .await?
        .expect("channel should exist");
    assert_eq!(enabled.state, ChannelState::Enabled);

    let identity = first
        .upsert_identity_binding(ChannelIdentityBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "feishu-user-1",
            "default",
            now,
        ))
        .await?;
    assert_eq!(identity.external_user_id, "feishu-user-1");

    let thread = first
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "thread-1",
            session.session_id.clone(),
            "default",
            now,
        ))
        .await?;

    let ingress = first
        .record_ingress_event(IngressEvent::received_text(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "msg-1",
            "thread-1",
            "feishu-user-1",
            "hello",
            now,
        ))
        .await?;
    assert_eq!(ingress.external_message_id, "msg-1");

    let egress = first
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            thread.thread_binding_id.clone(),
            "reply",
            now,
        ))
        .await?;
    first
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id.clone(),
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .is_some());
    assert!(reopened
        .get_identity_binding(&channel.channel_id, "feishu-user-1")
        .await?
        .is_some());
    assert_eq!(
        reopened
            .get_thread_binding(&channel.channel_id, "thread-1")
            .await?
            .expect("thread binding")
            .session_id,
        session.session_id
    );
    assert!(reopened
        .get_ingress_event_by_external_message_id(&channel.channel_id, "msg-1")
        .await?
        .is_some());
    assert_eq!(
        reopened.list_delivery_attempts(10).await?[0].state,
        DeliveryAttemptState::Queued
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn sqlite_channel_store_persists_binding_decisions_and_ingress_diagnostics() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-review-store");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.review",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::InboundText],
            now,
        ))
        .await?;

    let identity = store
        .upsert_identity_binding(ChannelIdentityBinding::unbound(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "user-review",
            "default",
            now,
        ))
        .await?;
    assert_eq!(identity.state, ChannelIdentityBindingState::Unbound);

    let decision = store
        .record_binding_decision(ChannelBindingDecision::approved(
            ChannelBindingDecisionId(Uuid::new_v4()),
            channel.channel_id.clone(),
            "user-review",
            "thread-review",
            Some(identity.identity_binding_id.clone()),
            None,
            "operator approved known teammate",
            "operator:test",
            now,
        ))
        .await?;

    let diagnostic = store
        .record_ingress_diagnostic(
            ChannelIngressDiagnostic::new(
                ChannelIngressDiagnosticId(Uuid::new_v4()),
                channel.channel_id.clone(),
                "msg-review",
                "thread-review",
                "user-review",
                "cursor-review",
                "hash-review",
                now,
                now,
            )
            .with_binding_decision_id(decision.binding_decision_id.clone())
            .with_attachment_skipped_reason("unsupported attachment: application/octet-stream"),
        )
        .await?;

    assert_eq!(diagnostic.payload_hash, "hash-review");
    assert!(store
        .get_latest_ingress_diagnostic(&channel.channel_id, "msg-review")
        .await?
        .is_some());
    assert_eq!(
        store
            .list_binding_decisions(Some(&channel.channel_id), 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        store
            .list_ingress_diagnostics(Some(&channel.channel_id), 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_channel_store_persists_delivery_retry_diagnostics() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-delivery-retry-store");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    let session = store
        .create_session(SessionRecord {
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let channel = store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Email,
            "email.retry",
            ChannelRiskClass::AsyncPersonal,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await?;
    let thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            "subject:retry",
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let egress = store
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            thread.thread_binding_id,
            "simulate:render-failure",
            now,
        ))
        .await?;
    let attempt = store
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id.clone(),
            now,
        ))
        .await?;

    let retry = attempt.retry_scheduled(
        "render failed: simulated adapter failure",
        now - time::Duration::seconds(1),
        now,
    );
    store.update_delivery_attempt(retry).await?;

    let due = store
        .list_due_delivery_attempts(now + time::Duration::seconds(1), 10)
        .await?;
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].state, DeliveryAttemptState::RetryScheduled);
    assert_eq!(due[0].retry_count, 1);
    assert!(due[0]
        .last_error
        .as_deref()
        .unwrap()
        .contains("render failed"));
    assert!(store
        .get_egress_event(&egress.egress_event_id)
        .await?
        .is_some());
    Ok(())
}
