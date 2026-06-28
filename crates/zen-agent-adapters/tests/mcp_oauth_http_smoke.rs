use anyhow::{anyhow, Result};
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zen_agent_adapters::McpOAuthHttpClient;
use zen_agent_domain::{
    McpOAuthGrantPolicy, McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput,
    McpOAuthTokenBinding, McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    McpOAuthDevicePollOutcome, McpOAuthPkceAuthorizationUrlRequest,
    McpOAuthPkceTokenExchangeOutcome, McpOAuthPkceTokenExchangeRequest, McpOAuthRefreshOutcome,
    McpOAuthRefreshToken, McpOAuthRevokeOutcome,
};

const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const DEVICE_CODE_SENTINEL: &str = "DEVICE_CODE_M2_FINAL_SENTINEL";
const USER_CODE_SENTINEL: &str = "USER_CODE_M2_FINAL_SENTINEL";
const ACCESS_TOKEN_SENTINEL: &str = "ACCESS_TOKEN_M2_FINAL_SENTINEL";
const REFRESH_TOKEN_SENTINEL: &str = "REFRESH_TOKEN_M2_FINAL_SENTINEL";
const CLIENT_SECRET_SENTINEL: &str = "CLIENT_SECRET_M2_FINAL_SENTINEL";
const RAW_BODY_SENTINEL: &str = "RAW_BODY_M2_FINAL_SENTINEL";
const ACCESS_TOKEN_M3_SENTINEL: &str = "ACCESS_TOKEN_M3_SENTINEL";
const REFRESH_TOKEN_M3_SENTINEL: &str = "REFRESH_TOKEN_M3_SENTINEL";
const CLIENT_SECRET_M3_SENTINEL: &str = "CLIENT_SECRET_M3_SENTINEL";
const RAW_BODY_M3_SENTINEL: &str = "RAW_BODY_M3_SENTINEL";
const PKCE_VERIFIER_SENTINEL: &str = "PKCE_VERIFIER_M3_SENTINEL";
const PKCE_CODE_SENTINEL: &str = "PKCE_CODE_M3_SENTINEL";
const PKCE_STATE_SENTINEL: &str = "PKCE_STATE_M3_SENTINEL";
const PKCE_NONCE_SENTINEL: &str = "PKCE_NONCE_M3_SENTINEL";
const PKCE_CHALLENGE_SENTINEL: &str = "PKCE_CHALLENGE_M3_SENTINEL";

