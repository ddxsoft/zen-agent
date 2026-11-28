use anyhow::{anyhow, ensure, Result};
use async_trait::async_trait;
use reqwest::Url;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId,
    McpOAuthDeviceAuthorizationJobState, McpOAuthMetadata, McpOAuthMetadataInput,
    McpOAuthRegistration, McpOAuthTokenMaterial, McpServerId, WorkspaceId,
};
use zen_agent_ports::{
    McpOAuthAuthorizationWorkflowPort, McpOAuthDeviceAuthorizationStart,
    McpOAuthDeviceAuthorizationStartRequest, McpOAuthDevicePollOutcome, McpOAuthDevicePollRequest,
    McpOAuthMetadataDiscoveryRequest, McpOAuthPkceAuthorizationUrlRequest,
    McpOAuthPkceAuthorizationUrlStart, McpOAuthPkceTokenExchangeOutcome,
    McpOAuthPkceTokenExchangeRequest, McpOAuthRefreshOutcome, McpOAuthRefreshRequest,
    McpOAuthRefreshToken, McpOAuthRevokeOutcome, McpOAuthRevokeRequest,
};

const METADATA_INVALID: &str = "mcp.authorization.metadata_invalid";

fn token_expiry(seconds: Option<i64>) -> Result<Option<OffsetDateTime>> {
    seconds
        .map(|seconds| {
            ensure!(seconds > 0, "mcp.authorization.token_expiry_invalid");
            OffsetDateTime::now_utc()
                .checked_add(time::Duration::seconds(seconds))
                .ok_or_else(|| anyhow!("mcp.authorization.token_expiry_invalid"))
        })
        .transpose()
}

#[cfg(test)]
mod expiry_tests {
    use super::*;
    #[test]
    fn expiry_rejects_nonpositive_and_overflowing_provider_lifetimes() {
        for seconds in [0, -1, i64::MAX] {
            assert!(token_expiry(Some(seconds)).is_err());
        }
        assert!(token_expiry(Some(1)).unwrap().unwrap() > OffsetDateTime::now_utc());
        assert_eq!(token_expiry(None).unwrap(), None);
    }
}

pub struct McpOAuthHttpClient {
    client: reqwest::Client,
    max_response_bytes: usize,
    transport_origin_override: Option<String>,
    device_authorizations: Arc<Mutex<HashMap<String, DeviceAuthorizationContext>>>,
}

impl McpOAuthHttpClient {
    pub fn new(
        connect_timeout_secs: u64,
        request_timeout_secs: u64,
        max_response_bytes: usize,
    ) -> Result<Self> {
        Self::build(
            connect_timeout_secs,
            request_timeout_secs,
            max_response_bytes,
            None,
        )
    }

    pub fn new_for_test_transport_override(
        connect_timeout_secs: u64,
        request_timeout_secs: u64,
        max_response_bytes: usize,
        transport_origin_override: Option<String>,
    ) -> Result<Self> {
        Self::build(
            connect_timeout_secs,
            request_timeout_secs,
            max_response_bytes,
            transport_origin_override,
        )
    }

