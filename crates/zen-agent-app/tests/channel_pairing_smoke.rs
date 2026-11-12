use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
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

const PAIRING_TEST_KEY: &str = "pairing-test-key-material";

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
            PAIRING_TEST_KEY.to_owned(),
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

fn derive_test_pairing_code(challenge: &ChannelPairingChallenge) -> Result<ChannelPairingCode> {
    type HmacSha256 = Hmac<Sha256>;

    let mut mac = HmacSha256::new_from_slice(PAIRING_TEST_KEY.as_bytes())?;
    mac.update(b"zen-agent/channel-pairing/code/v1\0");
    mac.update(challenge.pairing_challenge_id.0.as_bytes());
    mac.update(challenge.channel_id.0.as_bytes());
    for value in [
        challenge.external_user_id.as_bytes(),
        challenge.external_thread_id.as_bytes(),
    ] {
        mac.update(&u32::try_from(value.len())?.to_be_bytes());
        mac.update(value);
    }
    let output = mac.finalize().into_bytes();
    let bits = output[..5]
        .iter()
        .fold(0_u64, |acc, byte| (acc << 8) | u64::from(*byte));
    let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let code: String = (0..8)
        .map(|index| alphabet[((bits >> (35 - index * 5)) & 0x1f) as usize] as char)
        .collect();
    ChannelPairingCode::parse(&code)
}

struct PairingSubmitFixture {
    _workspace: tempfile::TempDir,
    app: zen_agent_app::ZenAgentApp,
    store: zen_agent_adapters::SqliteRuntimeStateStore,
    channel: zen_agent_domain::Channel,
    challenge: ChannelPairingChallenge,
    code: ChannelPairingCode,
    user: String,
    thread: String,
}

async fn pairing_submit_fixture(max_attempts: u32) -> Result<PairingSubmitFixture> {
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
    app.channel()
        .configure_channel_pairing(ConfigureChannelPairingRequest {
            adapter_id: "feishu.default".to_owned(),
            policy: ChannelPairingPolicy {
                enabled: true,
                ttl_seconds: 600,
                max_attempts,
                code_derivation_key_ref: Some("credential.channel.pairing".to_owned()),
            },
        })
        .await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .expect("channel");
    let user = format!("pairing-submit-user-{}", Uuid::new_v4());
    let thread = format!("pairing-submit-thread-{}", Uuid::new_v4());
    app.channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: channel.adapter_id.clone(),
            external_message_id: format!("pairing-submit-message-{}", Uuid::new_v4()),
            external_thread_id: thread.clone(),
            external_user_id: user.clone(),
            text: "request review".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: Vec::new(),
        })
        .await?;
    let challenge = store
        .get_latest_pairing_challenge(&channel.channel_id, &user, &thread)
        .await?
        .expect("pairing challenge");
    let code = derive_test_pairing_code(&challenge)?;
    Ok(PairingSubmitFixture {
        _workspace: workspace,
        app,
        store,
        channel,
        challenge,
        code,
        user,
        thread,
    })
}