#[tokio::test]
async fn oauth_http_refresh_posts_only_to_validated_token_endpoint() -> Result<()> {
    let fixture = OAuthFixture::spawn(FixtureMode::RefreshSuccess).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(fixture.base_url()),
    )?;

    let outcome = client
        .refresh_token(
            &metadata()?,
            &binding()?,
            &McpOAuthRefreshToken::new(REFRESH_TOKEN_M3_SENTINEL.to_owned()),
        )
        .await?;
    let McpOAuthRefreshOutcome::Refreshed { token_material } = outcome else {
        panic!("expected refreshed token material");
    };
    assert_eq!(token_material.access_token(), ACCESS_TOKEN_M3_SENTINEL);
    assert_eq!(
        token_material.refresh_token(),
        Some("REFRESH_TOKEN_M3_REPLACEMENT_SENTINEL")
    );

    let requests = fixture.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].0.starts_with("POST /token"));
    assert!(requests[0].1.contains("grant_type=refresh_token"));
    assert!(requests[0].1.contains("client_id=zen-agent-cli"));
    assert!(requests[0].1.contains(REFRESH_TOKEN_M3_SENTINEL));
    assert!(!requests[0].1.contains(CLIENT_SECRET_M3_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn oauth_http_refresh_and_revoke_return_redacted_stable_failures() -> Result<()> {
    let invalid = OAuthFixture::spawn(FixtureMode::RefreshInvalid).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(invalid.base_url()),
    )?;
    let refresh = client
        .refresh_token(
            &metadata()?,
            &binding()?,
            &McpOAuthRefreshToken::new(REFRESH_TOKEN_M3_SENTINEL.to_owned()),
        )
        .await?;
    assert!(matches!(
        refresh,
        McpOAuthRefreshOutcome::Failed { ref reason_code }
            if reason_code == "mcp.authorization.refresh_failed"
    ));

    let missing_endpoint = client
        .revoke_token(
            &metadata_without_revocation()?,
            &binding()?,
            &McpOAuthRefreshToken::new(REFRESH_TOKEN_M3_SENTINEL.to_owned()),
        )
        .await?;
    assert_eq!(missing_endpoint, McpOAuthRevokeOutcome::NotSupported);

    let remote_failure = OAuthFixture::spawn(FixtureMode::RevokeTransportFailure).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(remote_failure.base_url()),
    )?;
    let revoke = client
        .revoke_token(
            &metadata()?,
            &binding()?,
            &McpOAuthRefreshToken::new(REFRESH_TOKEN_M3_SENTINEL.to_owned()),
        )
        .await?;
    assert!(matches!(revoke, McpOAuthRevokeOutcome::RemoteFailed { .. }));
    let rendered = format!("{refresh:?}{revoke:?}");
    for sentinel in [
        ACCESS_TOKEN_M3_SENTINEL,
        REFRESH_TOKEN_M3_SENTINEL,
        CLIENT_SECRET_M3_SENTINEL,
        RAW_BODY_M3_SENTINEL,
    ] {
        assert!(!rendered.contains(sentinel));
    }
    Ok(())
}

#[tokio::test]
async fn oauth_http_discovers_https_metadata_and_rejects_invalid_metadata() -> Result<()> {
    let fixture = OAuthFixture::spawn(FixtureMode::Valid).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(fixture.base_url()),
    )?;

    let metadata = client
        .discover_metadata(
            &format!(
                "{}/.well-known/oauth-authorization-server",
                fixture.base_url()
            ),
            "https://issuer.example",
        )
        .await?;
    assert_eq!(metadata.issuer(), "https://issuer.example");
    assert_eq!(
        metadata.device_authorization_endpoint(),
        "https://issuer.example/device"
    );

    let issuer_mismatch = OAuthFixture::spawn(FixtureMode::IssuerMismatch).await?;
    let issuer_mismatch_client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(issuer_mismatch.base_url()),
    )?;
    let err = issuer_mismatch_client
        .discover_metadata(
            &format!(
                "{}/.well-known/oauth-authorization-server",
                issuer_mismatch.base_url()
            ),
            "https://issuer.example",
        )
        .await
        .expect_err("issuer mismatch must fail");
    assert!(err
        .to_string()
        .contains("mcp.authorization.metadata_invalid"));

    let http_downgrade = OAuthFixture::spawn(FixtureMode::HttpEndpointDowngrade).await?;
    let http_downgrade_client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(http_downgrade.base_url()),
    )?;
    let err = http_downgrade_client
        .discover_metadata(
            &format!(
                "{}/.well-known/oauth-authorization-server",
                http_downgrade.base_url()
            ),
            "https://issuer.example",
        )
        .await
        .expect_err("HTTP endpoint downgrade must fail");
    assert!(err
        .to_string()
        .contains("mcp.authorization.metadata_invalid"));

    let malformed = OAuthFixture::spawn(FixtureMode::MalformedJson).await?;
    let malformed_client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(malformed.base_url()),
    )?;
    let err = malformed_client
        .discover_metadata(
            &format!(
                "{}/.well-known/oauth-authorization-server",
                malformed.base_url()
            ),
            "https://issuer.example",
        )
        .await
        .expect_err("malformed JSON must fail");
    let message = err.to_string();
    assert!(message.contains("mcp.authorization.metadata_invalid"));
    assert!(!message.contains(RAW_BODY_SENTINEL));

    Ok(())
}

