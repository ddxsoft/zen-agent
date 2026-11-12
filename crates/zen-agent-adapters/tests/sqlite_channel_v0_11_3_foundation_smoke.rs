use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::Row;
use std::str::FromStr;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelCapability, ChannelDeliveryPurpose, ChannelDeliveryQuotaChargeId,
    ChannelDeliveryRateWindow, ChannelId, ChannelIdentityBinding, ChannelIdentityBindingId,
    ChannelIdentityBindingState, ChannelIngressDiagnostic, ChannelIngressDiagnosticId, ChannelKind,
    ChannelPairingChallenge, ChannelPairingChallengeId, ChannelPairingPolicy, ChannelPairingState,
    ChannelRiskClass, ChannelThreadBinding, ChannelThreadBindingId, ChannelThreadBindingState,
    ChannelTraceId, ChannelTraceRecord, DeliveryAttempt, DeliveryAttemptId, DeliveryAttemptState,
    EgressEvent, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
    SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, ChannelPairingAttemptOutcome, ChannelPairingAttemptRequest,
    ChannelPairingCompletionOutcome, ChannelPairingCompletionRequest,
    ChannelPairingDeliveryEnqueueRequest, ChannelPairingStorePort, ChannelStorePort,
    ChannelTraceQuery, ChannelTraceStorePort, RecordChannelDeliveryQuotaChargeRequest,
    RuntimeEventStorePort, SessionStorePort,
};

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

async fn column_exists(pool: &sqlx::SqlitePool, table: &str, column: &str) -> Result<bool> {
    let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
        .fetch_all(pool)
        .await?;
    Ok(rows
        .iter()
        .any(|row| row.get::<String, _>("name") == column))
}

