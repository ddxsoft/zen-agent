use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthGrantPolicy, McpOAuthMetadata,
    McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput, McpOAuthTokenBinding,
    McpOAuthTokenBindingInput, McpServerId, WorkspaceId,
};

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn registration_input() -> McpOAuthRegistrationInput {
    McpOAuthRegistrationInput {
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: digest("metadata"),
    }
}

fn metadata_input() -> McpOAuthMetadataInput {
    McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: Some("https://issuer.example/revoke".to_owned()),
    }
}

#[test]
fn oauth_grant_policy_accepts_device_and_authorization_code_pkce() -> anyhow::Result<()> {
    assert_eq!(
        McpOAuthGrantPolicy::try_from("device_authorization")?.as_str(),
        "device_authorization"
    );
    assert_eq!(
        McpOAuthGrantPolicy::try_from("authorization_code_pkce")?.as_str(),
        "authorization_code_pkce"
    );
    assert!(McpOAuthGrantPolicy::try_from("implicit").is_err());
    Ok(())
}

fn binding() -> anyhow::Result<McpOAuthTokenBinding> {
    McpOAuthTokenBinding::new(McpOAuthTokenBindingInput {
        workspace_id: WorkspaceId("default".to_owned()),
        server_id: McpServerId::new("docs")?,
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        config_digest: digest("config"),
        metadata_digest: digest("metadata"),
    })
}

#[test]
fn oauth_registration_metadata_and_device_job_are_bounded_and_redacted() -> anyhow::Result<()> {
    let registration = McpOAuthRegistration::new(registration_input())?;
    assert_eq!(registration.issuer(), "https://issuer.example");
    assert_eq!(registration.client_id(), "zen-agent-cli");
    assert_eq!(registration.scopes(), &["mcp.read".to_owned()]);
    assert_eq!(
        registration.grant_policy(),
        McpOAuthGrantPolicy::DeviceAuthorization
    );

    let metadata = McpOAuthMetadata::new(metadata_input())?;
    assert_eq!(metadata.issuer(), "https://issuer.example");
    assert_eq!(
        metadata.device_authorization_endpoint(),
        "https://issuer.example/device"
    );

    let now = OffsetDateTime::now_utc();
    let job = McpOAuthDeviceAuthorizationJob::new_pending(
        McpOAuthDeviceAuthorizationJobId::new(Uuid::new_v4().to_string())?,
        WorkspaceId("default".to_owned()),
        McpServerId::new("docs")?,
        binding()?,
        "https://issuer.example/verify".to_owned(),
        now + Duration::minutes(10),
        5,
        Some("mcp.authorization.device_pending".to_owned()),
        now,
    )?;
    assert_eq!(job.state, McpOAuthDeviceAuthorizationJobState::Pending);

    let rendered = format!("{job:?}{}", serde_json::to_string(&job)?);
    for sentinel in [
        "DEVICE_CODE_M2_FINAL_SENTINEL",
        "USER_CODE_M2_FINAL_SENTINEL",
        "ACCESS_TOKEN_M2_FINAL_SENTINEL",
        "REFRESH_TOKEN_M2_FINAL_SENTINEL",
        "RAW_BODY_M2_FINAL_SENTINEL",
        "CLIENT_SECRET_M2_FINAL_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
    }

    Ok(())
}

#[test]
fn oauth_registration_and_metadata_reject_invalid_boundaries() -> anyhow::Result<()> {
    let mut non_https_registration = registration_input();
    non_https_registration.issuer = "http://issuer.example".to_owned();
    assert!(McpOAuthRegistration::new(non_https_registration).is_err());

    let mut empty_client = registration_input();
    empty_client.client_id.clear();
    assert!(McpOAuthRegistration::new(empty_client).is_err());

    let mut duplicate_scope = registration_input();
    duplicate_scope.scopes = vec!["mcp.read".to_owned(), "mcp.read".to_owned()];
    assert!(McpOAuthRegistration::new(duplicate_scope).is_err());

    let mut bad_digest = registration_input();
    bad_digest.metadata_digest = "not-a-digest".to_owned();
    assert!(McpOAuthRegistration::new(bad_digest).is_err());

    let mut issuer_mismatch = metadata_input();
    issuer_mismatch.authorization_endpoint = "https://other.example/authorize".to_owned();
    assert!(McpOAuthMetadata::new(issuer_mismatch).is_err());

    let mut http_device = metadata_input();
    http_device.device_authorization_endpoint = "http://issuer.example/device".to_owned();
    assert!(McpOAuthMetadata::new(http_device).is_err());

    let mut http_revocation = metadata_input();
    http_revocation.revocation_endpoint = Some("http://issuer.example/revoke".to_owned());
    assert!(McpOAuthMetadata::new(http_revocation).is_err());

    let now = OffsetDateTime::now_utc();
    assert!(McpOAuthDeviceAuthorizationJob::new_pending(
        McpOAuthDeviceAuthorizationJobId::new(Uuid::new_v4().to_string())?,
        WorkspaceId("default".to_owned()),
        McpServerId::new("docs")?,
        binding()?,
        "http://issuer.example/verify".to_owned(),
        now + Duration::minutes(10),
        5,
        None,
        now,
    )
    .is_err());

    Ok(())
}