#[tokio::test]
async fn oauth_http_starts_device_authorization_without_secret_bearing_config() -> Result<()> {
    let fixture = OAuthFixture::spawn(FixtureMode::Valid).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(fixture.base_url()),
    )?;
    let metadata = client
        .discover_metadata(
            &format!(
                "{}/.well-known/oauth-authorization-server",
                fixture.base_url()
            ),
            "https://issuer.example",
        )
        .await?;
    let start = client
        .start_device_authorization(&metadata, &registration()?)
        .await?;

    assert_eq!(start.user_code(), USER_CODE_SENTINEL);
    assert_eq!(start.device_code().expose_secret(), DEVICE_CODE_SENTINEL);
    assert_eq!(start.verification_uri(), "https://issuer.example/verify");
    assert!(!format!("{start:?}").contains(DEVICE_CODE_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn oauth_http_poll_maps_stable_outcomes_and_redacts_raw_bodies() -> Result<()> {
    for (mode, expected) in [
        (FixtureMode::AuthorizationPending, "pending"),
        (FixtureMode::SlowDown, "slow_down"),
        (FixtureMode::AccessDenied, "denied"),
        (FixtureMode::ExpiredToken, "expired"),
    ] {
        let fixture = OAuthFixture::spawn(mode).await?;
        let client = McpOAuthHttpClient::new_for_test_transport_override(
            2,
            2,
            65_536,
            Some(fixture.base_url()),
        )?;
        let outcome = client
            .poll_device_token(&metadata()?, &registration()?, DEVICE_CODE_SENTINEL)
            .await?;
        match (expected, outcome) {
            ("pending", McpOAuthDevicePollOutcome::Pending { .. }) => {}
            ("slow_down", McpOAuthDevicePollOutcome::SlowDown { .. }) => {}
            ("denied", McpOAuthDevicePollOutcome::Denied { .. }) => {}
            ("expired", McpOAuthDevicePollOutcome::Expired { .. }) => {}
            _ => panic!("unexpected poll outcome"),
        }
    }

    let fixture = OAuthFixture::spawn(FixtureMode::TokenSuccess).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(fixture.base_url()),
    )?;
    let outcome = client
        .poll_device_token(&metadata()?, &registration()?, DEVICE_CODE_SENTINEL)
        .await?;
    let McpOAuthDevicePollOutcome::Authorized { token_material, .. } = outcome else {
        panic!("expected authorized outcome");
    };
    assert_eq!(token_material.access_token(), ACCESS_TOKEN_SENTINEL);

    let malformed = OAuthFixture::spawn(FixtureMode::MalformedJson).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(malformed.base_url()),
    )?;
    let err = client
        .poll_device_token(&metadata()?, &registration()?, DEVICE_CODE_SENTINEL)
        .await
        .expect_err("malformed token response must fail");
    let message = err.to_string();
    assert!(message.contains("mcp.authorization.metadata_invalid"));
    assert!(!message.contains(RAW_BODY_SENTINEL));
    assert!(!message.contains(ACCESS_TOKEN_SENTINEL));

    Ok(())
}