#[tokio::test]
async fn schema_adds_v0_11_3_foundation_without_sensitive_columns() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-schema");
    let _store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let pool = sqlx::SqlitePool::connect(&db_url).await?;

    let expected_tables = [
        "channel_traces",
        "channel_pairing_challenges",
        "channel_delivery_rate_windows",
        "channel_delivery_quota_charges",
    ];
    for table in expected_tables {
        let row = sqlx::query("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .bind(table)
            .fetch_optional(&pool)
            .await?;
        let sql = row
            .as_ref()
            .map(|row| row.get::<String, _>("sql"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(!sql.is_empty(), "missing table {table}");
        for forbidden in [
            "raw_code",
            "pairing_code",
            "prompt",
            "assistant_response",
            "provider_payload",
            "token",
            "secret",
        ] {
            assert!(
                !sql.contains(forbidden),
                "table {table} contains forbidden column token {forbidden}: {sql}"
            );
        }
    }

    for (table, column) in [
        ("channel_ingress_events", "channel_trace_id"),
        ("channel_egress_events", "channel_trace_id"),
        ("channel_egress_events", "delivery_purpose"),
        ("channel_egress_events", "delivery_reference_id"),
        ("channel_binding_decisions", "channel_trace_id"),
        ("channel_ingress_diagnostics", "channel_trace_id"),
        ("channel_ingress_diagnostics", "command_kind"),
        ("channel_ingress_diagnostics", "command_outcome"),
        ("channels", "im_controls_enabled"),
        ("channel_delivery_attempts", "channel_trace_id"),
        ("channel_delivery_attempts", "provider_message_id_summary"),
        ("channel_delivery_attempts", "governance_decision"),
        ("channel_delivery_attempts", "governance_reason_code"),
        ("channel_delivery_attempts", "next_eligible_at"),
    ] {
        assert!(
            column_exists(&pool, table, column).await?,
            "missing column {table}.{column}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn legacy_channel_schema_migrates_im_controls_additively_and_preserves_rows() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-legacy");
    let options = SqliteConnectOptions::from_str(&db_url)?.create_if_missing(true);
    let seed_pool = SqlitePoolOptions::new().connect_with(options).await?;
    let statements = [
        "CREATE TABLE channels (channel_id TEXT PRIMARY KEY, kind TEXT NOT NULL, adapter_id TEXT NOT NULL UNIQUE, state TEXT NOT NULL, risk_class TEXT NOT NULL, capabilities_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "CREATE TABLE channel_ingress_events (ingress_event_id TEXT PRIMARY KEY, channel_id TEXT NOT NULL, kind TEXT NOT NULL, external_message_id TEXT NOT NULL, external_thread_id TEXT NOT NULL, external_user_id TEXT NOT NULL, text TEXT NOT NULL, attachments_json TEXT NOT NULL, created_at TEXT NOT NULL, UNIQUE(channel_id, external_message_id))",
        "CREATE TABLE channel_egress_events (egress_event_id TEXT PRIMARY KEY, channel_id TEXT NOT NULL, thread_binding_id TEXT NOT NULL, kind TEXT NOT NULL, body_text TEXT NOT NULL, created_at TEXT NOT NULL)",
        "CREATE TABLE channel_delivery_attempts (delivery_attempt_id TEXT PRIMARY KEY, egress_event_id TEXT NOT NULL, state TEXT NOT NULL, details TEXT NOT NULL, retry_count INTEGER NOT NULL DEFAULT 0, max_attempts INTEGER NOT NULL DEFAULT 3, next_attempt_at TEXT, last_error TEXT, terminal_reason TEXT, adapter_payload_hash TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)",
        "INSERT INTO channels VALUES ('00000000-0000-0000-0000-000000000001', 'FEISHU', 'feishu.legacy', 'ENABLED', 'TEAM_COLLABORATION', '[\"INBOUND_TEXT\",\"OUTBOUND_TEXT\"]', '2026-07-13T00:00:00Z', '2026-07-13T00:00:00Z')",
        "INSERT INTO channel_ingress_events VALUES ('00000000-0000-0000-0000-000000000002', '00000000-0000-0000-0000-000000000001', 'MESSAGE_RECEIVED', 'legacy-message', 'legacy-thread', 'legacy-user', 'legacy text', '[]', '2026-07-13T00:00:00Z')",
        "INSERT INTO channel_egress_events VALUES ('00000000-0000-0000-0000-000000000003', '00000000-0000-0000-0000-000000000001', '00000000-0000-0000-0000-000000000004', 'ASSISTANT_RESPONSE', 'legacy reply', '2026-07-13T00:00:00Z')",
        "INSERT INTO channel_delivery_attempts VALUES ('00000000-0000-0000-0000-000000000005', '00000000-0000-0000-0000-000000000003', 'QUEUED', '', 0, 3, NULL, NULL, NULL, NULL, '2026-07-13T00:00:00Z', '2026-07-13T00:00:00Z')",
    ];
    for statement in statements {
        sqlx::query(statement).execute(&seed_pool).await?;
    }
    seed_pool.close().await;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel_id = ChannelId(uuid::Uuid::parse_str(
        "00000000-0000-0000-0000-000000000001",
    )?);
    let loaded_channel = store
        .get_channel_by_adapter_id("feishu.legacy")
        .await?
        .expect("legacy channel");
    assert!(!loaded_channel.im_controls_enabled);
    let loaded_ingress = store
        .get_ingress_event_by_external_message_id(&channel_id, "legacy-message")
        .await?
        .expect("legacy ingress event");
    assert_eq!(loaded_ingress.external_message_id, "legacy-message");
    assert_eq!(loaded_ingress.channel_trace_id, None);
    let loaded_attempt = &store.list_delivery_attempts(10).await?[0];
    assert_eq!(loaded_attempt.state, DeliveryAttemptState::Queued);
    assert_eq!(loaded_attempt.channel_trace_id, None);
    assert_eq!(loaded_attempt.provider_message_id_summary, None);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    for column in [
        "channel_trace_id",
        "provider_message_id_summary",
        "governance_decision",
        "governance_reason_code",
        "next_eligible_at",
    ] {
        assert!(
            column_exists(&pool, "channel_delivery_attempts", column).await?,
            "legacy migration missing channel_delivery_attempts.{column}"
        );
    }
    let row_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM channel_delivery_attempts")
        .fetch_one(&pool)
        .await?;
    assert_eq!(row_count, 1);
    Ok(())
}

async fn create_trace_test_channel(
    store: &SqliteRuntimeStateStore,
    adapter_id: &str,
    now: OffsetDateTime,
) -> Result<Channel> {
    store
        .upsert_channel(Channel::new(
            ChannelId(Uuid::new_v4()),
            ChannelKind::Feishu,
            adapter_id,
            ChannelRiskClass::TeamCollaboration,
            vec![
                ChannelCapability::InboundText,
                ChannelCapability::OutboundText,
            ],
            now,
        ))
        .await
}

#[tokio::test]
async fn trace_record_recovers_first_identity_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-trace-reopen");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&first, "feishu.trace-reopen", now).await?;
    let first_trace = ChannelTraceRecord {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: channel.channel_id.clone(),
        external_message_id: "message-1".to_owned(),
        created_at: now,
        updated_at: now,
    };
    let stored = first.record_channel_trace(first_trace.clone()).await?;
    assert_eq!(stored, first_trace);

    let duplicate_proposal = ChannelTraceRecord {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        updated_at: now + time::Duration::seconds(1),
        ..first_trace.clone()
    };
    let recovered = first.record_channel_trace(duplicate_proposal).await?;
    assert_eq!(recovered.channel_trace_id, first_trace.channel_trace_id);
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_channel_trace(&first_trace.channel_trace_id)
            .await?
            .expect("trace by id"),
        first_trace
    );
    assert_eq!(
        reopened
            .get_channel_trace_by_ingress_identity(&channel.channel_id, "message-1")
            .await?
            .expect("trace by ingress identity")
            .channel_trace_id,
        first_trace.channel_trace_id
    );
    Ok(())
}

#[tokio::test]
async fn trace_list_is_deterministic_and_clamped_to_one_hundred() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-trace-list");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.trace-list", now).await?;

    for index in 0..105 {
        store
            .record_channel_trace(ChannelTraceRecord {
                channel_trace_id: ChannelTraceId(Uuid::new_v4()),
                channel_id: channel.channel_id.clone(),
                external_message_id: format!("message-{index:03}"),
                created_at: now + time::Duration::seconds(index),
                updated_at: now + time::Duration::seconds(index),
            })
            .await?;
    }

    let traces = store
        .list_channel_traces(ChannelTraceQuery {
            channel_id: Some(channel.channel_id),
            limit: usize::MAX,
        })
        .await?;
    assert_eq!(traces.len(), 100);
    assert_eq!(traces[0].external_message_id, "message-104");
    assert_eq!(traces[99].external_message_id, "message-005");
    Ok(())
}

