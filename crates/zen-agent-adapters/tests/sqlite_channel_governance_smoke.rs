use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    Channel, ChannelCapability, ChannelDeliveryGovernancePolicy, ChannelId, ChannelKind,
    ChannelRiskClass, ChannelThreadBinding, DeliveryAttempt, DeliveryAttemptId, EgressEvent,
    SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    ChannelDeliveryAdmissionRequest, ChannelDeliveryGovernanceStatePort, ChannelStorePort,
    SessionStorePort,
};

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn enabled_policy() -> ChannelDeliveryGovernancePolicy {
    ChannelDeliveryGovernancePolicy {
        enforcement_enabled: true,
        rate_window_seconds: 60,
        rate_max_messages: 4,
        rate_max_body_bytes: 100,
        quota_window_seconds: 3_600,
        quota_max_messages: 8,
        quota_max_body_bytes: 1_000,
    }
}

async fn create_channel(store: &SqliteRuntimeStateStore, now: OffsetDateTime) -> Result<Channel> {
    store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            "feishu.governance",
            ChannelRiskClass::TeamCollaboration,
            vec![ChannelCapability::OutboundText],
            now,
        ))
        .await
}

async fn create_attempt(
    store: &SqliteRuntimeStateStore,
    channel: &Channel,
    suffix: &str,
    now: OffsetDateTime,
) -> Result<DeliveryAttemptId> {
    let session = store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "default".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let thread = store
        .upsert_thread_binding(ChannelThreadBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            format!("thread-{suffix}"),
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
            "governed body",
            now,
        ))
        .await?;
    Ok(store
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id,
            now,
        ))
        .await?
        .delivery_attempt_id)
}

fn admission(
    attempt: DeliveryAttemptId,
    channel: &Channel,
    body_bytes: u64,
    now: OffsetDateTime,
    policy: ChannelDeliveryGovernancePolicy,
) -> ChannelDeliveryAdmissionRequest {
    ChannelDeliveryAdmissionRequest {
        delivery_attempt_id: attempt,
        workspace_id: "default".to_owned(),
        channel_id: channel.channel_id.clone(),
        body_bytes,
        now,
        policy,
    }
}