#[tokio::test]
async fn pkce_authorization_url_uses_s256_challenge_and_redacts_verifier() -> Result<()> {
    let client = McpOAuthHttpClient::new(2, 2, 65_536)?;
    let start = zen_agent_ports::McpOAuthAuthorizationWorkflowPort::start_pkce_authorization(
        &client,
        McpOAuthPkceAuthorizationUrlRequest {
            metadata: metadata()?,
            registration: pkce_registration()?,
            redirect_uri: "http://127.0.0.1:49152/callback".to_owned(),
            state: PKCE_STATE_SENTINEL.to_owned(),
            nonce: PKCE_NONCE_SENTINEL.to_owned(),
            code_challenge: PKCE_CHALLENGE_SENTINEL.to_owned(),
        },
    )
    .await?;

    let url = reqwest::Url::parse(&start.authorization_url)?;
    let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(
        url.as_str().split('?').next(),
        Some("https://issuer.example/authorize")
    );
    assert_eq!(query.get("response_type"), Some(&"code".to_owned()));
    assert_eq!(query.get("client_id"), Some(&"zen-agent-cli".to_owned()));
    assert_eq!(
        query.get("redirect_uri"),
        Some(&"http://127.0.0.1:49152/callback".to_owned())
    );
    assert_eq!(query.get("scope"), Some(&"mcp.read".to_owned()));
    assert_eq!(query.get("state"), Some(&PKCE_STATE_SENTINEL.to_owned()));
    assert_eq!(query.get("nonce"), Some(&PKCE_NONCE_SENTINEL.to_owned()));
    assert_eq!(
        query.get("code_challenge"),
        Some(&PKCE_CHALLENGE_SENTINEL.to_owned())
    );
    assert_eq!(query.get("code_challenge_method"), Some(&"S256".to_owned()));
    assert_eq!(
        query.get("audience"),
        Some(&"https://mcp.example".to_owned())
    );
    assert_eq!(start.redaction_marker, "REDACTED");
    let rendered = format!("{start:?}");
    assert!(!rendered.contains(PKCE_VERIFIER_SENTINEL));
    assert!(!rendered.contains(PKCE_CODE_SENTINEL));
    Ok(())
}

#[tokio::test]
async fn pkce_token_exchange_posts_authorization_code_and_verifier() -> Result<()> {
    let fixture = OAuthFixture::spawn(FixtureMode::PkceTokenSuccess).await?;
    let client = McpOAuthHttpClient::new_for_test_transport_override(
        2,
        2,
        65_536,
        Some(fixture.base_url()),
    )?;

    let outcome =
        zen_agent_ports::McpOAuthAuthorizationWorkflowPort::exchange_pkce_authorization_code(
            &client,
            McpOAuthPkceTokenExchangeRequest {
                binding: binding()?,
                metadata: metadata()?,
                authorization_code: PKCE_CODE_SENTINEL.to_owned(),
                redirect_uri: "http://127.0.0.1:49152/callback".to_owned(),
                code_verifier: PKCE_VERIFIER_SENTINEL.to_owned(),
            },
        )
        .await?;

    let McpOAuthPkceTokenExchangeOutcome::Authorized { token_material } = outcome else {
        panic!("expected pkce token material");
    };
    assert_eq!(token_material.access_token(), ACCESS_TOKEN_SENTINEL);
    let requests = fixture.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].0.starts_with("POST /token"));
    assert!(requests[0].1.contains("grant_type=authorization_code"));
    assert!(requests[0].1.contains(PKCE_CODE_SENTINEL));
    assert!(requests[0].1.contains(PKCE_VERIFIER_SENTINEL));
    assert!(requests[0].1.contains("client_id=zen-agent-cli"));
    assert!(requests[0]
        .1
        .contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2Fcallback"));
    Ok(())
}

#[tokio::test]
async fn pkce_token_exchange_maps_error_and_malformed_response_to_stable_reason() -> Result<()> {
    for mode in [FixtureMode::PkceInvalidGrant, FixtureMode::MalformedJson] {
        let fixture = OAuthFixture::spawn(mode).await?;
        let client = McpOAuthHttpClient::new_for_test_transport_override(
            2,
            2,
            65_536,
            Some(fixture.base_url()),
        )?;
        let outcome =
            zen_agent_ports::McpOAuthAuthorizationWorkflowPort::exchange_pkce_authorization_code(
                &client,
                McpOAuthPkceTokenExchangeRequest {
                    binding: binding()?,
                    metadata: metadata()?,
                    authorization_code: PKCE_CODE_SENTINEL.to_owned(),
                    redirect_uri: "http://127.0.0.1:49152/callback".to_owned(),
                    code_verifier: PKCE_VERIFIER_SENTINEL.to_owned(),
                },
            )
            .await?;
        assert!(matches!(
            outcome,
            McpOAuthPkceTokenExchangeOutcome::Failed { ref reason_code }
                if reason_code == "mcp.authorization.code_exchange_failed"
        ));
        let rendered = format!("{outcome:?}");
        for sentinel in [
            PKCE_CODE_SENTINEL,
            PKCE_VERIFIER_SENTINEL,
            RAW_BODY_SENTINEL,
            ACCESS_TOKEN_SENTINEL,
            REFRESH_TOKEN_SENTINEL,
        ] {
            assert!(!rendered.contains(sentinel));
        }
    }
    Ok(())
}