#[tokio::test]
async fn trace_projection_joins_only_redaction_safe_stage_summaries() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-trace-projection");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.trace-projection", now).await?;
    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "raw-external-message-id".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;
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
            "thread-projection",
            session.session_id.clone(),
            "default",
            now,
        ))
        .await?;
    let decision = store
        .record_binding_decision(
            ChannelBindingDecision::approved(
                ChannelBindingDecisionId(Uuid::new_v4()),
                channel.channel_id.clone(),
                "user-projection",
                "thread-projection",
                None,
                Some(thread.thread_binding_id.clone()),
                "raw binding reason fixture",
                "operator:test",
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone()),
        )
        .await?;
    store
        .record_ingress_diagnostic(
            ChannelIngressDiagnostic::new(
                ChannelIngressDiagnosticId(Uuid::new_v4()),
                channel.channel_id.clone(),
                "raw-external-message-id",
                "thread-projection",
                "user-projection",
                "cursor-projection",
                "sha256:ingress-payload",
                now,
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone())
            .with_binding_decision_id(decision.binding_decision_id),
        )
        .await?;
    let task_id = Uuid::new_v4();
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session.session_id.clone(),
            sequence_no: 1,
            event_kind: RuntimeEventKind::ChannelPromptEvidenceRecorded,
            payload_json: serde_json::json!({
                "task_id": task_id.to_string(),
                "channel_trace_id": trace.channel_trace_id.0.to_string(),
                "prompt_text": "raw prompt fixture"
            })
            .to_string(),
            recorded_at: now,
        })
        .await?;
    let egress = store
        .record_egress_event(
            EgressEvent::assistant_response(
                Uuid::new_v4(),
                channel.channel_id,
                thread.thread_binding_id,
                "raw assistant fixture",
                now,
            )
            .with_channel_trace_id(trace.channel_trace_id.clone()),
        )
        .await?;
    store
        .enqueue_delivery_attempt(
            DeliveryAttempt::queued(Uuid::new_v4(), egress.egress_event_id, now)
                .with_channel_trace_id(trace.channel_trace_id.clone())
                .sent_with_provider_summary(
                    "sha256:adapter-payload",
                    Some("provider:***1234".to_owned()),
                    now,
                ),
        )
        .await?;

    let projection = store
        .inspect_channel_trace(&trace.channel_trace_id)
        .await?
        .expect("trace projection");
    assert_eq!(projection.adapter_id, "feishu.trace-projection");
    assert_eq!(
        projection.binding_decision_kind.as_deref(),
        Some("APPROVED")
    );
    assert_eq!(
        projection.binding_reason_summary.as_deref(),
        Some("binding:approved")
    );
    assert!(projection
        .session_id_summary
        .as_deref()
        .is_some_and(|value| value.starts_with("session:***")));
    assert!(projection
        .task_id_summary
        .as_deref()
        .is_some_and(|value| value.starts_with("task:***")));
    assert_eq!(projection.delivery_state.as_deref(), Some("SENT"));
    assert_eq!(
        projection.provider_message_id_summary.as_deref(),
        Some("provider:***1234")
    );
    let debug = format!("{projection:?}");
    assert!(!debug.contains("raw binding reason fixture"));
    assert!(!debug.contains("raw prompt fixture"));
    assert!(!debug.contains("raw assistant fixture"));
    Ok(())
}

