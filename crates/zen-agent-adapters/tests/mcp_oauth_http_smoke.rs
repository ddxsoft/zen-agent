use anyhow::{anyhow, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zen_agent_adapters::McpOAuthHttpClient;
use zen_agent_domain::{
    McpOAuthGrantPolicy, McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput,
};
use zen_agent_ports::McpOAuthDevicePollOutcome;

const METADATA_DIGEST: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const DEVICE_CODE_SENTINEL: &str = "DEVICE_CODE_M2_FINAL_SENTINEL";
const USER_CODE_SENTINEL: &str = "USER_CODE_M2_FINAL_SENTINEL";
const ACCESS_TOKEN_SENTINEL: &str = "ACCESS_TOKEN_M2_FINAL_SENTINEL";
const REFRESH_TOKEN_SENTINEL: &str = "REFRESH_TOKEN_M2_FINAL_SENTINEL";
const CLIENT_SECRET_SENTINEL: &str = "CLIENT_SECRET_M2_FINAL_SENTINEL";
const RAW_BODY_SENTINEL: &str = "RAW_BODY_M2_FINAL_SENTINEL";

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
    assert_eq!(
        start.device_code().expose_secret(),
        DEVICE_CODE_SENTINEL
    );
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

fn metadata() -> Result<zen_agent_domain::McpOAuthMetadata> {
    zen_agent_domain::McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: None,
    })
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
    AccessDenied,
    ExpiredToken,
}

struct OAuthFixture {
    base_url: String,
}

impl OAuthFixture {
    async fn spawn(mode: FixtureMode) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let response = match read_http_request(&mut socket).await {
                        Ok((request, body)) => fixture_response(mode, &request, &body),
                        Err(error) => http_response(400, "Bad Request", error.to_string()),
                    };
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        Ok(Self {
            base_url: format!("http://{addr}"),
        })
    }

    fn base_url(&self) -> String {
        self.base_url.clone()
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
            _ => http_response(500, "Internal Server Error", "unexpected mode".to_owned()),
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
