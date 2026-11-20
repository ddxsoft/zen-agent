//! Device login and endpoint-scoped credentials shared by CLI, TUI and ACP.
use crate::{connect, ClientError};
use anyhow::{anyhow, Result as AnyResult};
use async_trait::async_trait;
use futures::future::BoxFuture;
use http::{Request, Response};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fmt,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use tonic::{body::BoxBody, transport::Channel, Status};
use tower::{Service, ServiceExt};
use zen_agent_proto::control::{
    team_auth_control_client::TeamAuthControlClient, PollDeviceLoginRequest,
    RevokeCurrentTokenRequest, StartDeviceLoginRequest, TeamWhoAmIRequest,
};

const PROTECTED_SECRET_SERVICE: &str = "zen-agent.mcp-oauth.v1";

#[async_trait]
pub trait ProtectedSecretBackend: Clone + Send + Sync + 'static {
    async fn set_secret(&self, account: &str, secret: &str) -> AnyResult<()>;
    async fn get_secret(&self, account: &str) -> AnyResult<Option<String>>;
    async fn delete_secret(&self, account: &str) -> AnyResult<()>;
}

#[derive(Clone, Default)]
pub struct InMemoryProtectedSecretBackend {
    secrets: Arc<Mutex<BTreeMap<String, String>>>,
}

impl fmt::Debug for InMemoryProtectedSecretBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InMemoryProtectedSecretBackend")
            .field(
                "secret_count",
                &self
                    .secrets
                    .lock()
                    .map(|secrets| secrets.len())
                    .unwrap_or(0),
            )
            .finish()
    }
}

#[async_trait]
impl ProtectedSecretBackend for InMemoryProtectedSecretBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> AnyResult<()> {
        self.secrets
            .lock()
            .expect("protected secret backend lock poisoned")
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    async fn get_secret(&self, account: &str) -> AnyResult<Option<String>> {
        Ok(self
            .secrets
            .lock()
            .expect("protected secret backend lock poisoned")
            .get(account)
            .cloned())
    }

    async fn delete_secret(&self, account: &str) -> AnyResult<()> {
        self.secrets
            .lock()
            .expect("protected secret backend lock poisoned")
            .remove(account);
        Ok(())
    }
}

#[derive(Clone, Debug, Default)]
pub struct KeyringProtectedSecretBackend;

#[async_trait]
impl ProtectedSecretBackend for KeyringProtectedSecretBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> AnyResult<()> {
        let entry = keyring_entry(account)?;
        entry.set_password(secret).map_err(setup_needed_error)?;
        Ok(())
    }

    async fn get_secret(&self, account: &str) -> AnyResult<Option<String>> {
        let entry = keyring_entry(account)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(error) if is_missing_secret(&error) => Ok(None),
            Err(error) => Err(setup_needed_error(error)),
        }
    }

    async fn delete_secret(&self, account: &str) -> AnyResult<()> {
        let entry = keyring_entry(account)?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            Err(error) if is_missing_secret(&error) => Ok(()),
            Err(error) => Err(setup_needed_error(error)),
        }
    }
}

fn keyring_entry(account: &str) -> AnyResult<keyring::Entry> {
    keyring::Entry::new(PROTECTED_SECRET_SERVICE, account).map_err(setup_needed_error)
}

fn is_missing_secret(error: &keyring::Error) -> bool {
    matches!(error, keyring::Error::NoEntry)
}

fn setup_needed_error(error: keyring::Error) -> anyhow::Error {
    anyhow!("credential.setup_needed: protected credential backend unavailable ({error})")
}

pub const LOGIN_HINT: &str =
    "authentication required; run zen --endpoint <service-address> auth login, then retry";
const STORAGE_HINT: &str =
    "credential.setup_needed: system protected credential storage unavailable";

fn failure(code: &str, message: &str) -> ClientError {
    ClientError::RpcFailed {
        code: code.into(),
        message: message.into(),
    }
}
fn scope(endpoint: &str) -> Result<(String, bool), ClientError> {
    let invalid = || ClientError::InvalidEndpoint {
        endpoint: "[service address]".into(),
        reason: "use an http(s) origin without credentials, path, query or fragment".into(),
    };
    let url = url::Url::parse(endpoint).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    let host = url.host_str().unwrap();
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    let safe = url.scheme() == "https" || loopback;
    let origin = url.origin().ascii_serialization();
    Ok((
        format!("team-api:v1:{:x}", Sha256::digest(origin.as_bytes())),
        safe,
    ))
}
fn valid_token(token: &str) -> bool {
    token.len() == 68
        && token.starts_with("zen_")
        && token.as_bytes()[4..].iter().all(u8::is_ascii_hexdigit)
}

