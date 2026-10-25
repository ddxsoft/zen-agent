//! Pinned HTTPS JWKS and access-token verification. No bearer or payload logging.
use async_trait::async_trait;
use jsonwebtoken::{
    decode, decode_header,
    jwk::{Jwk, JwkSet},
    Algorithm, DecodingKey, Validation,
};
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use tokio::sync::Mutex;
use zen_agent_domain::mobile_access::{
    AccessError, AccessResult, AuthenticatedPrincipal, OwnerKey,
};
use zen_agent_ports::mobile_access::{IdentityVerifierPort, OwnerStatusPort};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OidcConfig {
    pub issuer: String,
    pub audience: String,
    pub jwks_url: String,
    pub subject: String,
    pub instance_id: String,
    pub member_file: PathBuf,
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    issuer: String,
    subject: String,
    instance_id: String,
    enabled: bool,
}
#[derive(Deserialize)]
struct Claims {
    sub: String,
    exp: i64,
    iat: i64,
    #[serde(default)]
    typ: Option<String>,
}
#[derive(Default)]
struct Cache {
    keys: Option<JwkSet>,
    loaded: Option<Instant>,
    unknown_refresh: Option<Instant>,
    failure: Option<Instant>,
}
pub struct OidcVerifier {
    config: OidcConfig,
    owner: OwnerKey,
    client: reqwest::Client,
    cache: Mutex<Cache>,
}
fn invalid() -> AccessError {
    AccessError::new("invalid_token", 401, false)
}
fn configuration() -> AccessError {
    AccessError::new("invalid_identity_configuration", 503, false)
}
fn bounded_file(path: &std::path::Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}
pub fn extract_bearer<'a>(values: &[&'a str]) -> AccessResult<&'a str> {
    if values.len() != 1 || values[0].len() > 8192 {
        return Err(invalid());
    }
    let token = values[0].strip_prefix("Bearer ").ok_or_else(invalid)?;
    if token.is_empty() || !token.is_ascii() || token.bytes().any(|b| b <= 32 || b == 127) {
        return Err(invalid());
    }
    Ok(token)
}
impl OidcVerifier {
    pub fn new(config: OidcConfig) -> AccessResult<Self> {
        for raw in [&config.issuer, &config.jwks_url] {
            let url = reqwest::Url::parse(raw).map_err(|_| configuration())?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err(configuration());
            }
        }
        if config.audience.trim().is_empty() {
            return Err(configuration());
        }
        let owner = OwnerKey::new(
            config.issuer.clone(),
            config.subject.clone(),
            config.instance_id.clone(),
        )
        .map_err(|_| configuration())?;
        let mut builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5));
        if let Some(path) = &config.ca_file {
            let bytes = bounded_file(path, 65536).map_err(|_| configuration())?;
            let cert = reqwest::Certificate::from_der(&bytes)
                .or_else(|_| reqwest::Certificate::from_pem(&bytes))
                .map_err(|_| configuration())?;
            builder = builder.add_root_certificate(cert);
        }
        let client = builder.build().map_err(|_| configuration())?;
        Ok(Self {
            config,
            owner,
            client,
            cache: Mutex::new(Cache::default()),
        })
    }
    async fn fetch(&self) -> AccessResult<JwkSet> {
        let mut response = self
            .client
            .get(&self.config.jwks_url)
            .send()
            .await
            .map_err(|_| AccessError::unavailable())?;
        if !response.status().is_success() || response.content_length().is_some_and(|n| n > 65536) {
            return Err(AccessError::unavailable());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| AccessError::unavailable())?
        {
            if bytes.len() + chunk.len() > 65536 {
                return Err(AccessError::unavailable());
            }
            bytes.extend_from_slice(&chunk);
        }
        let keys: JwkSet =
            serde_json::from_slice(&bytes).map_err(|_| AccessError::unavailable())?;
        if keys.keys.is_empty() || keys.keys.len() > 64 {
            return Err(AccessError::unavailable());
        }
        let mut ids = BTreeSet::new();
        for key in &keys.keys {
            let kid = key
                .common
                .key_id
                .as_deref()
                .ok_or_else(AccessError::unavailable)?;
            if kid.is_empty() || kid.len() > 128 || !ids.insert(kid.to_owned()) {
                return Err(AccessError::unavailable());
            }
        }
        Ok(keys)
    }
    async fn key(&self, kid: &str) -> AccessResult<Jwk> {
        let mut cache = self.cache.lock().await;
        let stale = cache
            .loaded
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
        let mut refreshed = false;
        if stale {
            if cache
                .failure
                .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
            {
                return Err(AccessError::unavailable());
            }
            match self.fetch().await {
                Ok(keys) => {
                    cache.keys = Some(keys);
                    cache.loaded = Some(Instant::now());
                    cache.failure = None;
                    refreshed = true;
                }
                Err(error) => {
                    cache.failure = Some(Instant::now());
                    return Err(error);
                }
            }
        }
        if let Some(key) = cache.keys.as_ref().and_then(|keys| keys.find(kid)) {
            return Ok(key.clone());
        }
        if !refreshed
            && cache
                .unknown_refresh
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(10))
        {
            cache.unknown_refresh = Some(Instant::now());
            match self.fetch().await {
                Ok(keys) => {
                    cache.keys = Some(keys);
                    cache.loaded = Some(Instant::now());
                }
                Err(error) => return Err(error),
            }
        }
        cache
            .keys
            .as_ref()
            .and_then(|keys| keys.find(kid))
            .cloned()
            .ok_or_else(invalid)
    }
}
#[async_trait]
impl OwnerStatusPort for OidcVerifier {
    async fn is_enabled(&self, owner: &OwnerKey) -> AccessResult<bool> {
        if owner != &self.owner {
            return Ok(false);
        }
        let row = bounded_file(&self.config.member_file, 16384)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Member>(&bytes).ok());
        Ok(row.is_some_and(|m| {
            m.enabled
                && m.issuer == owner.issuer()
                && m.subject == owner.subject()
                && m.instance_id == owner.instance_id()
        }))
    }
}
#[async_trait]
impl IdentityVerifierPort for OidcVerifier {
    async fn verify_bearer(&self, bearer: &str) -> AccessResult<AuthenticatedPrincipal> {
        if bearer.is_empty() || bearer.len() > 8192 {
            return Err(invalid());
        }
        let header = decode_header(bearer).map_err(|_| invalid())?;
        if header.alg != Algorithm::RS256
            || !matches!(
                header.typ.as_deref(),
                Some("at+jwt" | "application/at+jwt" | "JWT")
            )
        {
            return Err(invalid());
        }
        let kid = header
            .kid
            .as_deref()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(invalid)?;
        let jwk = self.key(kid).await?;
        let raw = serde_json::to_value(&jwk).map_err(|_| invalid())?;
        if raw["kty"] != "RSA"
            || raw.get("alg").is_some_and(|v| v != "RS256")
            || raw.get("use").is_some_and(|v| v != "sig")
        {
            return Err(invalid());
        }
        let key = DecodingKey::from_jwk(&jwk).map_err(|_| invalid())?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.leeway = 30;
        validation.validate_nbf = true;
        validation.set_issuer(&[&self.config.issuer]);
        validation.set_audience(&[&self.config.audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        let claims = decode::<Claims>(bearer, &key, &validation)
            .map_err(|_| invalid())?
            .claims;
        if header.typ.as_deref() == Some("JWT") && claims.typ.as_deref() != Some("Bearer") {
            return Err(invalid());
        }
        let now = OffsetDateTime::now_utc().unix_timestamp();
        if claims.sub != self.config.subject
            || claims.sub.trim().is_empty()
            || claims.iat > now + 30
            || claims.iat < 0
            || claims.exp <= claims.iat
        {
            return Err(invalid());
        }
        if !self.is_enabled(&self.owner).await? {
            return Err(AccessError::new("member_disabled", 403, false));
        }
        let valid_until = OffsetDateTime::from_unix_timestamp(claims.exp)
            .map_err(|_| invalid())?
            .checked_add(time::Duration::seconds(30))
            .ok_or_else(invalid)?;
        Ok(AuthenticatedPrincipal {
            owner: self.owner.clone(),
            valid_until,
        })
    }
}