#[tokio::test]
async fn pairing_policy_decision_and_egress_round_trip() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-pairing-mapping");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut channel = create_trace_test_channel(&store, "feishu.pairing-mapping", now).await?;
    assert_eq!(channel.pairing_policy, ChannelPairingPolicy::default());
    channel.pairing_policy = ChannelPairingPolicy {
        enabled: true,
        ttl_seconds: 600,
        max_attempts: 5,
        code_derivation_key_ref: Some("credential.channel.pairing".to_owned()),
    };
    let updated = store
        .update_channel_pairing_policy(&channel.channel_id, channel.pairing_policy.clone())
        .await?
        .expect("channel");
    assert_eq!(updated.pairing_policy, channel.pairing_policy);

    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: "pairing-map-message".to_owned(),
            created_at: now,
            updated_at: now,
        })
        .await?;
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
            "pairing-map-thread",
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let decision = ChannelBindingDecision {
        binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
        channel_trace_id: Some(trace.channel_trace_id.clone()),
        channel_id: channel.channel_id.clone(),
        external_user_id: "pairing-map-user".to_owned(),
        external_thread_id: "pairing-map-thread".to_owned(),
        identity_binding_id: None,
        thread_binding_id: Some(thread.thread_binding_id.clone()),
        decision_kind: ChannelBindingDecisionKind::PairingApproved,
        reason: "pairing approved".to_owned(),
        operator_id: "pairing:self-service".to_owned(),
        created_at: now,
    };
    store.record_binding_decision(decision.clone()).await?;
    assert_eq!(
        store
            .get_binding_decision(&decision.binding_decision_id)
            .await?
            .expect("decision")
            .decision_kind,
        ChannelBindingDecisionKind::PairingApproved
    );

    let challenge_id = Uuid::new_v4().to_string();
    let egress = store
        .record_egress_event(EgressEvent::pairing_template(
            Uuid::new_v4(),
            trace.channel_trace_id,
            channel.channel_id,
            thread.thread_binding_id,
            zen_agent_domain::ChannelDeliveryPurpose::PairingChallenge,
            challenge_id.clone(),
            "channel_pairing_challenge_v1",
            now,
        ))
        .await?;
    let loaded = store
        .get_egress_event(&egress.egress_event_id)
        .await?
        .expect("egress");
    assert_eq!(
        loaded.delivery_purpose,
        zen_agent_domain::ChannelDeliveryPurpose::PairingChallenge
    );
    assert_eq!(
        loaded.delivery_reference_id.as_deref(),
        Some(challenge_id.as_str())
    );
    assert_eq!(loaded.body_text, "template:channel_pairing_challenge_v1");
    Ok(())
}
async fn create_pairing_test_challenge(
    store: &SqliteRuntimeStateStore,
    channel: &Channel,
    suffix: &str,
    now: OffsetDateTime,
    expires_at: OffsetDateTime,
) -> Result<ChannelPairingChallenge> {
    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: format!("pairing-message-{suffix}"),
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(ChannelPairingChallenge {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        channel_trace_id: trace.channel_trace_id,
        channel_id: channel.channel_id.clone(),
        external_user_id: format!("pairing-user-{suffix}"),
        external_thread_id: format!("pairing-thread-{suffix}"),
        identity_binding_id: None,
        thread_binding_id: None,
        code_digest: "hmac-sha256:correct-digest".to_owned(),
        code_derivation_key_ref: "credential://channel/pairing-key".to_owned(),
        state: ChannelPairingState::Pending,
        attempt_count: 0,
        max_attempts: 5,
        expires_at,
        created_at: now,
        consumed_at: None,
    })
}

#[tokio::test]
async fn pairing_create_reuses_active_challenge_and_persists_only_digest_metadata() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-pairing-create");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.pairing-create", now).await?;
    let first = create_pairing_test_challenge(
        &store,
        &channel,
        "reuse",
        now,
        now + time::Duration::minutes(10),
    )
    .await?;
    let stored = store
        .create_or_reuse_pairing_challenge(first.clone())
        .await?;
    let second = ChannelPairingChallenge {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        code_digest: "hmac-sha256:second-digest".to_owned(),
        ..first.clone()
    };
    let reused = store.create_or_reuse_pairing_challenge(second).await?;
    assert_eq!(reused.pairing_challenge_id, stored.pairing_challenge_id);
    assert!(!format!("{reused:?}").contains("correct-digest"));
    assert!(!format!("{reused:?}").contains("pairing-key"));

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    let row = sqlx::query(
        "SELECT code_digest, code_derivation_key_ref FROM channel_pairing_challenges WHERE pairing_challenge_id = ?1",
    )
    .bind(stored.pairing_challenge_id.0.to_string())
    .fetch_one(&pool)
    .await?;
    let digest: String = row.get("code_digest");
    let key_ref: String = row.get("code_derivation_key_ref");
    assert!(digest.starts_with("hmac-sha256:"));
    assert_eq!(key_ref, "credential://channel/pairing-key");
    assert!(!digest.contains("ABCD2345"));
    assert!(!key_ref.contains("ABCD2345"));
    Ok(())
}