#[tokio::test]
async fn governance_admission_round_trips_replays_expands_and_recovers() -> Result<()> {
    let db_url = temp_sqlite_database_url("governance-admission");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_channel(&store, now).await?;
    assert_eq!(
        store
            .get_channel_delivery_governance_policy(&channel.channel_id)
            .await?
            .unwrap_or_default(),
        ChannelDeliveryGovernancePolicy::default()
    );
    let policy = store
        .upsert_channel_delivery_governance_policy(&channel.channel_id, enabled_policy(), now)
        .await?;
    assert_eq!(
        store
            .get_channel_delivery_governance_policy(&channel.channel_id)
            .await?,
        Some(policy.clone())
    );

    let attempt = create_attempt(&store, &channel, "expand", now).await?;
    let first = store
        .admit_or_expand_channel_delivery(admission(
            attempt.clone(),
            &channel,
            40,
            now,
            policy.clone(),
        ))
        .await?;
    assert!(first.rate.allowed && first.quota.allowed && !first.replayed);
    assert_eq!(
        (first.charged_message_count, first.charged_body_bytes),
        (1, 40)
    );

    let replay = store
        .admit_or_expand_channel_delivery(admission(
            attempt.clone(),
            &channel,
            40,
            now,
            policy.clone(),
        ))
        .await?;
    assert!(replay.replayed);

    let expanded = store
        .admit_or_expand_channel_delivery(admission(
            attempt.clone(),
            &channel,
            80,
            now,
            policy.clone(),
        ))
        .await?;
    assert!(expanded.rate.allowed && expanded.quota.allowed && !expanded.replayed);
    assert_eq!(expanded.charged_body_bytes, 80);

    let rejected = store
        .admit_or_expand_channel_delivery(admission(
            attempt.clone(),
            &channel,
            101,
            now,
            policy.clone(),
        ))
        .await?;
    assert!(!rejected.rate.allowed);
    assert_eq!(rejected.charged_body_bytes, 80);
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let persisted_bytes: i64 = sqlx::query_scalar(
        "SELECT body_bytes FROM channel_delivery_quota_charges WHERE delivery_attempt_id = ?1",
    )
    .bind(attempt.0.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(persisted_bytes, 80);

    let next_attempt = create_attempt(&store, &channel, "next-window", now).await?;
    let recovered = store
        .admit_or_expand_channel_delivery(admission(
            next_attempt,
            &channel,
            20,
            now + Duration::seconds(60),
            policy,
        ))
        .await?;
    assert!(recovered.rate.allowed && recovered.quota.allowed);
    Ok(())
}

#[tokio::test]
async fn governance_admission_quota_recovers_in_the_next_window() -> Result<()> {
    let db_url = temp_sqlite_database_url("governance-quota-window");
    let now = OffsetDateTime::from_unix_timestamp(1_800_000_010)?;
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_channel(&store, now).await?;
    let policy = ChannelDeliveryGovernancePolicy {
        rate_window_seconds: 1,
        rate_max_messages: 1,
        quota_window_seconds: 60,
        quota_max_messages: 1,
        ..enabled_policy()
    };
    let first = create_attempt(&store, &channel, "quota-first", now).await?;
    let blocked = create_attempt(&store, &channel, "quota-blocked", now).await?;
    let recovered = create_attempt(&store, &channel, "quota-recovered", now).await?;
    assert!(
        store
            .admit_or_expand_channel_delivery(admission(first, &channel, 10, now, policy.clone()))
            .await?
            .quota
            .allowed
    );
    let blocked = store
        .admit_or_expand_channel_delivery(admission(
            blocked,
            &channel,
            10,
            now + Duration::seconds(1),
            policy.clone(),
        ))
        .await?;
    assert!(
        blocked.rate.allowed && !blocked.quota.allowed,
        "{blocked:?}"
    );
    let recovered = store
        .admit_or_expand_channel_delivery(admission(
            recovered,
            &channel,
            10,
            now + Duration::seconds(60),
            policy,
        ))
        .await?;
    assert!(recovered.rate.allowed && recovered.quota.allowed);
    Ok(())
}

#[tokio::test]
async fn governance_admission_concurrency_never_exceeds_limits() -> Result<()> {
    let db_url = temp_sqlite_database_url("governance-concurrency");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_channel(&store, now).await?;
    let policy = ChannelDeliveryGovernancePolicy {
        quota_max_messages: 4,
        ..enabled_policy()
    };
    let mut attempts = Vec::new();
    for index in 0..16 {
        attempts.push(create_attempt(&store, &channel, &index.to_string(), now).await?);
    }
    let handles = attempts.into_iter().map(|attempt| {
        let store = store.clone();
        let channel = channel.clone();
        let policy = policy.clone();
        tokio::spawn(async move {
            store
                .admit_or_expand_channel_delivery(admission(attempt, &channel, 10, now, policy))
                .await
        })
    });
    let mut allowed = 0;
    for handle in handles {
        let outcome = handle.await??;
        if outcome.rate.allowed && outcome.quota.allowed {
            allowed += 1;
        }
    }
    assert_eq!(allowed, 4);
    let usage = store
        .get_channel_delivery_quota_usage(
            "default",
            &channel.channel_id,
            now - Duration::seconds(1),
            now + Duration::hours(1),
        )
        .await?;
    assert_eq!(usage.message_count, 4);
    assert_eq!(usage.body_bytes, 40);
    Ok(())
}

#[tokio::test]
async fn governance_admission_rolls_back_rate_when_quota_write_fails() -> Result<()> {
    let db_url = temp_sqlite_database_url("governance-rollback");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_channel(&store, now).await?;
    let attempt = create_attempt(&store, &channel, "rollback", now).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "CREATE TRIGGER fail_governance_charge BEFORE INSERT ON channel_delivery_quota_charges BEGIN SELECT RAISE(FAIL, 'injected quota failure'); END",
    )
    .execute(&pool)
    .await?;
    assert!(store
        .admit_or_expand_channel_delivery(admission(attempt, &channel, 10, now, enabled_policy(),))
        .await
        .is_err());
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_delivery_rate_windows")
        .fetch_one(&pool)
        .await?;
    assert_eq!(count, 0);
    Ok(())
}
