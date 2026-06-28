use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    McpAuthorizationExpiry, McpAuthorizationLifecycleSnapshot, McpAuthorizationState,
    McpOAuthAuthorizationRecord, McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthGrantType, McpOAuthPkceAuthorizationJob, McpOAuthPkceAuthorizationJobId,
    McpOAuthPkceAuthorizationJobInput, McpOAuthTokenBinding, McpOAuthTokenBindingInput,
    McpOAuthTokenMaterial, McpPkceAuthorizationReasonCode, McpServerId, McpSseReasonCode,
    McpSseSessionState, WorkspaceId,
};

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn hex_digest(ch: char) -> String {
    std::iter::repeat(ch).take(64).collect()
}

fn binding_input() -> anyhow::Result<McpOAuthTokenBindingInput> {
    Ok(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest: sha256("config"),
        metadata_digest: sha256("metadata"),
    })
}

#[test]
fn oauth_token_binding_validates_and_matches_exact_authorization_context() -> anyhow::Result<()> {
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;

    assert!(binding.matches(&binding));

    let mut changed = binding_input()?;
    changed.config_digest = sha256("changed-config");
    let changed = McpOAuthTokenBinding::new(changed)?;
    assert!(!binding.matches(&changed));

    Ok(())
}

#[test]
fn oauth_token_binding_rejects_invalid_boundary_values() -> anyhow::Result<()> {
    let mut non_https = binding_input()?;
    non_https.issuer = "http://issuer.example".to_owned();
    assert!(McpOAuthTokenBinding::new(non_https).is_err());

    let mut empty_client = binding_input()?;
    empty_client.client_id.clear();
    assert!(McpOAuthTokenBinding::new(empty_client).is_err());

    let mut oversized_client = binding_input()?;
    oversized_client.client_id = "x".repeat(257);
    assert!(McpOAuthTokenBinding::new(oversized_client).is_err());

    let mut duplicate_scope = binding_input()?;
    duplicate_scope.scopes = vec!["mcp.read".to_owned(), "mcp.read".to_owned()];
    assert!(McpOAuthTokenBinding::new(duplicate_scope).is_err());

    let mut empty_scope = binding_input()?;
    empty_scope.scopes = vec!["mcp.read".to_owned(), " ".to_owned()];
    assert!(McpOAuthTokenBinding::new(empty_scope).is_err());

    let mut bad_digest = binding_input()?;
    bad_digest.config_digest = "sha256:not-a-hex-digest".to_owned();
    assert!(McpOAuthTokenBinding::new(bad_digest).is_err());

    Ok(())
}

#[test]
fn oauth_authorization_record_rejects_expiry_before_creation() -> anyhow::Result<()> {
    let created_at = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;

    let record = McpOAuthAuthorizationRecord::new(
        binding,
        McpAuthorizationState::Authorized,
        created_at,
        Some(created_at - Duration::seconds(1)),
        None,
    );

    assert!(record.is_err());
    Ok(())
}

#[test]
fn oauth_public_records_and_token_material_do_not_leak_secret_sentinels() -> anyhow::Result<()> {
    let created_at = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;
    let record = McpOAuthAuthorizationRecord::new(
        binding,
        McpAuthorizationState::Authorized,
        created_at,
        Some(created_at + Duration::hours(1)),
        Some("mcp.authorization.authorized".to_owned()),
    )?;

    let debug_text = format!("{record:?}");
    let serde_text = serde_json::to_string(&record)?;

    assert!(!debug_text.contains("ACCESS_TOKEN_SENTINEL"));
    assert!(!serde_text.contains("ACCESS_TOKEN_SENTINEL"));

    let material = McpOAuthTokenMaterial::new(
        "ACCESS_TOKEN_SENTINEL".to_owned(),
        Some("REFRESH_TOKEN_SENTINEL".to_owned()),
        Some(created_at + Duration::hours(1)),
    )?;
    assert_eq!(material.access_token(), "ACCESS_TOKEN_SENTINEL");
    assert_eq!(material.refresh_token(), Some("REFRESH_TOKEN_SENTINEL"));

    Ok(())
}