#[tokio::test]
async fn pairing_attempts_consume_lock_expire_and_remain_terminal() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-pairing-attempts");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.pairing-attempts", now).await?;

    let approve = create_pairing_test_challenge(
        &store,
        &channel,
        "approve",
        now,
        now + time::Duration::minutes(10),
    )
    .await?;
    store
        .create_or_reuse_pairing_challenge(approve.clone())
        .await?;
    assert!(matches!(
        store
            .apply_pairing_attempt(ChannelPairingAttemptRequest {
                pairing_challenge_id: approve.pairing_challenge_id.clone(),
                candidate_code_digest: approve.code_digest.clone(),
                requested_terminal_state: ChannelPairingState::Approved,
                now,
            })
            .await?,
        ChannelPairingAttemptOutcome::Consumed(ChannelPairingChallenge {
            state: ChannelPairingState::Approved,
            ..
        })
    ));
    assert!(matches!(
        store
            .apply_pairing_attempt(ChannelPairingAttemptRequest {
                pairing_challenge_id: approve.pairing_challenge_id,
                candidate_code_digest: approve.code_digest,
                requested_terminal_state: ChannelPairingState::Approved,
                now,
            })
            .await?,
        ChannelPairingAttemptOutcome::AlreadyConsumed(_)
    ));

    let reject = create_pairing_test_challenge(
        &store,
        &channel,
        "reject",
        now,
        now + time::Duration::minutes(10),
    )
    .await?;
    store
        .create_or_reuse_pairing_challenge(reject.clone())
        .await?;
    assert!(matches!(
        store
            .apply_pairing_attempt(ChannelPairingAttemptRequest {
                pairing_challenge_id: reject.pairing_challenge_id,
                candidate_code_digest: reject.code_digest,
                requested_terminal_state: ChannelPairingState::Rejected,
                now,
            })
            .await?,
        ChannelPairingAttemptOutcome::Consumed(ChannelPairingChallenge {
            state: ChannelPairingState::Rejected,
            ..
        })
    ));

    let locking = create_pairing_test_challenge(
        &store,
        &channel,
        "locking",
        now,
        now + time::Duration::minutes(10),
    )
    .await?;
    store
        .create_or_reuse_pairing_challenge(locking.clone())
        .await?;
    for attempts_remaining in (1..=4).rev() {
        let outcome = store
            .apply_pairing_attempt(ChannelPairingAttemptRequest {
                pairing_challenge_id: locking.pairing_challenge_id.clone(),
                candidate_code_digest: "hmac-sha256:wrong-digest".to_owned(),
                requested_terminal_state: ChannelPairingState::Rejected,
                now,
            })
            .await?;
        assert!(matches!(
            outcome,
            ChannelPairingAttemptOutcome::Invalid {
                attempts_remaining: remaining,
                ..
            } if remaining == attempts_remaining
        ));
    }
    assert!(matches!(
        store
            .apply_pairing_attempt(ChannelPairingAttemptRequest {
                pairing_challenge_id: locking.pairing_challenge_id,
                candidate_code_digest: "hmac-sha256:wrong-digest".to_owned(),
                requested_terminal_state: ChannelPairingState::Rejected,
                now,
            })
            .await?,
        ChannelPairingAttemptOutcome::Locked(_)
    ));

    let expired = create_pairing_test_challenge(
        &store,
        &channel,
        "expired",
        now - time::Duration::minutes(20),
        now - time::Duration::minutes(10),
    )
    .await?;
    store
        .create_or_reuse_pairing_challenge(expired.clone())
        .await?;
    assert!(matches!(
        store
            .apply_pairing_attempt(ChannelPairingAttemptRequest {
                pairing_challenge_id: expired.pairing_challenge_id,
                candidate_code_digest: expired.code_digest,
                requested_terminal_state: ChannelPairingState::Rejected,
                now,
            })
            .await?,
        ChannelPairingAttemptOutcome::Expired(_)
    ));
    Ok(())
}

