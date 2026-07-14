use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    build_channel_pairing_snapshot, ChannelPairingAction, ConfigureChannelPairingRequest,
    SubmitChannelPairingRequest,
};
use zen_agent_domain::{
    ChannelId, ChannelPairingChallenge, ChannelPairingChallengeId, ChannelPairingCode,
    ChannelPairingPolicy, ChannelPairingState, ChannelTraceId,
};

#[test]
fn pairing_material_request_debug_redacts_the_submitted_code() -> Result<()> {
    let submitted_code: String = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789".chars().take(8).collect();
    let request = SubmitChannelPairingRequest {
        adapter_id: "feishu.pairing".to_owned(),
        external_user_id: "external-user-sensitive".to_owned(),
        external_thread_id: "external-thread-sensitive".to_owned(),
        code: ChannelPairingCode::parse(&submitted_code)?,
        action: ChannelPairingAction::Approve,
    };
    let debug = format!("{request:?}");
    assert!(!debug.contains(&submitted_code));
    assert!(!debug.contains("external-user-sensitive"));
    assert!(!debug.contains("external-thread-sensitive"));

    let configure = ConfigureChannelPairingRequest {
        adapter_id: "feishu.pairing".to_owned(),
        policy: ChannelPairingPolicy::default(),
    };
    assert!(!configure.policy.enabled);
    Ok(())
}

#[test]
fn pairing_snapshot_projection_is_redaction_safe() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let challenge = ChannelPairingChallenge {
        pairing_challenge_id: ChannelPairingChallengeId(Uuid::new_v4()),
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id: ChannelId(Uuid::new_v4()),
        external_user_id: "external-user-sensitive".to_owned(),
        external_thread_id: "external-thread-sensitive".to_owned(),
        identity_binding_id: None,
        thread_binding_id: None,
        code_digest: format!("hmac-sha256:{}", "a".repeat(64)),
        code_derivation_key_ref: "credential.channel.pairing".to_owned(),
        state: ChannelPairingState::Pending,
        attempt_count: 0,
        max_attempts: 5,
        expires_at: now + time::Duration::minutes(10),
        created_at: now,
        consumed_at: None,
    };
    let snapshot = build_channel_pairing_snapshot("feishu.pairing", &challenge, None, None, None)?;
    let serialized = serde_json::to_string(&snapshot)?;
    let debug = format!("{snapshot:?}");
    for sensitive in [
        "external-user-sensitive",
        "external-thread-sensitive",
        "hmac-sha256:",
        "credential.channel.pairing",
    ] {
        assert!(!serialized.contains(sensitive));
        assert!(!debug.contains(sensitive));
    }
    assert!(snapshot.external_user_summary.starts_with("user:***"));
    assert!(snapshot.external_thread_summary.starts_with("thread:***"));
    Ok(())
}

struct StaticPairingCredentialPool;

#[async_trait]
impl zen_agent_ports::CredentialPoolPort for StaticPairingCredentialPool {
    async fn resolve_secret(
        &self,
        request: zen_agent_ports::CredentialLookupRequest,
    ) -> Result<zen_agent_ports::ResolvedCredentialSecret> {
        assert_eq!(
            request.credential_ref.as_str(),
            "credential.channel.pairing"
        );
        Ok(zen_agent_ports::ResolvedCredentialSecret::new(
            "pairing-test-key-material".to_owned(),
        ))
    }

    async fn get_metadata(
        &self,
        _request: zen_agent_ports::CredentialLookupRequest,
    ) -> Result<Option<zen_agent_ports::CredentialMetadataSnapshot>> {
        Ok(None)
    }

    async fn list_metadata(
        &self,
        _query: zen_agent_ports::CredentialReadinessQuery,
    ) -> Result<Vec<zen_agent_ports::CredentialMetadataSnapshot>> {
        Ok(Vec::new())
    }

    async fn readiness_snapshot(
        &self,
        _query: zen_agent_ports::CredentialReadinessQuery,
    ) -> Result<zen_agent_ports::CredentialReadinessSnapshot> {
        Ok(zen_agent_ports::CredentialReadinessSnapshot::default())
    }
}

fn pairing_test_database_url() -> String {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-pairing-issue-{}.sqlite3",
        Uuid::new_v4()
    ));
    format!(
        "sqlite://{}",
        path.to_string_lossy().replace(char::from(92), "/")
    )
}