#[tokio::test]
async fn pairing_submit_approval_is_atomic_and_idempotent() -> Result<()> {
    use zen_agent_domain::{
        ChannelBindingDecisionKind, ChannelIdentityBindingState, ChannelThreadBindingState,
    };
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(5).await?;
    let request = SubmitChannelPairingRequest {
        adapter_id: fixture.channel.adapter_id.clone(),
        external_user_id: fixture.user.clone(),
        external_thread_id: fixture.thread.clone(),
        code: fixture.code.clone(),
        action: ChannelPairingAction::Approve,
    };
    let approved = fixture
        .app
        .channel()
        .submit_channel_pairing(request.clone())
        .await?;
    assert_eq!(approved.disposition, "approved");
    assert_eq!(approved.reason_code, "pairing.approved");
    assert_eq!(approved.state, "APPROVED");
    assert!(approved.binding_decision_id.is_some());
    assert!(approved.egress_event_id.is_some());
    assert!(approved.delivery_attempt_id.is_some());
    assert!(!approved.response_queue_failed);

    let identity = fixture
        .store
        .get_identity_binding(&fixture.channel.channel_id, &fixture.user)
        .await?
        .expect("identity binding");
    let thread = fixture
        .store
        .get_thread_binding(&fixture.channel.channel_id, &fixture.thread)
        .await?
        .expect("thread binding");
    assert_eq!(identity.state, ChannelIdentityBindingState::Active);
    assert_eq!(thread.state, ChannelThreadBindingState::Active);
    let decisions = fixture
        .store
        .list_binding_decisions(Some(&fixture.channel.channel_id), 20)
        .await?;
    let pairing_decisions: Vec<_> = decisions
        .iter()
        .filter(|decision| decision.decision_kind == ChannelBindingDecisionKind::PairingApproved)
        .collect();
    assert_eq!(pairing_decisions.len(), 1);
    assert_eq!(
        pairing_decisions[0].channel_trace_id.as_ref(),
        Some(&fixture.challenge.channel_trace_id)
    );

    let repeated = fixture
        .app
        .channel()
        .submit_channel_pairing(request)
        .await?;
    assert_eq!(repeated.reason_code, "pairing.already_consumed");
    assert_eq!(repeated.egress_event_id, approved.egress_event_id);
    assert_eq!(repeated.delivery_attempt_id, approved.delivery_attempt_id);
    assert_eq!(
        fixture
            .store
            .list_binding_decisions(Some(&fixture.channel.channel_id), 20)
            .await?
            .iter()
            .filter(|decision| {
                decision.decision_kind == ChannelBindingDecisionKind::PairingApproved
            })
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn pairing_submit_invalid_locks_without_binding_transition_and_scope_is_exact() -> Result<()>
{
    use zen_agent_domain::{ChannelIdentityBindingState, ChannelThreadBindingState};
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(2).await?;
    let wrong_code_text: String = fixture
        .code
        .expose_for_verification()
        .chars()
        .enumerate()
        .map(|(index, ch)| {
            if index == 0 {
                if ch == 'A' {
                    'B'
                } else {
                    'A'
                }
            } else {
                ch
            }
        })
        .collect();
    let wrong_code = ChannelPairingCode::parse(&wrong_code_text)?;
    let cross_scope = fixture
        .app
        .channel()
        .submit_channel_pairing(SubmitChannelPairingRequest {
            adapter_id: fixture.channel.adapter_id.clone(),
            external_user_id: format!("{}-other", fixture.user),
            external_thread_id: fixture.thread.clone(),
            code: wrong_code.clone(),
            action: ChannelPairingAction::Approve,
        })
        .await?;
    assert_eq!(cross_scope.reason_code, "pairing.scope_mismatch");
    assert_eq!(cross_scope.attempt_count, 0);

    let submit_wrong = || SubmitChannelPairingRequest {
        adapter_id: fixture.channel.adapter_id.clone(),
        external_user_id: fixture.user.clone(),
        external_thread_id: fixture.thread.clone(),
        code: wrong_code.clone(),
        action: ChannelPairingAction::Approve,
    };
    let invalid = fixture
        .app
        .channel()
        .submit_channel_pairing(submit_wrong())
        .await?;
    assert_eq!(invalid.reason_code, "pairing.invalid");
    assert_eq!(invalid.attempt_count, 1);
    let locked = fixture
        .app
        .channel()
        .submit_channel_pairing(submit_wrong())
        .await?;
    assert_eq!(locked.reason_code, "pairing.locked");
    assert_eq!(locked.state, "LOCKED");
    assert_eq!(
        fixture
            .store
            .get_identity_binding(&fixture.channel.channel_id, &fixture.user)
            .await?
            .expect("identity binding")
            .state,
        ChannelIdentityBindingState::ReviewNeeded
    );
    assert_eq!(
        fixture
            .store
            .get_thread_binding(&fixture.channel.channel_id, &fixture.thread)
            .await?
            .expect("thread binding")
            .state,
        ChannelThreadBindingState::ReviewNeeded
    );
    Ok(())
}

#[tokio::test]
async fn pairing_list_is_bounded_newest_first_and_redacted() -> Result<()> {
    let fixture = pairing_submit_fixture(5).await?;
    let listed = fixture
        .app
        .channel()
        .list_channel_pairing_challenges(Some(&fixture.channel.adapter_id), 500)
        .await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].pairing_challenge_id,
        fixture.challenge.pairing_challenge_id.0.to_string()
    );
    let serialized = serde_json::to_string(&listed)?;
    assert!(!serialized.contains(&fixture.user));
    assert!(!serialized.contains(&fixture.thread));
    assert!(!serialized.contains("hmac-sha256:"));
    assert!(!serialized.contains("credential.channel.pairing"));
    Ok(())
}