#[tokio::test]
async fn pairing_concurrent_correct_attempt_consumes_exactly_once() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-pairing-concurrency");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.pairing-concurrency", now).await?;
    let challenge = create_pairing_test_challenge(
        &store,
        &channel,
        "concurrent",
        now,
        now + time::Duration::minutes(10),
    )
    .await?;
    store
        .create_or_reuse_pairing_challenge(challenge.clone())
        .await?;
    let request = ChannelPairingAttemptRequest {
        pairing_challenge_id: challenge.pairing_challenge_id,
        candidate_code_digest: challenge.code_digest,
        requested_terminal_state: ChannelPairingState::Approved,
        now,
    };
    let (left, right) = tokio::join!(
        store.apply_pairing_attempt(request.clone()),
        store.apply_pairing_attempt(request)
    );
    let outcomes = [left?, right?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, ChannelPairingAttemptOutcome::Consumed(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, ChannelPairingAttemptOutcome::AlreadyConsumed(_)))
            .count(),
        1
    );
    Ok(())
}

async fn create_pairing_completion_fixture(
    store: &SqliteRuntimeStateStore,
    suffix: &str,
    now: OffsetDateTime,
) -> Result<(
    Channel,
    ChannelPairingChallenge,
    ChannelIdentityBindingId,
    ChannelThreadBindingId,
)> {
    let channel =
        create_trace_test_channel(store, &format!("feishu.completion-{suffix}"), now).await?;
    let trace = store
        .record_channel_trace(ChannelTraceRecord {
            channel_trace_id: ChannelTraceId(Uuid::new_v4()),
            channel_id: channel.channel_id.clone(),
            external_message_id: format!("completion-message-{suffix}"),
            created_at: now,
            updated_at: now,
        })
        .await?;
    let mut identity = ChannelIdentityBinding::unbound(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        format!("completion-user-{suffix}"),
        "default",
        now,
    );
    identity.state = ChannelIdentityBindingState::ReviewNeeded;
    let identity = store.upsert_identity_binding(identity).await?;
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
        .upsert_thread_binding(ChannelThreadBinding::review_needed(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            format!("completion-thread-{suffix}"),
            session.session_id,
            "default",
            now,
        ))
        .await?;
    let challenge = ChannelPairingChallenge {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        channel_trace_id: trace.channel_trace_id,
        channel_id: channel.channel_id.clone(),
        external_user_id: identity.external_user_id.clone(),
        external_thread_id: thread.external_thread_id.clone(),
        identity_binding_id: Some(identity.identity_binding_id.clone()),
        thread_binding_id: Some(thread.thread_binding_id.clone()),
        code_digest: format!("hmac-sha256:{}", "a".repeat(64)),
        code_derivation_key_ref: "credential.channel.pairing".to_owned(),
        state: ChannelPairingState::Pending,
        attempt_count: 0,
        max_attempts: 5,
        expires_at: now + time::Duration::minutes(10),
        created_at: now,
        consumed_at: None,
    };
    let challenge = store.create_or_reuse_pairing_challenge(challenge).await?;
    Ok((
        channel,
        challenge,
        identity.identity_binding_id,
        thread.thread_binding_id,
    ))
}

#[tokio::test]
async fn pairing_outbox_is_idempotent_and_completion_is_atomic() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-completion");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let (channel, challenge, _identity_id, thread_id) =
        create_pairing_completion_fixture(&store, "approve", now).await?;

    let enqueue = ChannelPairingDeliveryEnqueueRequest {
        pairing_challenge_id: challenge.pairing_challenge_id.clone(),
        channel_trace_id: challenge.channel_trace_id.clone(),
        channel_id: channel.channel_id.clone(),
        thread_binding_id: thread_id.clone(),
        delivery_purpose: ChannelDeliveryPurpose::PairingChallenge,
        template_key: "channel_pairing_challenge_v1".to_owned(),
        now,
    };
    let first = store.enqueue_pairing_delivery(enqueue.clone()).await?;
    let repeated = store.enqueue_pairing_delivery(enqueue).await?;
    assert!(!first.reused);
    assert!(repeated.reused);
    assert_eq!(
        first.egress_event.egress_event_id,
        repeated.egress_event.egress_event_id
    );
    assert_eq!(
        first.delivery_attempt.delivery_attempt_id,
        repeated.delivery_attempt.delivery_attempt_id
    );
    assert_eq!(
        first.egress_event.body_text,
        "template:channel_pairing_challenge_v1"
    );
    assert!(!first.egress_event.body_text.contains("hmac-sha256:"));

    let decision_id = ChannelBindingDecisionId(Uuid::new_v4());
    let outcome = store
        .complete_pairing_challenge(ChannelPairingCompletionRequest {
            pairing_challenge_id: challenge.pairing_challenge_id.clone(),
            channel_id: channel.channel_id.clone(),
            channel_trace_id: challenge.channel_trace_id.clone(),
            external_user_id: challenge.external_user_id.clone(),
            external_thread_id: challenge.external_thread_id.clone(),
            candidate_code_digest: challenge.code_digest.clone(),
            requested_terminal_state: ChannelPairingState::Approved,
            binding_decision_id: decision_id.clone(),
            reason: "pairing approved".to_owned(),
            operator_id: "pairing:self-service".to_owned(),
            now,
        })
        .await?;
    assert!(
        matches!(outcome, ChannelPairingCompletionOutcome::Consumed { ref decision, .. } if decision.decision_kind == ChannelBindingDecisionKind::PairingApproved)
    );
    assert_eq!(
        store
            .get_identity_binding(&channel.channel_id, &challenge.external_user_id)
            .await?
            .expect("identity")
            .state,
        ChannelIdentityBindingState::Active
    );
    assert_eq!(
        store
            .get_thread_binding(&channel.channel_id, &challenge.external_thread_id)
            .await?
            .expect("thread")
            .state,
        ChannelThreadBindingState::Active
    );
    assert_eq!(
        store
            .get_binding_decision(&decision_id)
            .await?
            .expect("decision")
            .decision_kind,
        ChannelBindingDecisionKind::PairingApproved
    );
    Ok(())
}