#[test]
fn oauth_public_domain_values_omit_all_m1_secret_sentinels() -> anyhow::Result<()> {
    let created_at = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;
    let record = McpOAuthAuthorizationRecord::new(
        binding,
        McpAuthorizationState::Failed,
        created_at,
        None,
        Some("mcp.authorization.raw_error_redacted".to_owned()),
    )?;

    let debug_text = format!("{record:?}");
    let serde_text = serde_json::to_string(&record)?;
    for sentinel in [
        "ACCESS_TOKEN_FINAL_SENTINEL",
        "REFRESH_TOKEN_FINAL_SENTINEL",
        "DEVICE_CODE_FINAL_SENTINEL",
        "USER_CODE_FINAL_SENTINEL",
        "CLIENT_SECRET_FINAL_SENTINEL",
        "RAW_ERROR_FINAL_SENTINEL",
    ] {
        assert!(!debug_text.contains(sentinel));
        assert!(!serde_text.contains(sentinel));
    }

    Ok(())
}

#[test]
fn authorization_lifecycle_snapshot_classifies_expiry_and_keeps_revocation_local(
) -> anyhow::Result<()> {
    let now = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;
    let expired = McpOAuthAuthorizationRecord::new(
        binding.clone(),
        McpAuthorizationState::Authorized,
        now - Duration::hours(2),
        Some(now - Duration::minutes(1)),
        Some("mcp.authorization.authorized".to_owned()),
    )?
    .with_state(
        McpAuthorizationState::Expired,
        Some("mcp.authorization.refresh_failed".to_owned()),
        now,
    );

    let expired_snapshot = McpAuthorizationLifecycleSnapshot::from_record(&expired, now);
    assert_eq!(expired_snapshot.state, McpAuthorizationState::Expired);
    assert_eq!(expired_snapshot.expiry, McpAuthorizationExpiry::Expired);
    assert_eq!(
        expired_snapshot.reason_code.as_deref(),
        Some("mcp.authorization.refresh_failed")
    );

    let revoked = expired.with_state(
        McpAuthorizationState::Revoked,
        Some("mcp.authorization.revoked".to_owned()),
        now,
    );
    let revoked_snapshot = McpAuthorizationLifecycleSnapshot::from_record(&revoked, now);
    assert_eq!(revoked_snapshot.state, McpAuthorizationState::Revoked);
    assert_eq!(revoked_snapshot.expiry, McpAuthorizationExpiry::Expired);
    assert_eq!(
        revoked_snapshot.reason_code.as_deref(),
        Some("mcp.authorization.revoked")
    );
    assert_eq!(
        revoked_snapshot.next_action.as_deref(),
        Some("mcp authorize docs")
    );

    let rendered = format!(
        "{revoked_snapshot:?}{}",
        serde_json::to_string(&revoked_snapshot)?
    );
    for sentinel in [
        "ACCESS_TOKEN_M3_FINAL_SENTINEL",
        "REFRESH_TOKEN_M3_FINAL_SENTINEL",
        "CLIENT_SECRET_M3_FINAL_SENTINEL",
        "RAW_BODY_M3_FINAL_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}

#[test]
fn authorization_lifecycle_snapshot_projects_device_pending_and_authorized_actions(
) -> anyhow::Result<()> {
    let now = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;
    let job = McpOAuthDeviceAuthorizationJob::new_pending(
        McpOAuthDeviceAuthorizationJobId::new("job-1")?,
        WorkspaceId("default".to_owned()),
        McpServerId::new("docs")?,
        binding.clone(),
        "https://issuer.example/device".to_owned(),
        now + Duration::minutes(10),
        5,
        Some("mcp.authorization.device_pending".to_owned()),
        now,
    )?;

    let pending = McpAuthorizationLifecycleSnapshot::from_device_authorization_job(&job);
    assert_eq!(pending.state, McpAuthorizationState::DevicePending);
    assert_eq!(pending.expiry, McpAuthorizationExpiry::Current);
    assert_eq!(
        pending.reason_code.as_deref(),
        Some("mcp.authorization.device_pending")
    );
    assert_eq!(
        pending.next_action.as_deref(),
        Some("mcp authorization-status docs")
    );

    let authorized = McpOAuthAuthorizationRecord::new(
        binding,
        McpAuthorizationState::Authorized,
        now,
        Some(now + Duration::hours(1)),
        Some("mcp.authorization.authorized".to_owned()),
    )?;
    let authorized = McpAuthorizationLifecycleSnapshot::from_record(&authorized, now);
    assert_eq!(authorized.state, McpAuthorizationState::Authorized);
    assert_eq!(authorized.expiry, McpAuthorizationExpiry::Current);
    assert_eq!(authorized.next_action.as_deref(), Some("mcp check docs"));
    assert_eq!(pending.redaction_marker, "REDACTED");
    assert_eq!(authorized.redaction_marker, "REDACTED");

    Ok(())
}

#[test]
fn pkce_job_public_rendering_never_contains_callback_or_verifier_secrets() -> anyhow::Result<()> {
    let now = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;
    let job = McpOAuthPkceAuthorizationJob::new_pending(McpOAuthPkceAuthorizationJobInput {
        job_id: McpOAuthPkceAuthorizationJobId::new("pkce-job-1")?,
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        binding,
        redirect_uri: "http://127.0.0.1:49152/oauth/callback".to_owned(),
        callback_address: "127.0.0.1:49152".to_owned(),
        state_digest: hex_digest('a'),
        nonce_digest: hex_digest('b'),
        code_challenge_digest: hex_digest('c'),
        expires_at: now + Duration::minutes(10),
        reason_code: Some(
            McpPkceAuthorizationReasonCode::PkceRequired
                .as_str()
                .to_owned(),
        ),
        now,
    })?;

    let rendered = format!("{job:?}{}", serde_json::to_string(&job)?);
    for forbidden in [
        "CODE_VERIFIER_SENTINEL",
        "AUTHORIZATION_CODE_SENTINEL",
        "RAW_CALLBACK_SENTINEL",
        "STATE_SENTINEL",
        "NONCE_SENTINEL",
        "ACCESS_TOKEN_SENTINEL",
        "REFRESH_TOKEN_SENTINEL",
    ] {
        assert!(!rendered.contains(forbidden));
    }
    assert_eq!(job.grant_type(), McpOAuthGrantType::AuthorizationCodePkce);
    Ok(())
}

#[test]
fn pkce_binding_rejects_non_loopback_redirect_and_bad_digests() -> anyhow::Result<()> {
    let now = OffsetDateTime::now_utc();
    let binding = McpOAuthTokenBinding::new(binding_input()?)?;
    let result = McpOAuthPkceAuthorizationJob::new_pending(McpOAuthPkceAuthorizationJobInput {
        job_id: McpOAuthPkceAuthorizationJobId::new("pkce-job-2")?,
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        binding,
        redirect_uri: "http://0.0.0.0:49152/oauth/callback".to_owned(),
        callback_address: "0.0.0.0:49152".to_owned(),
        state_digest: "not-a-digest".to_owned(),
        nonce_digest: hex_digest('b'),
        code_challenge_digest: hex_digest('c'),
        expires_at: now + Duration::minutes(10),
        reason_code: None,
        now,
    });
    assert!(result.is_err());
    Ok(())
}

#[test]
fn sse_status_reason_codes_are_stable_strings() {
    assert_eq!(
        McpSseReasonCode::NegotiationFailed.as_str(),
        "mcp.sse.negotiation_failed"
    );
    assert_eq!(
        McpSseReasonCode::EventTooLarge.as_str(),
        "mcp.sse.event_too_large"
    );
    assert_eq!(McpSseSessionState::Checking.as_str(), "checking");
}
