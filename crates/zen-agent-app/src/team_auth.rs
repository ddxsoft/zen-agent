//! One device-login state machine and opaque Zen credentials; no OwnerKey dependency.
use crate::team_iam::TeamIdentityService;
use anyhow::{ensure, Result};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use zen_agent_domain::{ActorContext, ExecutionOrigin, UserId};
use zen_agent_ports::{
    IdentityProviderPort, StoredLoginPoll, TeamApiToken, TeamIdentityStorePort, TeamLoginRequest,
    TeamLoginStorePort,
};

pub struct DeviceLogin {
    pub device_secret: String,
    pub user_code: String,
    pub expires_in: u32,
    pub interval: u32,
}
pub struct BrowserBinding {
    pub cookie: String,
    pub csrf: String,
}
pub enum LoginPoll {
    Pending,
    SlowDown,
    Token {
        token: String,
        user_id: UserId,
        expires_in: u32,
    },
}
pub struct TeamAuthService {
    store: Arc<dyn TeamLoginStorePort>,
    members: Arc<dyn TeamIdentityStorePort>,
    provider: Option<Arc<dyn IdentityProviderPort>>,
    browser_key: [u8; 32],
}
pub fn credential_hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn random_secret() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("team.auth.random_failed"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}
impl TeamAuthService {
    pub async fn new(
        store: Arc<dyn TeamLoginStorePort>,
        members: Arc<dyn TeamIdentityStorePort>,
        provider: Option<Arc<dyn IdentityProviderPort>>,
    ) -> Result<Self> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|_| anyhow::anyhow!("team.auth.random_failed"))?;
        store.invalidate_login_requests().await?;
        Ok(Self {
            store,
            members,
            provider,
            browser_key: key,
        })
    }
    pub fn has_oauth_provider(&self) -> bool {
        self.provider.is_some()
    }
    pub async fn start(&self, kind: &str, label: &str) -> Result<DeviceLogin> {
        ensure!(self.provider.is_some(), "team.login.not_configured");
        ensure!(
            matches!(kind, "cli" | "tui" | "acp" | "web")
                && label.len() <= 128
                && !label.chars().any(char::is_control),
            "team.login.invalid_input"
        );
        for _ in 0..4 {
            let device = random_secret()?;
            let code = random_secret()?[..10].to_uppercase();
            let request = TeamLoginRequest {
                device_hash: credential_hash(&device),
                user_code_hash: credential_hash(&code),
                expires_at: now() + 300,
                device_kind: kind.into(),
                label: label.into(),
            };
            if self.store.insert_login(&request, now()).await? {
                return Ok(DeviceLogin {
                    device_secret: device,
                    user_code: code,
                    expires_in: 300,
                    interval: 5,
                });
            }
        }
        anyhow::bail!("team.login.unavailable")
    }
    fn csrf(&self, cookie: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.browser_key).expect("fixed key");
        mac.update(cookie.as_bytes());
        mac
    }
    pub fn browser_binding(&self) -> Result<BrowserBinding> {
        let cookie = random_secret()?;
        let csrf = self
            .csrf(&cookie)
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(BrowserBinding { cookie, csrf })
    }
    /// Double-submit check: the CSRF value must be the server MAC of this browser cookie.
    pub fn verify_browser(&self, csrf: &str, cookie: &str) -> Result<()> {
        ensure!(
            cookie.len() == 64 && csrf.len() == 64 && csrf.bytes().all(|b| b.is_ascii_hexdigit()),
            "team.login.invalid_browser"
        );
        let bytes = (0..32)
            .map(|i| u8::from_str_radix(&csrf[2 * i..2 * i + 2], 16))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| anyhow::anyhow!("team.login.invalid_browser"))?;
        self.csrf(cookie)
            .verify_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("team.login.invalid_browser"))
    }
    /// Device details for informed consent. Binds nothing and consumes nothing.
    pub async fn device_summary(&self, code: &str) -> Result<zen_agent_ports::LoginRequestSummary> {
        ensure!(
            code.len() == 10 && code.bytes().all(|b| b.is_ascii_hexdigit()),
            "team.login.invalid_code"
        );
        self.store
            .login_request_summary(&credential_hash(&code.to_ascii_uppercase()), now())
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.login.invalid_code"))
    }
    pub async fn begin_oauth(&self, code: &str, csrf: &str, cookie: &str) -> Result<String> {
        self.verify_browser(csrf, cookie)?;
        ensure!(
            code.len() == 10 && code.bytes().all(|b| b.is_ascii_hexdigit()),
            "team.login.invalid_code"
        );
        let state = random_secret()?;
        let provider = self
            .provider
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("team.login.not_configured"))?;
        let url = provider.authorization_url(&state)?;
        self.store
            .bind_login(
                &credential_hash(&code.to_ascii_uppercase()),
                &credential_hash(&state),
                &credential_hash(cookie),
                now(),
            )
            .await?;
        Ok(url)
    }
    pub async fn callback(&self, state: &str, cookie: &str, code: &str) -> Result<()> {
        ensure!(
            state.len() == 64 && cookie.len() == 64,
            "team.login.invalid_state"
        );
        let device = self
            .store
            .consume_oauth_state(&credential_hash(state), &credential_hash(cookie), now())
            .await?;
        let identity = self
            .provider
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("team.login.not_configured"))?
            .exchange_code(code)
            .await?;
        let user = TeamIdentityService::new(self.members.clone())
            .resolve_enabled(&identity)
            .await?;
        self.store.confirm_login(&device, user.user_id, now()).await
    }
    pub async fn poll(&self, device: &str) -> Result<LoginPoll> {
        ensure!(
            device.len() == 64 && device.bytes().all(|b| b.is_ascii_hexdigit()),
            "team.login.invalid_request"
        );
        let token = format!("zen_{}", random_secret()?);
        let record = TeamApiToken {
            token_hash: credential_hash(&token),
            expires_at: now() + 30 * 86400,
        };
        Ok(
            match self
                .store
                .poll_login(&credential_hash(device), &record, now())
                .await?
            {
                StoredLoginPoll::Pending => LoginPoll::Pending,
                StoredLoginPoll::SlowDown => LoginPoll::SlowDown,
                StoredLoginPoll::Issued(user_id) => LoginPoll::Token {
                    token,
                    user_id,
                    expires_in: 30 * 86400,
                },
            },
        )
    }
    pub async fn authenticate(&self, token: &str, origin: ExecutionOrigin) -> Result<ActorContext> {
        ensure!(
            token.len() == 68
                && token.starts_with("zen_")
                && token[4..].bytes().all(|b| b.is_ascii_hexdigit()),
            "team.auth.invalid_token"
        );
        let id = self
            .store
            .token_user(&credential_hash(token), now())
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.auth.invalid_token"))?;
        let user = self
            .members
            .get_user(&id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("team.auth.invalid_token"))?;
        ensure!(
            user.enabled && user.user_id != UserId::local_single_user(),
            "team.auth.invalid_token"
        );
        Ok(ActorContext::from_verified(&user, origin))
    }
    pub async fn revoke(&self, token: &str) -> Result<()> {
        self.authenticate(token, ExecutionOrigin::RemoteHttp)
            .await?;
        self.store
            .revoke_token(&credential_hash(token), now())
            .await
    }
}