#[tokio::test]
async fn pairing_completion_decision_failure_rolls_back_challenge_and_bindings() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-completion-rollback");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let (channel, challenge, identity_id, thread_id) =
        create_pairing_completion_fixture(&store, "rollback", now).await?;
    let duplicate_id = ChannelBindingDecisionId(Uuid::new_v4());
    store
        .record_binding_decision(ChannelBindingDecision {
            binding_decision_id: duplicate_id.clone(),
            channel_trace_id: Some(challenge.channel_trace_id.clone()),
            channel_id: channel.channel_id.clone(),
            external_user_id: challenge.external_user_id.clone(),
            external_thread_id: challenge.external_thread_id.clone(),
            identity_binding_id: Some(identity_id),
            thread_binding_id: Some(thread_id),
            decision_kind: ChannelBindingDecisionKind::Observed,
            reason: "existing decision".to_owned(),
            operator_id: "operator:test".to_owned(),
            created_at: now,
        })
        .await?;
    let result = store
        .complete_pairing_challenge(ChannelPairingCompletionRequest {
            pairing_challenge_id: challenge.pairing_challenge_id.clone(),
            channel_id: channel.channel_id.clone(),
            channel_trace_id: challenge.channel_trace_id.clone(),
            external_user_id: challenge.external_user_id.clone(),
            external_thread_id: challenge.external_thread_id.clone(),
            candidate_code_digest: challenge.code_digest.clone(),
            requested_terminal_state: ChannelPairingState::Approved,
            binding_decision_id: duplicate_id,
            reason: "pairing approved".to_owned(),
            operator_id: "pairing:self-service".to_owned(),
            now,
        })
        .await;
    assert!(result.is_err());
    assert_eq!(
        store
            .get_latest_pairing_challenge(
                &channel.channel_id,
                &challenge.external_user_id,
                &challenge.external_thread_id
            )
            .await?
            .expect("challenge")
            .state,
        ChannelPairingState::Pending
    );
    assert_eq!(
        store
            .get_identity_binding(&channel.channel_id, &challenge.external_user_id)
            .await?
            .expect("identity")
            .state,
        ChannelIdentityBindingState::ReviewNeeded
    );
    assert_eq!(
        store
            .get_thread_binding(&channel.channel_id, &challenge.external_thread_id)
            .await?
            .expect("thread")
            .state,
        ChannelThreadBindingState::ReviewNeeded
    );
    Ok(())
}

#[tokio::test]
async fn pairing_completion_concurrent_correct_requests_consume_once() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-completion-concurrent");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let (channel, challenge, _, _) =
        create_pairing_completion_fixture(&store, "concurrent", now).await?;
    let request = ChannelPairingCompletionRequest {
        pairing_challenge_id: challenge.pairing_challenge_id.clone(),
        channel_id: channel.channel_id.clone(),
        channel_trace_id: challenge.channel_trace_id.clone(),
        external_user_id: challenge.external_user_id.clone(),
        external_thread_id: challenge.external_thread_id.clone(),
        candidate_code_digest: challenge.code_digest.clone(),
        requested_terminal_state: ChannelPairingState::Approved,
        binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
        reason: "pairing approved".to_owned(),
        operator_id: "pairing:self-service".to_owned(),
        now,
    };
    let (left, right) = tokio::join!(
        store.complete_pairing_challenge(request.clone()),
        store.complete_pairing_challenge(request)
    );
    let outcomes = [left?, right?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, ChannelPairingCompletionOutcome::Consumed { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                ChannelPairingCompletionOutcome::AlreadyConsumed(_)
            ))
            .count(),
        1
    );
    assert_eq!(store.list_binding_decisions(Some(&channel.channel_id), 10).await?.iter().filter(|decision| decision.decision_kind == ChannelBindingDecisionKind::PairingApproved).count(), 1);
    Ok(())
}