fn registration() -> Result<McpOAuthRegistration> {
    McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: METADATA_DIGEST.to_owned(),
    })
}

fn pkce_registration() -> Result<McpOAuthRegistration> {
    let mut input = McpOAuthRegistrationInput {
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::AuthorizationCodePkce,
        metadata_digest: METADATA_DIGEST.to_owned(),
    };
    input.scopes.sort();
    McpOAuthRegistration::new(input)
}

fn metadata() -> Result<zen_agent_domain::McpOAuthMetadata> {
    zen_agent_domain::McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: Some("https://issuer.example/revoke".to_owned()),
    })
}

fn metadata_without_revocation() -> Result<zen_agent_domain::McpOAuthMetadata> {
    zen_agent_domain::McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: None,
    })
}

fn binding() -> Result<McpOAuthTokenBinding> {
    registration()?.to_token_binding(
        WorkspaceId("default".to_owned()),
        McpServerId::new("docs")?,
        "1111111111111111111111111111111111111111111111111111111111111111".to_owned(),
    )
}

#[derive(Debug, Clone, Copy)]
enum FixtureMode {
    Valid,
    IssuerMismatch,
    HttpEndpointDowngrade,
    MalformedJson,
    AuthorizationPending,
    SlowDown,
    TokenSuccess,
    RefreshSuccess,
    RefreshInvalid,
    RevokeTransportFailure,
    AccessDenied,
    ExpiredToken,
    PkceTokenSuccess,
    PkceInvalidGrant,
}

struct OAuthFixture {
    base_url: String,
    requests: Arc<Mutex<Vec<(String, String)>>>,
}