    fn build(
        connect_timeout_secs: u64,
        request_timeout_secs: u64,
        max_response_bytes: usize,
        transport_origin_override: Option<String>,
    ) -> Result<Self> {
        ensure!(
            max_response_bytes > 0,
            "mcp oauth max response bytes must be positive"
        );
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(connect_timeout_secs))
            .timeout(Duration::from_secs(request_timeout_secs))
            .build()?;
        Ok(Self {
            client,
            max_response_bytes,
            transport_origin_override,
            device_authorizations: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn discover_metadata(
        &self,
        metadata_url: &str,
        expected_issuer: &str,
    ) -> Result<McpOAuthMetadata> {
        let value: MetadataResponse = self.get_json(metadata_url, METADATA_INVALID).await?;
        if value.issuer != expected_issuer {
            return Err(anyhow!("{METADATA_INVALID}"));
        }
        McpOAuthMetadata::new(McpOAuthMetadataInput {
            issuer: value.issuer,
            authorization_endpoint: value.authorization_endpoint,
            device_authorization_endpoint: value.device_authorization_endpoint,
            token_endpoint: value.token_endpoint,
            revocation_endpoint: value.revocation_endpoint,
        })
        .map_err(|_| anyhow!("{METADATA_INVALID}"))
    }

    pub async fn start_device_authorization(
        &self,
        metadata: &McpOAuthMetadata,
        registration: &McpOAuthRegistration,
    ) -> Result<McpOAuthHttpDeviceAuthorizationStart> {
        let mut form = vec![
            ("client_id", registration.client_id().to_owned()),
            ("scope", registration.scopes().join(" ")),
        ];
        if let Some(audience) = registration.audience() {
            form.push(("audience", audience.to_owned()));
        }
        if let Some(resource) = registration.resource() {
            form.push(("resource", resource.to_owned()));
        }

        let response: DeviceStartResponse = self
            .post_form_json(
                metadata.device_authorization_endpoint(),
                &form,
                "mcp.authorization.device_start_failed",
            )
            .await?;
        Ok(McpOAuthHttpDeviceAuthorizationStart {
            device_code: McpOAuthDeviceCode {
                secret: response.device_code,
            },
            user_code: response.user_code,
            verification_uri: response.verification_uri,
            expires_in_secs: response.expires_in,
            interval_secs: response.interval.unwrap_or(5),
        })
    }

    pub async fn poll_device_token(
        &self,
        metadata: &McpOAuthMetadata,
        registration: &McpOAuthRegistration,
        device_code: &str,
    ) -> Result<McpOAuthDevicePollOutcome> {
        let form = vec![
            (
                "grant_type",
                "urn:ietf:params:oauth:grant-type:device_code".to_owned(),
            ),
            ("device_code", device_code.to_owned()),
            ("client_id", registration.client_id().to_owned()),
        ];
        let url = self.effective_url(metadata.token_endpoint())?;
        let response = self.client.post(url).form(&form).send().await;
        let response = response.map_err(|_| anyhow!("mcp.authorization.device_poll_failed"))?;
        let status = response.status();
        let bytes = self
            .response_bytes(response, "mcp.authorization.device_poll_failed")
            .await?;
        let job = placeholder_job(registration)?;

        if status.is_success() {
            let token: TokenSuccessResponse =
                serde_json::from_slice(&bytes).map_err(|_| anyhow!("{METADATA_INVALID}"))?;
            return Ok(McpOAuthDevicePollOutcome::Authorized {
                job: job.with_state(
                    McpOAuthDeviceAuthorizationJobState::Authorized,
                    Some(
                        McpOAuthDeviceAuthorizationJobState::Authorized
                            .as_reason_code()
                            .to_owned(),
                    ),
                    None,
                    OffsetDateTime::now_utc(),
                )?,
                token_material: McpOAuthTokenMaterial::new(
                    token.access_token,
                    token.refresh_token,
                    token_expiry(token.expires_in)?,
                )?,
            });
        }

        let error: TokenErrorResponse =
            serde_json::from_slice(&bytes).map_err(|_| anyhow!("{METADATA_INVALID}"))?;
        match error.error.as_str() {
            "authorization_pending" => Ok(McpOAuthDevicePollOutcome::Pending {
                job: job.with_state(
                    McpOAuthDeviceAuthorizationJobState::Pending,
                    Some(
                        McpOAuthDeviceAuthorizationJobState::Pending
                            .as_reason_code()
                            .to_owned(),
                    ),
                    None,
                    OffsetDateTime::now_utc(),
                )?,
            }),
            "slow_down" => Ok(McpOAuthDevicePollOutcome::SlowDown {
                job: job.with_state(
                    McpOAuthDeviceAuthorizationJobState::SlowDown,
                    Some(
                        McpOAuthDeviceAuthorizationJobState::SlowDown
                            .as_reason_code()
                            .to_owned(),
                    ),
                    Some(10),
                    OffsetDateTime::now_utc(),
                )?,
                poll_interval_secs: 10,
            }),
            "access_denied" => Ok(McpOAuthDevicePollOutcome::Denied {
                job: job.with_state(
                    McpOAuthDeviceAuthorizationJobState::Denied,
                    Some(
                        McpOAuthDeviceAuthorizationJobState::Denied
                            .as_reason_code()
                            .to_owned(),
                    ),
                    None,
                    OffsetDateTime::now_utc(),
                )?,
            }),
            "expired_token" => Ok(McpOAuthDevicePollOutcome::Expired {
                job: job.with_state(
                    McpOAuthDeviceAuthorizationJobState::Expired,
                    Some(
                        McpOAuthDeviceAuthorizationJobState::Expired
                            .as_reason_code()
                            .to_owned(),
                    ),
                    None,
                    OffsetDateTime::now_utc(),
                )?,
            }),
            _ => Err(anyhow!("mcp.authorization.device_poll_failed")),
        }
    }

    pub fn build_pkce_authorization_url(
        &self,
        metadata: &McpOAuthMetadata,
        registration: &McpOAuthRegistration,
        redirect_uri: &str,
        state: &str,
        nonce: &str,
        code_challenge: &str,
    ) -> Result<String> {
        let mut url = Url::parse(metadata.authorization_endpoint())
            .map_err(|_| anyhow!("mcp.authorization.metadata_invalid"))?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("response_type", "code");
            query.append_pair("client_id", registration.client_id());
            query.append_pair("redirect_uri", redirect_uri);
            query.append_pair("scope", &registration.scopes().join(" "));
            query.append_pair("state", state);
            query.append_pair("nonce", nonce);
            query.append_pair("code_challenge", code_challenge);
            query.append_pair("code_challenge_method", "S256");
            if let Some(audience) = registration.audience() {
                query.append_pair("audience", audience);
            }
            if let Some(resource) = registration.resource() {
                query.append_pair("resource", resource);
            }
        }
        Ok(url.to_string())
    }

    pub async fn exchange_pkce_token(
        &self,
        metadata: &McpOAuthMetadata,
        binding: &zen_agent_domain::McpOAuthTokenBinding,
        authorization_code: &str,
        redirect_uri: &str,
        code_verifier: &str,
    ) -> Result<McpOAuthPkceTokenExchangeOutcome> {
        let form = vec![
            ("grant_type", "authorization_code".to_owned()),
            ("code", authorization_code.to_owned()),
            ("redirect_uri", redirect_uri.to_owned()),
            ("client_id", binding.client_id.to_owned()),
            ("code_verifier", code_verifier.to_owned()),
        ];
        let Ok(url) = self.effective_url(metadata.token_endpoint()) else {
            return Ok(pkce_code_exchange_failed());
        };
        let Ok(response) = self.client.post(url).form(&form).send().await else {
            return Ok(pkce_code_exchange_failed());
        };
        let status = response.status();
        let Ok(bytes) = self
            .response_bytes(response, "mcp.authorization.code_exchange_failed")
            .await
        else {
            return Ok(pkce_code_exchange_failed());
        };
        if !status.is_success() {
            return Ok(pkce_code_exchange_failed());
        }
        let Ok(token) = serde_json::from_slice::<TokenSuccessResponse>(&bytes) else {
            return Ok(pkce_code_exchange_failed());
        };
        let Ok(expires_at) = token_expiry(token.expires_in) else {
            return Ok(pkce_code_exchange_failed());
        };
        let Ok(token_material) =
            McpOAuthTokenMaterial::new(token.access_token, token.refresh_token, expires_at)
        else {
            return Ok(pkce_code_exchange_failed());
        };
        Ok(McpOAuthPkceTokenExchangeOutcome::Authorized { token_material })
    }

    pub async fn refresh_token(
        &self,
        metadata: &McpOAuthMetadata,
        binding: &zen_agent_domain::McpOAuthTokenBinding,
        refresh_token: &McpOAuthRefreshToken,
    ) -> Result<McpOAuthRefreshOutcome> {
        let form = vec![
            ("grant_type", "refresh_token".to_owned()),
            ("refresh_token", refresh_token.expose_secret().to_owned()),
            ("client_id", binding.client_id.to_owned()),
        ];
        let Ok(url) = self.effective_url(metadata.token_endpoint()) else {
            return Ok(refresh_failed());
        };
        let Ok(response) = self.client.post(url).form(&form).send().await else {
            return Ok(refresh_failed());
        };
        let status = response.status();
        let Ok(bytes) = self
            .response_bytes(response, "mcp.authorization.refresh_failed")
            .await
        else {
            return Ok(refresh_failed());
        };
        if !status.is_success() {
            if serde_json::from_slice::<TokenErrorResponse>(&bytes)
                .is_ok_and(|error| error.error == "invalid_grant")
            {
                return Ok(McpOAuthRefreshOutcome::Failed {
                    reason_code: "mcp.authorization.invalid_grant".into(),
                });
            }
            return Ok(refresh_failed());
        }
        let Ok(token) = serde_json::from_slice::<TokenSuccessResponse>(&bytes) else {
            return Ok(refresh_failed());
        };
        let Ok(expires_at) = token_expiry(token.expires_in) else {
            return Ok(refresh_failed());
        };
        let Ok(token_material) =
            McpOAuthTokenMaterial::new(token.access_token, token.refresh_token, expires_at)
        else {
            return Ok(refresh_failed());
        };
        Ok(McpOAuthRefreshOutcome::Refreshed { token_material })
    }

    pub async fn revoke_token(
        &self,
        metadata: &McpOAuthMetadata,
        binding: &zen_agent_domain::McpOAuthTokenBinding,
        refresh_token: &McpOAuthRefreshToken,
    ) -> Result<McpOAuthRevokeOutcome> {
        let Some(endpoint) = metadata.revocation_endpoint() else {
            return Ok(McpOAuthRevokeOutcome::NotSupported);
        };
        let form = vec![
            ("token", refresh_token.expose_secret().to_owned()),
            ("client_id", binding.client_id.to_owned()),
        ];
        let Ok(url) = self.effective_url(endpoint) else {
            return Ok(revoke_remote_failed());
        };
        let Ok(response) = self.client.post(url).form(&form).send().await else {
            return Ok(revoke_remote_failed());
        };
        if !response.status().is_success()
            || self
                .response_bytes(response, "mcp.authorization.revoke_remote_failed")
                .await
                .is_err()
        {
            return Ok(revoke_remote_failed());
        }
        Ok(McpOAuthRevokeOutcome::Revoked)
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str, reason: &str) -> Result<T> {
        let url = self.effective_url(url)?;
        let response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| anyhow!("{reason}"))?;
        ensure!(response.status().is_success(), "{reason}");
        let bytes = self.response_bytes(response, reason).await?;
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("{reason}"))
    }

    async fn post_form_json<T: for<'de> Deserialize<'de>>(
        &self,
        url: &str,
        form: &[(&str, String)],
        reason: &str,
    ) -> Result<T> {
        let url = self.effective_url(url)?;
        let response = self
            .client
            .post(url)
            .form(form)
            .send()
            .await
            .map_err(|_| anyhow!("{reason}"))?;
        ensure!(response.status().is_success(), "{reason}");
        let bytes = self.response_bytes(response, reason).await?;
        serde_json::from_slice(&bytes).map_err(|_| anyhow!("{reason}"))
    }

    async fn response_bytes(
        &self,
        mut response: reqwest::Response,
        reason: &str,
    ) -> Result<Vec<u8>> {
        ensure!(
            !response
                .content_length()
                .is_some_and(|bytes| bytes > self.max_response_bytes as u64),
            "{reason}"
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| anyhow!("{reason}"))? {
            ensure!(
                chunk.len() <= self.max_response_bytes.saturating_sub(bytes.len()),
                "{reason}"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    fn effective_url(&self, url: &str) -> Result<String> {
        let parsed = Url::parse(url).map_err(|_| anyhow!("{METADATA_INVALID}"))?;
        let Some(override_origin) = &self.transport_origin_override else {
            return Ok(url.to_owned());
        };
        let override_origin =
            Url::parse(override_origin).map_err(|_| anyhow!("{METADATA_INVALID}"))?;
        let mut rewritten = override_origin;
        rewritten.set_path(parsed.path());
        rewritten.set_query(parsed.query());
        Ok(rewritten.to_string())
    }
}

#[async_trait]
impl McpOAuthAuthorizationWorkflowPort for McpOAuthHttpClient {
    async fn discover_metadata(
        &self,
        request: McpOAuthMetadataDiscoveryRequest,
    ) -> Result<McpOAuthMetadata> {
        McpOAuthHttpClient::discover_metadata(self, &request.metadata_url, &request.expected_issuer)
            .await
    }

    async fn start_device_authorization(
        &self,
        request: McpOAuthDeviceAuthorizationStartRequest,
    ) -> Result<McpOAuthDeviceAuthorizationStart> {
        let started = McpOAuthHttpClient::start_device_authorization(
            self,
            &request.metadata,
            &request.registration,
        )
        .await?;
        let now = OffsetDateTime::now_utc();
        let job = McpOAuthDeviceAuthorizationJob::new_pending(
            McpOAuthDeviceAuthorizationJobId::new(Uuid::new_v4().to_string())?,
            request.workspace_id,
            request.server_id,
            request.binding,
            started.verification_uri().to_owned(),
            token_expiry(Some(i64::try_from(started.expires_in_secs())?))?
                .ok_or_else(|| anyhow!(METADATA_INVALID))?,
            started.interval_secs(),
            Some(
                McpOAuthDeviceAuthorizationJobState::Pending
                    .as_reason_code()
                    .to_owned(),
            ),
            now,
        )?;
        let mut contexts = self
            .device_authorizations
            .lock()
            .expect("oauth device lock");
        contexts.retain(|_, context| context.job.expires_at > now);
        ensure!(contexts.len() < 64, "mcp.authorization.too_many_pending");
        contexts.insert(
            job.job_id.as_str().to_owned(),
            DeviceAuthorizationContext {
                metadata: request.metadata,
                registration: request.registration,
                device_code: started.device_code().expose_secret().to_owned(),
                job: job.clone(),
            },
        );

        Ok(McpOAuthDeviceAuthorizationStart {
            job,
            verification_uri: started.verification_uri().to_owned(),
            user_code: started.user_code().to_owned(),
            poll_interval_secs: started.interval_secs(),
        })
    }

    async fn poll_device_authorization(
        &self,
        request: McpOAuthDevicePollRequest,
    ) -> Result<McpOAuthDevicePollOutcome> {
        let context = self
            .device_authorizations
            .lock()
            .expect("oauth device lock")
            .get(request.job_id.as_str())
            .cloned()
            .ok_or_else(|| anyhow!("mcp.authorization.required"))?;
        let outcome = self
            .poll_device_token(
                &context.metadata,
                &context.registration,
                &context.device_code,
            )
            .await?;
        if !matches!(
            outcome,
            McpOAuthDevicePollOutcome::Pending { .. } | McpOAuthDevicePollOutcome::SlowDown { .. }
        ) {
            self.device_authorizations
                .lock()
                .expect("oauth device lock")
                .remove(request.job_id.as_str());
        }
        map_device_poll_outcome(context.job, outcome)
    }

    async fn start_pkce_authorization(
        &self,
        request: McpOAuthPkceAuthorizationUrlRequest,
    ) -> Result<McpOAuthPkceAuthorizationUrlStart> {
        Ok(McpOAuthPkceAuthorizationUrlStart {
            authorization_url: self.build_pkce_authorization_url(
                &request.metadata,
                &request.registration,
                &request.redirect_uri,
                &request.state,
                &request.nonce,
                &request.code_challenge,
            )?,
            expires_at: OffsetDateTime::now_utc() + time::Duration::minutes(10),
            redaction_marker: "REDACTED".to_owned(),
        })
    }

    async fn exchange_pkce_authorization_code(
        &self,
        request: McpOAuthPkceTokenExchangeRequest,
    ) -> Result<McpOAuthPkceTokenExchangeOutcome> {
        self.exchange_pkce_token(
            &request.metadata,
            &request.binding,
            &request.authorization_code,
            &request.redirect_uri,
            &request.code_verifier,
        )
        .await
    }

    async fn authorization_job_status(
        &self,
        job_id: &McpOAuthDeviceAuthorizationJobId,
    ) -> Result<Option<McpOAuthDeviceAuthorizationJob>> {
        Ok(self
            .device_authorizations
            .lock()
            .expect("oauth device lock")
            .get(job_id.as_str())
            .map(|context| context.job.clone()))
    }

    async fn refresh_authorization(
        &self,
        request: McpOAuthRefreshRequest,
    ) -> Result<McpOAuthRefreshOutcome> {
        self.refresh_token(&request.metadata, &request.binding, &request.refresh_token)
            .await
    }

    async fn revoke_authorization(
        &self,
        request: McpOAuthRevokeRequest,
    ) -> Result<McpOAuthRevokeOutcome> {
        self.revoke_token(&request.metadata, &request.binding, &request.refresh_token)
            .await
    }
}

#[derive(Clone)]
struct DeviceAuthorizationContext {
    metadata: McpOAuthMetadata,
    registration: McpOAuthRegistration,
    device_code: String,
    job: McpOAuthDeviceAuthorizationJob,
}

fn map_device_poll_outcome(
    job: McpOAuthDeviceAuthorizationJob,
    outcome: McpOAuthDevicePollOutcome,
) -> Result<McpOAuthDevicePollOutcome> {
    let now = OffsetDateTime::now_utc();
    match outcome {
        McpOAuthDevicePollOutcome::Pending { .. } => Ok(McpOAuthDevicePollOutcome::Pending {
            job: job.with_state(
                McpOAuthDeviceAuthorizationJobState::Pending,
                Some(
                    McpOAuthDeviceAuthorizationJobState::Pending
                        .as_reason_code()
                        .to_owned(),
                ),
                None,
                now,
            )?,
        }),
        McpOAuthDevicePollOutcome::SlowDown {
            poll_interval_secs, ..
        } => Ok(McpOAuthDevicePollOutcome::SlowDown {
            job: job.with_state(
                McpOAuthDeviceAuthorizationJobState::SlowDown,
                Some(
                    McpOAuthDeviceAuthorizationJobState::SlowDown
                        .as_reason_code()
                        .to_owned(),
                ),
                Some(poll_interval_secs),
                now,
            )?,
            poll_interval_secs,
        }),
        McpOAuthDevicePollOutcome::Authorized { token_material, .. } => {
            Ok(McpOAuthDevicePollOutcome::Authorized {
                job: job.with_state(
                    McpOAuthDeviceAuthorizationJobState::Authorized,
                    Some(
                        McpOAuthDeviceAuthorizationJobState::Authorized
                            .as_reason_code()
                            .to_owned(),
                    ),
                    None,
                    now,
                )?,
                token_material,
            })
        }
        McpOAuthDevicePollOutcome::Denied { .. } => Ok(McpOAuthDevicePollOutcome::Denied {
            job: job.with_state(
                McpOAuthDeviceAuthorizationJobState::Denied,
                Some(
                    McpOAuthDeviceAuthorizationJobState::Denied
                        .as_reason_code()
                        .to_owned(),
                ),
                None,
                now,
            )?,
        }),
        McpOAuthDevicePollOutcome::Expired { .. } => Ok(McpOAuthDevicePollOutcome::Expired {
            job: job.with_state(
                McpOAuthDeviceAuthorizationJobState::Expired,
                Some(
                    McpOAuthDeviceAuthorizationJobState::Expired
                        .as_reason_code()
                        .to_owned(),
                ),
                None,
                now,
            )?,
        }),
    }
}

fn refresh_failed() -> McpOAuthRefreshOutcome {
    McpOAuthRefreshOutcome::Failed {
        reason_code: "mcp.authorization.refresh_failed".to_owned(),
    }
}

fn revoke_remote_failed() -> McpOAuthRevokeOutcome {
    McpOAuthRevokeOutcome::RemoteFailed {
        reason_code: "mcp.authorization.revoke_remote_failed".to_owned(),
    }
}

fn pkce_code_exchange_failed() -> McpOAuthPkceTokenExchangeOutcome {
    McpOAuthPkceTokenExchangeOutcome::Failed {
        reason_code: "mcp.authorization.code_exchange_failed".to_owned(),
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpOAuthDeviceCode {
    secret: String,
}

impl McpOAuthDeviceCode {
    pub fn expose_secret(&self) -> &str {
        &self.secret
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOAuthHttpDeviceAuthorizationStart {
    device_code: McpOAuthDeviceCode,
    user_code: String,
    verification_uri: String,
    expires_in_secs: u64,
    interval_secs: u64,
}

impl McpOAuthHttpDeviceAuthorizationStart {
    pub fn device_code(&self) -> &McpOAuthDeviceCode {
        &self.device_code
    }

    pub fn user_code(&self) -> &str {
        &self.user_code
    }

    pub fn verification_uri(&self) -> &str {
        &self.verification_uri
    }

    pub fn expires_in_secs(&self) -> u64 {
        self.expires_in_secs
    }

    pub fn interval_secs(&self) -> u64 {
        self.interval_secs
    }
}

impl std::fmt::Debug for McpOAuthDeviceCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("McpOAuthDeviceCode(REDACTED)")
    }
}

#[derive(Deserialize)]
struct MetadataResponse {
    issuer: String,
    authorization_endpoint: String,
    device_authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    revocation_endpoint: Option<String>,
}

#[derive(Deserialize)]
struct DeviceStartResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct TokenSuccessResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

#[derive(Deserialize)]
struct TokenErrorResponse {
    error: String,
}

fn placeholder_job(registration: &McpOAuthRegistration) -> Result<McpOAuthDeviceAuthorizationJob> {
    let now = OffsetDateTime::now_utc();
    let binding = registration.to_token_binding(
        WorkspaceId("oauth-http".to_owned()),
        McpServerId::new("oauth_http")?,
        "0000000000000000000000000000000000000000000000000000000000000000".to_owned(),
    )?;
    McpOAuthDeviceAuthorizationJob::new_pending(
        McpOAuthDeviceAuthorizationJobId::new(Uuid::new_v4().to_string())?,
        WorkspaceId("oauth-http".to_owned()),
        McpServerId::new("oauth_http")?,
        binding,
        "https://issuer.example/verify".to_owned(),
        now + time::Duration::minutes(10),
        5,
        Some(
            McpOAuthDeviceAuthorizationJobState::Pending
                .as_reason_code()
                .to_owned(),
        ),
        now,
    )
}