async fn create_governance_delivery_attempt(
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
            format!("governance-thread-{suffix}"),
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
            "governance fixture",
            now,
        ))
        .await?;
    let attempt = store
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id,
            now,
        ))
        .await?;
    Ok(attempt.delivery_attempt_id)
}

#[tokio::test]
async fn governance_rate_window_upserts_and_reopens_with_checked_counts() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-governance-rate");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&first, "feishu.governance-rate", now).await?;
    let window = ChannelDeliveryRateWindow {
        workspace_id: "default".to_owned(),
        channel_id: channel.channel_id.clone(),
        window_started_at: now,
        window_ends_at: now + time::Duration::minutes(1),
        message_count: 1,
        body_bytes: 32,
        updated_at: now,
    };
    assert_eq!(
        first
            .upsert_channel_delivery_rate_window(window.clone())
            .await?,
        window
    );
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened
            .get_channel_delivery_rate_window("default", &channel.channel_id, now)
            .await?
            .expect("reopened rate window"),
        window
    );
    let updated = ChannelDeliveryRateWindow {
        message_count: 2,
        body_bytes: 64,
        updated_at: now + time::Duration::seconds(1),
        ..window
    };
    reopened
        .upsert_channel_delivery_rate_window(updated.clone())
        .await?;
    assert_eq!(
        reopened
            .get_channel_delivery_rate_window("default", &channel.channel_id, now)
            .await?
            .expect("updated rate window"),
        updated
    );

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "UPDATE channel_delivery_rate_windows SET message_count = -1 WHERE workspace_id = 'default'",
    )
    .execute(&pool)
    .await?;
    assert!(reopened
        .get_channel_delivery_rate_window("default", &channel.channel_id, now)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn governance_quota_charge_is_idempotent_and_usage_window_is_half_open() -> Result<()> {
    let db_url = temp_sqlite_database_url("channel-v0-11-3-governance-quota");
    let now = OffsetDateTime::now_utc();
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = create_trace_test_channel(&store, "feishu.governance-quota", now).await?;
    let included_attempt =
        create_governance_delivery_attempt(&store, &channel, "included", now).await?;
    let excluded_attempt =
        create_governance_delivery_attempt(&store, &channel, "excluded", now).await?;
    let window_end = now + time::Duration::minutes(1);

    let included = RecordChannelDeliveryQuotaChargeRequest {
        quota_charge_id: ChannelDeliveryQuotaChargeId(Uuid::new_v4()),
        delivery_attempt_id: included_attempt.clone(),
        workspace_id: "default".to_owned(),
        channel_id: channel.channel_id.clone(),
        message_count: 1,
        body_bytes: 40,
        created_at: now,
    };
    assert!(
        store
            .record_channel_delivery_quota_charge_if_absent(included.clone())
            .await?
    );
    assert!(
        !store
            .record_channel_delivery_quota_charge_if_absent(
                RecordChannelDeliveryQuotaChargeRequest {
                    quota_charge_id: ChannelDeliveryQuotaChargeId(Uuid::new_v4()),
                    ..included
                },
            )
            .await?
    );
    assert!(
        store
            .record_channel_delivery_quota_charge_if_absent(
                RecordChannelDeliveryQuotaChargeRequest {
                    quota_charge_id: ChannelDeliveryQuotaChargeId(Uuid::new_v4()),
                    delivery_attempt_id: excluded_attempt,
                    workspace_id: "default".to_owned(),
                    channel_id: channel.channel_id.clone(),
                    message_count: 3,
                    body_bytes: 120,
                    created_at: window_end,
                },
            )
            .await?
    );

    let usage = store
        .get_channel_delivery_quota_usage("default", &channel.channel_id, now, window_end)
        .await?;
    assert_eq!(usage.message_count, 1);
    assert_eq!(usage.body_bytes, 40);

    let pool = sqlx::SqlitePool::connect(&db_url).await?;
    sqlx::query(
        "UPDATE channel_delivery_quota_charges SET body_bytes = -1 WHERE delivery_attempt_id = ?1",
    )
    .bind(included_attempt.0.to_string())
    .execute(&pool)
    .await?;
    assert!(store
        .get_channel_delivery_quota_usage("default", &channel.channel_id, now, window_end,)
        .await
        .is_err());
    Ok(())
}