impl OAuthFixture {
    async fn spawn(mode: FixtureMode) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded_requests = requests.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let recorded_requests = recorded_requests.clone();
                tokio::spawn(async move {
                    let response = match read_http_request(&mut socket).await {
                        Ok((request, body)) => {
                            recorded_requests
                                .lock()
                                .expect("request lock")
                                .push((request.clone(), body.clone()));
                            fixture_response(mode, &request, &body)
                        }
                        Err(error) => http_response(400, "Bad Request", error.to_string()),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        Ok(Self {
            base_url: format!("http://{addr}"),
            requests,
        })
    }

    fn base_url(&self) -> String {
        self.base_url.clone()
    }

    fn requests(&self) -> Vec<(String, String)> {
        self.requests.lock().expect("request lock").clone()
    }
}

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> Result<(String, String)> {
    let mut buffer = vec![0; 8192];
    let read = socket.read(&mut buffer).await?;
    let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
    let body = request
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim_matches(char::from(0)).to_owned())
        .unwrap_or_default();
    Ok((request, body))
}

fn fixture_response(mode: FixtureMode, request: &str, body: &str) -> String {
    if request.starts_with("GET /.well-known/oauth-authorization-server") {
        return match mode {
            FixtureMode::IssuerMismatch => metadata_response("https://other.example", false),
            FixtureMode::HttpEndpointDowngrade => metadata_response("https://issuer.example", true),
            FixtureMode::MalformedJson => {
                http_response(200, "OK", format!("{{\"{RAW_BODY_SENTINEL}\":"))
            }
            _ => metadata_response("https://issuer.example", false),
        };
    }

    if request.starts_with("POST /device") {
        if body.contains("client_secret") || body.contains(CLIENT_SECRET_SENTINEL) {
            return http_response(
                400,
                "Bad Request",
                "secret-bearing config rejected".to_owned(),
            );
        }
        return http_response(
            200,
            "OK",
            serde_json::json!({
                "device_code": DEVICE_CODE_SENTINEL,
                "user_code": USER_CODE_SENTINEL,
                "verification_uri": "https://issuer.example/verify",
                "expires_in": 600,
                "interval": 5
            })
            .to_string(),
        );
    }

    if request.starts_with("POST /token") {
        return match mode {
            FixtureMode::AuthorizationPending => oauth_error("authorization_pending"),
            FixtureMode::SlowDown => oauth_error("slow_down"),
            FixtureMode::AccessDenied => oauth_error("access_denied"),
            FixtureMode::ExpiredToken => oauth_error("expired_token"),
            FixtureMode::MalformedJson => {
                http_response(200, "OK", format!("{{\"{RAW_BODY_SENTINEL}\":"))
            }
            FixtureMode::TokenSuccess | FixtureMode::Valid => http_response(
                200,
                "OK",
                serde_json::json!({
                    "access_token": ACCESS_TOKEN_SENTINEL,
                    "refresh_token": REFRESH_TOKEN_SENTINEL,
                    "expires_in": 3600,
                    "token_type": "Bearer"
                })
                .to_string(),
            ),
            FixtureMode::RefreshSuccess => http_response(
                200,
                "OK",
                serde_json::json!({
                    "access_token": ACCESS_TOKEN_M3_SENTINEL,
                    "refresh_token": "REFRESH_TOKEN_M3_REPLACEMENT_SENTINEL",
                    "expires_in": 3600
                })
                .to_string(),
            ),
            FixtureMode::RefreshInvalid => oauth_error("invalid_grant"),
            FixtureMode::PkceTokenSuccess => {
                if !body.contains("grant_type=authorization_code")
                    || !body.contains(PKCE_CODE_SENTINEL)
                    || !body.contains(PKCE_VERIFIER_SENTINEL)
                {
                    return oauth_error("invalid_request");
                }
                http_response(
                    200,
                    "OK",
                    serde_json::json!({
                        "access_token": ACCESS_TOKEN_SENTINEL,
                        "refresh_token": REFRESH_TOKEN_SENTINEL,
                        "expires_in": 3600,
                        "token_type": "Bearer"
                    })
                    .to_string(),
                )
            }
            FixtureMode::PkceInvalidGrant => oauth_error("invalid_grant"),
            _ => http_response(500, "Internal Server Error", "unexpected mode".to_owned()),
        };
    }

    if request.starts_with("POST /revoke") {
        return match mode {
            FixtureMode::RevokeTransportFailure => String::new(),
            _ => http_response(200, "OK", "{}".to_owned()),
        };
    }

    http_response(404, "Not Found", anyhow!("not found").to_string())
}

fn metadata_response(issuer: &str, downgrade_device_endpoint: bool) -> String {
    let device = if downgrade_device_endpoint {
        "http://issuer.example/device"
    } else {
        "https://issuer.example/device"
    };
    http_response(
        200,
        "OK",
        serde_json::json!({
            "issuer": issuer,
            "authorization_endpoint": "https://issuer.example/authorize",
            "device_authorization_endpoint": device,
            "token_endpoint": "https://issuer.example/token"
        })
        .to_string(),
    )
}

fn oauth_error(code: &str) -> String {
    http_response(
        400,
        "Bad Request",
        serde_json::json!({ "error": code }).to_string(),
    )
}

fn http_response(status: u16, reason: &str, body: String) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