#[tokio::test]
async fn pairing_submit_rejection_transitions_both_bindings_once() -> Result<()> {
    use zen_agent_domain::{
        ChannelBindingDecisionKind, ChannelIdentityBindingState, ChannelThreadBindingState,
    };
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(5).await?;
    let rejected = fixture
        .app
        .channel()
        .submit_channel_pairing(SubmitChannelPairingRequest {
            adapter_id: fixture.channel.adapter_id.clone(),
            external_user_id: fixture.user.clone(),
            external_thread_id: fixture.thread.clone(),
            code: fixture.code.clone(),
            action: ChannelPairingAction::Reject,
        })
        .await?;
    assert_eq!(rejected.disposition, "rejected");
    assert_eq!(rejected.reason_code, "pairing.rejected");
    assert_eq!(rejected.state, "REJECTED");
    assert_eq!(
        fixture
            .store
            .get_identity_binding(&fixture.channel.channel_id, &fixture.user)
            .await?
            .expect("identity binding")
            .state,
        ChannelIdentityBindingState::Rejected
    );
    assert_eq!(
        fixture
            .store
            .get_thread_binding(&fixture.channel.channel_id, &fixture.thread)
            .await?
            .expect("thread binding")
            .state,
        ChannelThreadBindingState::Rejected
    );
    assert_eq!(
        fixture
            .store
            .list_binding_decisions(Some(&fixture.channel.channel_id), 20)
            .await?
            .iter()
            .filter(|decision| {
                decision.decision_kind == ChannelBindingDecisionKind::PairingRejected
            })
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn pairing_submit_disabled_policy_preserves_pending_bindings() -> Result<()> {
    use zen_agent_domain::{ChannelIdentityBindingState, ChannelThreadBindingState};
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(5).await?;
    fixture
        .app
        .channel()
        .configure_channel_pairing(ConfigureChannelPairingRequest {
            adapter_id: fixture.channel.adapter_id.clone(),
            policy: ChannelPairingPolicy::default(),
        })
        .await?;
    let result = fixture
        .app
        .channel()
        .submit_channel_pairing(SubmitChannelPairingRequest {
            adapter_id: fixture.channel.adapter_id.clone(),
            external_user_id: fixture.user.clone(),
            external_thread_id: fixture.thread.clone(),
            code: fixture.code.clone(),
            action: ChannelPairingAction::Approve,
        })
        .await?;
    assert_eq!(result.reason_code, "pairing.disabled");
    assert_eq!(
        fixture
            .store
            .get_identity_binding(&fixture.channel.channel_id, &fixture.user)
            .await?
            .expect("identity binding")
            .state,
        ChannelIdentityBindingState::ReviewNeeded
    );
    assert_eq!(
        fixture
            .store
            .get_thread_binding(&fixture.channel.channel_id, &fixture.thread)
            .await?
            .expect("thread binding")
            .state,
        ChannelThreadBindingState::ReviewNeeded
    );
    Ok(())
}

fn pairing_test_payload_hash(payload_json: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(payload_json.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

#[tokio::test]
async fn pairing_delivery_materializes_code_without_persisting_it() -> Result<()> {
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(5).await?;
    let queued = fixture.store.list_delivery_attempts(10).await?;
    assert_eq!(queued.len(), 1);
    let persisted_before = fixture
        .store
        .get_egress_event(&queued[0].egress_event_id)
        .await?
        .expect("challenge egress");
    assert_eq!(
        persisted_before.body_text,
        "template:channel_pairing_challenge_v1"
    );

    let tick = fixture.app.channel().tick_channel_delivery(10).await?;
    assert_eq!(tick.sent, 1);
    let attempts = fixture.store.list_delivery_attempts(10).await?;
    assert_eq!(attempts[0].state.as_str(), "SENT");
    let ephemeral_text = format!(
        "Use pairing code {} to approve or reject this channel connection.",
        fixture.code.expose_for_verification()
    );
    let expected_payload = serde_json::json!({
        "adapter_id": fixture.channel.adapter_id,
        "message_type": "text",
        "text": ephemeral_text,
    })
    .to_string();
    assert_eq!(
        attempts[0].adapter_payload_hash.as_deref(),
        Some(pairing_test_payload_hash(&expected_payload).as_str())
    );
    let persisted_after = fixture
        .store
        .get_egress_event(&queued[0].egress_event_id)
        .await?
        .expect("challenge egress");
    assert_eq!(persisted_after.body_text, persisted_before.body_text);
    assert!(!persisted_after
        .body_text
        .contains(fixture.code.expose_for_verification()));
    Ok(())
}

#[tokio::test]
async fn pairing_delivery_result_has_fixed_status_and_stale_challenge_is_not_sent() -> Result<()> {
    use zen_agent_domain::ChannelDeliveryPurpose;
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(5).await?;
    fixture
        .app
        .channel()
        .submit_channel_pairing(SubmitChannelPairingRequest {
            adapter_id: fixture.channel.adapter_id.clone(),
            external_user_id: fixture.user.clone(),
            external_thread_id: fixture.thread.clone(),
            code: fixture.code.clone(),
            action: ChannelPairingAction::Approve,
        })
        .await?;
    let attempts_before = fixture.store.list_delivery_attempts(10).await?;
    assert_eq!(attempts_before.len(), 2);
    let mut result_attempt_id = None;
    for attempt in &attempts_before {
        let egress = fixture
            .store
            .get_egress_event(&attempt.egress_event_id)
            .await?
            .expect("pairing egress");
        if egress.delivery_purpose == ChannelDeliveryPurpose::PairingResult {
            assert_eq!(egress.body_text, "template:channel_pairing_result_v1");
            result_attempt_id = Some(attempt.delivery_attempt_id.clone());
        }
    }

    let tick = fixture.app.channel().tick_channel_delivery(10).await?;
    assert_eq!(tick.sent, 1);
    assert_eq!(tick.retry_scheduled, 1);
    let result_attempt_id = result_attempt_id.expect("result attempt");
    let result_attempt = fixture
        .store
        .get_delivery_attempt(&result_attempt_id)
        .await?
        .expect("result attempt");
    assert_eq!(result_attempt.state.as_str(), "SENT");
    let expected_payload = serde_json::json!({
        "adapter_id": fixture.channel.adapter_id,
        "message_type": "text",
        "text": "Channel pairing approved.",
    })
    .to_string();
    assert_eq!(
        result_attempt.adapter_payload_hash.as_deref(),
        Some(pairing_test_payload_hash(&expected_payload).as_str())
    );
    let persisted_result = fixture
        .store
        .get_egress_event(&result_attempt.egress_event_id)
        .await?
        .expect("result egress");
    assert_eq!(
        persisted_result.body_text,
        "template:channel_pairing_result_v1"
    );
    assert!(!persisted_result
        .body_text
        .contains(fixture.code.expose_for_verification()));
    Ok(())
}

#[tokio::test]
async fn pairing_delivery_transport_path_prepares_challenge_before_route_selection() -> Result<()> {
    use zen_agent_ports::ChannelStorePort;

    let fixture = pairing_submit_fixture(5).await?;
    let tick = fixture
        .app
        .channel()
        .tick_channel_transport_delivery(&fixture.channel.adapter_id, 10)
        .await?;
    assert_eq!(tick.retry_scheduled, 1);
    let attempts = fixture.store.list_delivery_attempts(10).await?;
    assert_eq!(
        attempts[0].last_error.as_deref(),
        Some("channel.registry.outbound_requires_feishu_tick")
    );
    let persisted = fixture
        .store
        .get_egress_event(&attempts[0].egress_event_id)
        .await?
        .expect("challenge egress");
    assert_eq!(persisted.body_text, "template:channel_pairing_challenge_v1");
    Ok(())
}

#[tokio::test]
async fn pairing_delivery_full_lifecycle_preserves_trace_privacy_and_idempotency() -> Result<()> {
    use zen_agent_adapters::{
        FeishuHttpResponse, FeishuOutboundTransport, ScriptedFeishuHttpClient,
        StaticFeishuOutboundSecretResolver,
    };
    use zen_agent_domain::{
        FeishuCallbackEventMode, FeishuChannelConfig, FeishuChannelConfigId,
        FeishuChannelReadinessState, FeishuChannelReasonCode,
    };
    use zen_agent_ports::{ChannelPairingStorePort, ChannelStorePort};

    let db_url = pairing_test_database_url();
    let workspace = tempfile::tempdir()?;
    let transport = FeishuOutboundTransport::new(
        StaticFeishuOutboundSecretResolver::new()
            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
        ScriptedFeishuHttpClient::new()
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"fixture-token"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_pairing"}}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"fixture-token"}"#,
            ))
            .push_response(FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_pairing_result"}}"#,
            )),
    );
    let registry = zen_agent_channel_composition::ChannelTransportRegistry::default()
        .with_feishu_outbound_for_test(Arc::new(transport.clone()));
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_workspace_root(workspace.path().to_path_buf())
        .with_credential_pool(Arc::new(StaticPairingCredentialPool))
        .with_channel_transport_registry(Arc::new(registry))
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    app.channel()
        .configure_channel_pairing(ConfigureChannelPairingRequest {
            adapter_id: "feishu.default".to_owned(),
            policy: ChannelPairingPolicy {
                enabled: true,
                ttl_seconds: 600,
                max_attempts: 5,
                code_derivation_key_ref: Some("credential.channel.pairing".to_owned()),
            },
        })
        .await?;
    let now = OffsetDateTime::now_utc();
    app.channel()
        .upsert_feishu_channel_config(FeishuChannelConfig {
            app_id: None,
            tenant_key: None,
            config_id: FeishuChannelConfigId(Uuid::new_v4()),
            adapter_id: "feishu.default".to_owned(),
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
        })
        .await?;
    let user = "ou_lifecycle_safe".to_owned();
    let thread = "oc_lifecycle_safe".to_owned();
    let issue = app
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: format!("pairing-feishu-message-{}", Uuid::new_v4()),
            external_thread_id: thread.clone(),
            external_user_id: user.clone(),
            text: "request review".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: Vec::new(),
        })
        .await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .get_channel_by_adapter_id("feishu.default")
        .await?
        .expect("channel");
    let challenge = store
        .get_latest_pairing_challenge(&channel.channel_id, &user, &thread)
        .await?
        .expect("challenge");
    let code = derive_test_pairing_code(&challenge)?;

    let tick = app
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;
    assert_eq!(tick.sent, 1);
    let calls = transport.http_calls();
    assert_eq!(calls.len(), 2);
    let content: serde_json::Value = serde_json::from_str(
        calls[1]
            .json_body
            .get("content")
            .and_then(serde_json::Value::as_str)
            .expect("message content"),
    )?;
    assert!(content
        .get("text")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|text| text.contains(code.expose_for_verification())));
    let attempts = store.list_delivery_attempts(10).await?;
    let persisted = store
        .get_egress_event(&attempts[0].egress_event_id)
        .await?
        .expect("challenge egress");
    assert_eq!(persisted.body_text, "template:channel_pairing_challenge_v1");
    assert!(!persisted.body_text.contains(code.expose_for_verification()));
    assert!(issue.task_id.is_empty());
    assert_eq!(
        issue.channel_trace_id.as_deref(),
        Some(challenge.channel_trace_id.0.to_string().as_str())
    );

    let captured_text = content
        .get("text")
        .and_then(serde_json::Value::as_str)
        .expect("captured challenge text");
    let captured_code = captured_text
        .split_whitespace()
        .nth(3)
        .ok_or_else(|| anyhow::anyhow!("captured pairing code missing"))?;
    let submit = SubmitChannelPairingRequest {
        adapter_id: channel.adapter_id.clone(),
        external_user_id: user.clone(),
        external_thread_id: thread.clone(),
        code: ChannelPairingCode::parse(captured_code)?,
        action: ChannelPairingAction::Approve,
    };
    let approved = app.channel().submit_channel_pairing(submit.clone()).await?;
    assert_eq!(approved.reason_code, "pairing.approved");
    assert_eq!(approved.channel_trace_id, issue.channel_trace_id);
    let repeated = app.channel().submit_channel_pairing(submit).await?;
    assert_eq!(repeated.reason_code, "pairing.already_consumed");
    assert_eq!(repeated.egress_event_id, approved.egress_event_id);
    assert_eq!(repeated.delivery_attempt_id, approved.delivery_attempt_id);

    let result_tick = app
        .channel()
        .tick_feishu_delivery("feishu.default", 10)
        .await?;
    assert_eq!(result_tick.sent, 1);
    let calls = transport.http_calls();
    assert_eq!(calls.len(), 4);
    let result_content: serde_json::Value = serde_json::from_str(
        calls[3]
            .json_body
            .get("content")
            .and_then(serde_json::Value::as_str)
            .expect("result content"),
    )?;
    assert_eq!(
        result_content
            .get("text")
            .and_then(serde_json::Value::as_str),
        Some("Channel pairing approved.")
    );
    assert!(!result_content.to_string().contains(captured_code));

    let attempts = store.list_delivery_attempts(10).await?;
    assert_eq!(attempts.len(), 2);
    for attempt in &attempts {
        let egress = store
            .get_egress_event(&attempt.egress_event_id)
            .await?
            .expect("pairing egress");
        assert_eq!(
            egress.channel_trace_id.as_ref(),
            Some(&challenge.channel_trace_id)
        );
        assert!(!egress.body_text.contains(captured_code));
        assert!(!egress.body_text.contains("hmac-sha256:"));
        assert!(!egress.body_text.contains("credential.channel.pairing"));
    }
    let listed = app
        .channel()
        .list_channel_pairing_challenges(Some("feishu.default"), 10)
        .await?;
    let serialized = serde_json::to_string(&listed)?;
    assert!(!serialized.contains(captured_code));
    assert!(!serialized.contains("hmac-sha256:"));
    assert!(!serialized.contains("credential.channel.pairing"));

    let ordinary = app
        .channel()
        .submit_channel_ingress(zen_agent_app::ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: format!("pairing-feishu-bound-message-{}", Uuid::new_v4()),
            external_thread_id: thread,
            external_user_id: user,
            text: "create a task after pairing".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: Vec::new(),
        })
        .await?;
    assert_eq!(ordinary.binding_state, "ACTIVE");
    assert!(!ordinary.task_id.is_empty());
    Ok(())
}