/// Resolves current credentials for every request, including previously cached channels.
#[derive(Clone)]
pub struct AuthenticatedChannel<B = KeyringProtectedSecretBackend> {
    inner: Channel,
    backend: B,
    account: String,
    secure: bool,
}
impl<B> fmt::Debug for AuthenticatedChannel<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthenticatedChannel")
            .finish_non_exhaustive()
    }
}
impl<B: ProtectedSecretBackend> AuthenticatedChannel<B> {
    pub(crate) fn new(inner: Channel, endpoint: &str, backend: B) -> Result<Self, ClientError> {
        let (account, secure) = scope(endpoint)?;
        Ok(Self {
            inner,
            backend,
            account,
            secure,
        })
    }
}
impl<B: ProtectedSecretBackend> Service<Request<BoxBody>> for AuthenticatedChannel<B> {
    type Response = Response<BoxBody>;
    type Error = Box<dyn std::error::Error + Send + Sync>;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, mut request: Request<BoxBody>) -> Self::Future {
        let inner = self.inner.clone();
        let backend = self.backend.clone();
        let account = self.account.clone();
        let secure = self.secure;
        Box::pin(async move {
            // Never forward caller-supplied bearer metadata or silently retry anonymously.
            request.headers_mut().remove(http::header::AUTHORIZATION);
            match backend.get_secret(&account).await {
                Ok(Some(token)) if valid_token(&token) && secure => {
                    let mut value = http::HeaderValue::from_str(&format!("Bearer {token}"))
                        .expect("validated token");
                    value.set_sensitive(true);
                    request
                        .headers_mut()
                        .insert(http::header::AUTHORIZATION, value);
                }
                Ok(Some(_)) => {
                    return Ok(Status::unauthenticated(
                        "stored credential invalid or endpoint requires HTTPS; run zen auth login",
                    )
                    .into_http())
                }
                Ok(None) => {} // Explicit local-dev endpoints may operate without a credential.
                Err(_) => return Ok(Status::failed_precondition(STORAGE_HINT).into_http()),
            }
            inner.oneshot(request).await.map_err(Into::into)
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceLoginInfo {
    pub verification_uri: String,
    pub user_code: String,
    pub expires_in: u32,
}
#[derive(Debug, Clone, Serialize)]
pub struct AuthIdentity {
    pub user_id: String,
    pub display_name: String,
    pub org_role: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct LogoutOutcome {
    pub revoked: bool,
    pub warning: Option<String>,
}
#[derive(Clone)]
pub struct TeamAuthClient<B = KeyringProtectedSecretBackend> {
    endpoint: String,
    account: String,
    backend: B,
}
impl<B> fmt::Debug for TeamAuthClient<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TeamAuthClient").finish_non_exhaustive()
    }
}
impl TeamAuthClient {
    pub fn new(endpoint: impl Into<String>) -> Result<Self, ClientError> {
        Self::with_backend(endpoint, KeyringProtectedSecretBackend)
    }
}
impl<B: ProtectedSecretBackend> TeamAuthClient<B> {
    pub(crate) async fn http_token(&self) -> Result<String, ClientError> {
        match self.backend.get_secret(&self.account).await {
            Ok(Some(token)) if valid_token(&token) => Ok(token),
            Ok(_) => Err(failure("UNAUTHENTICATED", LOGIN_HINT)),
            Err(_) => Err(failure("FAILED_PRECONDITION", STORAGE_HINT)),
        }
    }
    pub fn with_backend(endpoint: impl Into<String>, backend: B) -> Result<Self, ClientError> {
        let endpoint = endpoint.into();
        let (account, secure) = scope(&endpoint)?;
        if !secure {
            return Err(failure(
                "FAILED_PRECONDITION",
                "device login requires HTTPS; HTTP is allowed only on loopback",
            ));
        }
        Ok(Self {
            endpoint,
            account,
            backend,
        })
    }
    pub async fn channel(&self) -> Result<AuthenticatedChannel<B>, ClientError> {
        let raw =
            connect::raw_connect_channel_with_policy(&self.endpoint, Default::default()).await?;
        AuthenticatedChannel::new(raw, &self.endpoint, self.backend.clone())
    }
    pub async fn status(&self) -> Result<AuthIdentity, ClientError> {
        let reply = TeamAuthControlClient::new(self.channel().await?)
            .who_am_i(TeamWhoAmIRequest {})
            .await
            .map_err(connect::map_status)?
            .into_inner();
        Ok(AuthIdentity {
            user_id: reply.user_id,
            display_name: reply.display_name,
            org_role: reply.org_role,
        })
    }
    pub async fn login(
        &self,
        device_kind: &str,
        label: &str,
        cancellation: &CancellationToken,
        on_started: impl FnOnce(&DeviceLoginInfo),
    ) -> Result<AuthIdentity, ClientError> {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => Err(failure("CANCELLED", "device login cancelled")),
            result = tokio::time::timeout(Duration::from_secs(300), self.login_inner(device_kind, label, on_started)) => result.unwrap_or_else(|_| Err(failure("DEADLINE_EXCEEDED", "device login expired; run zen auth login again"))),
        }
    }
    async fn login_inner(
        &self,
        device_kind: &str,
        label: &str,
        on_started: impl FnOnce(&DeviceLoginInfo),
    ) -> Result<AuthIdentity, ClientError> {
        let raw =
            connect::raw_connect_channel_with_policy(&self.endpoint, Default::default()).await?;
        let mut client = TeamAuthControlClient::new(raw);
        let start = client.start_device_login(StartDeviceLoginRequest { device_kind: device_kind.into(), label: label.into() }).await.map_err(|status| {
            if matches!(status.message(), "login_not_configured" | "login_unavailable") { failure("FAILED_PRECONDITION", "login is not configured; ask the administrator to enable the Feishu login profile and restart the service") } else { connect::map_status(status) }
        })?.into_inner();
        let url = url::Url::parse(&start.verification_uri)
            .map_err(|_| failure("DATA_LOSS", "invalid device verification URL"))?;
        let safe_url = scope(&url.origin().ascii_serialization()).is_ok_and(|(_, safe)| safe);
        if !safe_url
            || !url.username().is_empty()
            || url.password().is_some()
            || start.user_code.chars().any(char::is_control)
            || start.user_code.is_empty()
            || start.user_code.len() > 128
            || start.device_secret.is_empty()
            || start.expires_in == 0
        {
            return Err(failure("DATA_LOSS", "invalid device login response"));
        }
        let info = DeviceLoginInfo {
            verification_uri: start.verification_uri,
            user_code: start.user_code,
            expires_in: start.expires_in.min(300),
        };
        on_started(&info);
        let mut interval = Duration::from_secs(u64::from(start.interval.max(1)));
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(u64::from(info.expires_in));
        tokio::time::timeout_at(deadline, async {
            loop {
                tokio::time::sleep(interval).await;
                let reply = client
                    .poll_device_login(PollDeviceLoginRequest {
                        device_secret: start.device_secret.clone(),
                    })
                    .await
                    .map_err(connect::map_status)?
                    .into_inner();
                match reply.status.as_str() {
                    "authorization_pending" => {}
                    "slow_down" => interval = interval.saturating_add(Duration::from_secs(5)),
                    "complete" if valid_token(&reply.token) && reply.expires_in > 0 => {
                        self.backend
                            .set_secret(&self.account, &reply.token)
                            .await
                            .map_err(|_| failure("FAILED_PRECONDITION", STORAGE_HINT))?;
                        return self.status().await;
                    }
                    "expired" | "expired_token" => {
                        return Err(failure(
                            "DEADLINE_EXCEEDED",
                            "device login expired; run zen auth login again",
                        ))
                    }
                    "denied" | "access_denied" => {
                        return Err(failure("PERMISSION_DENIED", "device login denied"))
                    }
                    _ => return Err(failure("DATA_LOSS", "invalid device login response")),
                }
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(failure(
                "DEADLINE_EXCEEDED",
                "device login expired; run zen auth login again",
            ))
        })
    }
    pub async fn logout(&self) -> Result<LogoutOutcome, ClientError> {
        let token = self.backend.get_secret(&self.account).await;
        // Clear before network I/O so an unreachable service or cancellation cannot retain it.
        self.backend
            .delete_secret(&self.account)
            .await
            .map_err(|_| {
                failure(
                    "FAILED_PRECONDITION",
                    "could not clear local protected credential; retry zen auth logout",
                )
            })?;
        if matches!(&token, Ok(None)) {
            return Ok(LogoutOutcome {
                revoked: false,
                warning: None,
            });
        }
        let revoke = tokio::time::timeout(Duration::from_secs(10), async {
            let token = token
                .map_err(|_| failure("FAILED_PRECONDITION", STORAGE_HINT))?
                .filter(|token| valid_token(token))
                .ok_or_else(|| failure("UNAUTHENTICATED", LOGIN_HINT))?;
            let raw = connect::raw_connect_channel_with_policy(&self.endpoint, Default::default())
                .await?;
            let mut request = tonic::Request::new(RevokeCurrentTokenRequest {});
            let mut value = format!("Bearer {token}")
                .parse::<tonic::metadata::MetadataValue<tonic::metadata::Ascii>>()
                .expect("validated token");
            value.set_sensitive(true);
            request.metadata_mut().insert("authorization", value);
            TeamAuthControlClient::new(raw)
                .revoke_current_token(request)
                .await
                .map_err(connect::map_status)?;
            Ok::<(), ClientError>(())
        })
        .await;
        let revoked = matches!(revoke, Ok(Ok(())));
        Ok(LogoutOutcome { revoked, warning: (!revoked).then(|| "local credential cleared; server revocation was not confirmed (the token may remain valid until expiry); contact the administrator".into()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[derive(Clone, Default)]
    struct UnavailableSecretBackend;

    #[async_trait]
    impl ProtectedSecretBackend for UnavailableSecretBackend {
        async fn set_secret(&self, _account: &str, _secret: &str) -> AnyResult<()> {
            Err(anyhow!("credential.setup_needed: backend unavailable"))
        }

        async fn get_secret(&self, _account: &str) -> AnyResult<Option<String>> {
            Err(anyhow!("credential.setup_needed: backend unavailable"))
        }

        async fn delete_secret(&self, _account: &str) -> AnyResult<()> {
            Err(anyhow!("credential.setup_needed: backend unavailable"))
        }
    }

    #[test]
    fn keyring_error_mapping_preserves_missing_entry_and_setup_needed_contract() {
        assert_eq!(PROTECTED_SECRET_SERVICE, "zen-agent.mcp-oauth.v1");
        assert!(is_missing_secret(&keyring::Error::NoEntry));
        let unavailable = keyring::Error::NoStorageAccess(Box::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "keyring locked",
        )));
        assert!(!is_missing_secret(&unavailable));
        let rendered = setup_needed_error(unavailable).to_string();
        assert!(rendered.contains("credential.setup_needed"));
    }

    #[tokio::test]
    async fn unavailable_backend_fails_closed_for_http_token_logout_and_channel() {
        let endpoint = "http://127.0.0.1:50051";
        let auth =
            TeamAuthClient::with_backend(endpoint, UnavailableSecretBackend).expect("client");

        let token_err = auth
            .http_token()
            .await
            .expect_err("unavailable backend must fail http_token");
        assert!(matches!(
            &token_err,
            ClientError::RpcFailed { code, message }
                if code == "FAILED_PRECONDITION" && message.contains("credential.setup_needed")
        ));

        let logout_err = auth
            .logout()
            .await
            .expect_err("unavailable backend must fail logout");
        assert!(matches!(
            &logout_err,
            ClientError::RpcFailed { code, message }
                if code == "FAILED_PRECONDITION"
                    && message.contains("could not clear local protected credential")
        ));

        let raw = tonic::transport::Endpoint::from_static("http://127.0.0.1:50051").connect_lazy();
        let mut channel =
            AuthenticatedChannel::new(raw, endpoint, UnavailableSecretBackend).expect("channel");
        let response = channel
            .call(Request::new(tonic::body::empty_body()))
            .await
            .expect("channel maps storage failure to gRPC status");
        assert_eq!(
            response
                .headers()
                .get("grpc-status")
                .and_then(|value| value.to_str().ok()),
            Some("9") // tonic::Code::FailedPrecondition
        );
        let grpc_message = response
            .headers()
            .get("grpc-message")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        assert!(
            grpc_message.contains("credential.setup_needed"),
            "unexpected grpc-message: {grpc_message}"
        );
    }

    #[tokio::test]
    async fn team_auth_handles_missing_and_invalid_stored_credentials_without_secret_leak() {
        let backend = InMemoryProtectedSecretBackend::default();
        let endpoint = "http://127.0.0.1:50051";
        let auth = TeamAuthClient::with_backend(endpoint, backend.clone()).expect("client");

        // 1. Missing credential -> UNAUTHENTICATED with LOGIN_HINT, logout succeeds cleanly
        let missing_err = auth.http_token().await.expect_err("missing token fails");
        assert!(
            matches!(
                &missing_err,
                ClientError::RpcFailed { code, message }
                    if code == "UNAUTHENTICATED" && message == LOGIN_HINT
            ),
            "unexpected missing error: {missing_err:?}"
        );
        let logout = auth.logout().await.expect("logout with missing secret ok");
        assert!(!logout.revoked);
        assert!(logout.warning.is_none());

        // 2. Stored malformed credential -> rejected without leaking stored value
        let sentinel = "malformed_secret_sentinel_value";
        let (account, _) = scope(endpoint).expect("scope");
        backend
            .set_secret(&account, sentinel)
            .await
            .expect("store malformed secret");
        let debug_str = format!("{backend:?}");
        assert!(
            !debug_str.contains(sentinel),
            "backend debug must not leak stored secret"
        );
        let invalid_err = auth.http_token().await.expect_err("invalid token fails");
        assert!(
            matches!(
                &invalid_err,
                ClientError::RpcFailed { code, message }
                    if code == "UNAUTHENTICATED" && !message.contains(sentinel)
            ),
            "unexpected invalid error: {invalid_err:?}"
        );
    }

    #[test]
    fn client_and_adapters_secrets_boundary_contracts() {
        let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace_root = crate_root.join("../..");

        let client_manifest =
            fs::read_to_string(crate_root.join("Cargo.toml")).expect("read client Cargo.toml");
        assert!(
            !client_manifest.contains("zen-agent-adapters"),
            "zen-agent-client Cargo.toml must not depend on zen-agent-adapters"
        );

        let adapters_manifest =
            fs::read_to_string(workspace_root.join("crates/zen-agent-adapters/Cargo.toml"))
                .expect("read adapters Cargo.toml");
        let protected_secrets_line = adapters_manifest
            .lines()
            .find(|line| line.trim_start().starts_with("protected-secrets ="))
            .expect("protected-secrets feature definition");
        assert!(
            !protected_secrets_line.contains("zen-agent-domain"),
            "adapters protected-secrets feature must not pull zen-agent-domain"
        );
        assert!(
            !protected_secrets_line.contains("zen-agent-ports"),
            "adapters protected-secrets feature must not pull zen-agent-ports"
        );
        assert!(
            adapters_manifest.contains(
                "zen-agent-sandbox-protocol = { path = \"../zen-agent-sandbox-protocol\", optional = true }"
            ),
            "adapters zen-agent-sandbox-protocol must be optional"
        );
        assert!(
            adapters_manifest.contains("windows-sys = { version = \"0.61.2\", optional = true"),
            "adapters windows-sys must be optional"
        );

        let (adapters_normal, _) = adapters_manifest
            .split_once("[dev-dependencies]")
            .expect("adapters dev-dependencies");
        assert!(
            !adapters_normal.contains("zen-agent-client"),
            "zen-agent-adapters must not depend on zen-agent-client"
        );

        let service_manifest =
            fs::read_to_string(workspace_root.join("bins/zen-agent-service/Cargo.toml"))
                .expect("read service Cargo.toml");
        let (service_normal, _) = service_manifest
            .split_once("[dev-dependencies]")
            .expect("service dev-dependencies");
        assert!(
            !service_normal.contains("zen-agent-client"),
            "zen-agent-service normal dependencies must not depend on zen-agent-client"
        );
    }
}
