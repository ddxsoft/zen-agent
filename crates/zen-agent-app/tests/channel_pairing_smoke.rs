use anyhow::Result;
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