#[tokio::test]
async fn pairing_issue_on_review_ingress_reuses_challenge_and_outbox() -> Result<()> {
    use zen_agent_ports::{ChannelPairingStorePort, ChannelStorePort};

    let db_url = pairing_test_database_url();
    let workspace = tempfile::tempdir()?;
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_workspace_root(workspace.path().to_path_buf())
        .with_credential_pool(Arc::new(StaticPairingCredentialPool))
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .expect("channel");
    store
        .update_channel_pairing_policy(
            &channel.channel_id,
            ChannelPairingPolicy {
                enabled: true,
                ttl_seconds: 600,
                max_attempts: 5,
                code_derivation_key_ref: Some("credential.channel.pairing".to_owned()),
            },
        )
        .await?;

    let submit = |message_id: &str| zen_agent_app::ChannelIngressRequest {
        adapter_id: "feishu.default".to_owned(),
        external_message_id: message_id.to_owned(),
        external_thread_id: "pairing-issue-thread".to_owned(),
        external_user_id: "pairing-issue-user".to_owned(),
        text: "review without task".to_owned(),
        attachments_json: "[]".to_owned(),
        cursor: None,
        received_at: None,
        skill_names: Vec::new(),
    };
    let first = app
        .channel()
        .submit_channel_ingress(submit("pairing-issue-1"))
        .await?;
    assert_eq!(first.binding_state, "REVIEW_NEEDED");
    assert!(first.session_id.is_empty());
    assert!(first.task_id.is_empty());
    let first_trace = first.channel_trace_id.clone().expect("trace");
    let challenges = store
        .list_pairing_challenges(Some(&channel.channel_id), 10)
        .await?;
    assert_eq!(challenges.len(), 1);
    assert_eq!(challenges[0].state, ChannelPairingState::Pending);
    assert_eq!(challenges[0].channel_trace_id.0.to_string(), first_trace);
    let first_attempts = store.list_delivery_attempts(10).await?;
    assert_eq!(first_attempts.len(), 1);
    assert_eq!(
        first_attempts[0]
            .channel_trace_id
            .as_ref()
            .map(|trace| trace.0.to_string())
            .as_deref(),
        Some(first_trace.as_str())
    );
    let first_attempt_id = first_attempts[0].delivery_attempt_id.clone();
    let first_egress_id = first_attempts[0].egress_event_id.clone();
    let persisted = store
        .get_egress_event(&first_egress_id)
        .await?
        .expect("egress");
    assert_eq!(persisted.body_text, "template:channel_pairing_challenge_v1");
    assert!(!persisted.body_text.contains("pairing-test-key-material"));
    assert_eq!(
        persisted
            .channel_trace_id
            .as_ref()
            .map(|trace| trace.0.to_string())
            .as_deref(),
        Some(first_trace.as_str())
    );
    assert!(store
        .get_thread_binding(&channel.channel_id, "pairing-issue-thread")
        .await?
        .is_some());

    let repeated = app
        .channel()
        .submit_channel_ingress(submit("pairing-issue-2"))
        .await?;
    assert_eq!(repeated.binding_state, "REVIEW_NEEDED");
    assert!(repeated.task_id.is_empty());
    assert_eq!(
        store
            .list_pairing_challenges(Some(&channel.channel_id), 10)
            .await?
            .len(),
        1
    );
    let repeated_attempts = store.list_delivery_attempts(10).await?;
    assert_eq!(repeated_attempts.len(), 1);
    assert_eq!(repeated_attempts[0].delivery_attempt_id, first_attempt_id);
    assert_eq!(repeated_attempts[0].egress_event_id, first_egress_id);

    assert!(store
        .get_ingress_event_by_external_message_id(&channel.channel_id, "pairing-issue-1")
        .await?
        .is_none());
    assert!(store
        .get_ingress_event_by_external_message_id(&channel.channel_id, "pairing-issue-2")
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn pairing_issue_missing_credential_degrades_without_challenge() -> Result<()> {
    use zen_agent_ports::{ChannelPairingStorePort, ChannelStorePort};

    let db_url = pairing_test_database_url();
    let workspace = tempfile::tempdir()?;
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_workspace_root(workspace.path().to_path_buf())
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .expect("channel");
    store
        .update_channel_pairing_policy(
            &channel.channel_id,
            ChannelPairingPolicy {
                enabled: true,
                ttl_seconds: 600,
                max_attempts: 5,
                code_derivation_key_ref: Some("credential.channel.pairing".to_owned()),
            },
        )
        .await?;
    let result = app
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "pairing-missing-credential".to_owned(),
            external_thread_id: "pairing-missing-thread".to_owned(),
            external_user_id: "pairing-missing-user".to_owned(),
            text: "review remains available".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(result.binding_state, "REVIEW_NEEDED");
    assert!(result.task_id.is_empty());
    assert!(store
        .list_pairing_challenges(Some(&channel.channel_id), 10)
        .await?
        .is_empty());
    assert!(store.list_delivery_attempts(10).await?.is_empty());
    let diagnostics = app
        .channel()
        .list_channel_ingress_diagnostics(Some("feishu.default"), 10)
        .await?;
    assert_eq!(
        diagnostics[0].degraded_marker.as_deref(),
        Some("channel_pairing_issue_failed")
    );
    Ok(())
}
