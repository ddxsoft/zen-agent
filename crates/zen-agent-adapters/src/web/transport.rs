use super::ValidatedWebConfig;
use anyhow::Result;
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use time::OffsetDateTime;
use zen_agent_domain::{CredentialReference, RetrievalError};
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort};

pub(super) struct Transport {
    pub(super) client: reqwest::Client,
    pub(super) config: ValidatedWebConfig,
    pub(super) credentials: Arc<dyn CredentialPoolPort>,
    pub(super) endpoint: String,
    pub(super) retained: AtomicUsize,
}

#[derive(Clone, Copy)]
enum Authentication {
    Tavily,
    #[cfg(feature = "web-test-fixture")]
    Brave,
}

impl Transport {
    pub(super) fn new(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        endpoint: &str,
    ) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(config.profile().connect_timeout_secs));
        if endpoint != "https://api.tavily.com" {
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(client_build_failure)?;
        Ok(Self {
            client,
            config,
            credentials,
            endpoint: endpoint.into(),
            retained: AtomicUsize::new(0),
        })
    }
    #[cfg(feature = "web-test-fixture")]
    pub(super) fn for_fixture(
        config: ValidatedWebConfig,
        credentials: Arc<dyn CredentialPoolPort>,
        endpoint: &str,
    ) -> Result<Self> {
        let url = url::Url::parse(endpoint).map_err(|_| zen_agent_domain::invalid_argument())?;
        if url.scheme() != "http"
            || !url.username().is_empty()
            || url.password().is_some()
            || endpoint.contains('@')
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || !matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_loopback())
                && !matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip.is_loopback())
        {
            return Err(zen_agent_domain::invalid_argument().into());
        }
        Self::new(config, credentials, url.as_str().trim_end_matches('/'))
    }
    pub(super) async fn post_bounded(
        &self,
        path: &str,
        body: Value,
        deadline: OffsetDateTime,
        authorize: Option<zen_agent_ports::WebDispatchAuthorization<'_>>,
    ) -> Result<Value> {
        if !matches!(path, "/search" | "/extract") {
            return Err(zen_agent_domain::invalid_argument().into());
        }
        self.post(
            path,
            body,
            deadline,
            &self.config.profile().credential_ref,
            Authentication::Tavily,
            authorize,
        )
        .await
    }

    #[cfg(feature = "web-test-fixture")]
    pub(super) async fn brave_fixture_search(
        &self,
        body: Value,
        deadline: OffsetDateTime,
        credential_ref: &CredentialReference,
    ) -> Result<Value> {
        self.post(
            "/res/v1/web/search",
            body,
            deadline,
            credential_ref.as_str(),
            Authentication::Brave,
            None,
        )
        .await
    }

    async fn post(
        &self,
        path: &str,
        body: Value,
        deadline: OffsetDateTime,
        credential: &str,
        auth: Authentication,
        authorize: Option<zen_agent_ports::WebDispatchAuthorization<'_>>,
    ) -> Result<Value> {
        self.retained.store(0, Ordering::SeqCst);
        if !self.config.profile().enabled {
            return Err(RetrievalError::new("web.setup_needed").into());
        }
        let remaining = std::time::Duration::try_from(deadline - OffsetDateTime::now_utc())
            .map_err(|_| failure("web.timeout"))?;
        if remaining.is_zero() {
            return Err(failure("web.timeout").into());
        }
        let remaining = remaining.min(Duration::from_secs(
            self.config.profile().request_timeout_secs,
        ));
        // One monotonic deadline covers secret resolution, connection and every body chunk.
        tokio::time::timeout(
            remaining,
            self.send(path, body, remaining, credential, auth, authorize),
        )
        .await
        .map_err(|_| failure("web.timeout"))?
    }
    async fn send(
        &self,
        path: &str,
        body: Value,
        remaining: Duration,
        credential: &str,
        auth: Authentication,
        authorize: Option<zen_agent_ports::WebDispatchAuthorization<'_>>,
    ) -> Result<Value> {
        let credential_ref =
            CredentialReference::new(credential).map_err(|_| failure("web.credential_rejected"))?;
        let secret = self
            .credentials
            .resolve_secret(CredentialLookupRequest { credential_ref })
            .await
            .map_err(|_| failure("web.credential_rejected"))?;
        let request = self.client.post(format!("{}{path}", self.endpoint));
        let request = match auth {
            Authentication::Tavily => request.bearer_auth(secret.expose()),
            #[cfg(feature = "web-test-fixture")]
            Authentication::Brave => {
                let mut header = reqwest::header::HeaderValue::from_str(secret.expose())
                    .map_err(|_| RetrievalError::new("web.credential_rejected"))?;
                header.set_sensitive(true);
                request.header("X-Subscription-Token", header)
            }
        };
        if let Some(authorize) = authorize {
            authorize.await?;
        }
        let mut response = request
            .json(&body)
            .timeout(remaining)
            .send()
            .await
            .map_err(transport_failure)?;
        // Never read upstream error bodies, including oversized or secret-bearing bodies.
        if !response.status().is_success() {
            let code = match response.status().as_u16() {
                400 | 422 => "web.provider_request_rejected",
                401 | 403 => "web.credential_rejected",
                429 => "web.rate_limited",
                432 | 433 => "web.provider_quota_exhausted",
                500..=599 => "web.provider_unavailable",
                _ => "web.provider_request_rejected",
            };
            let retry_after = if response.status().as_u16() == 429 {
                response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u32>().ok())
            } else {
                None
            };
            return Err(failure(code).with_retry_after_secs(retry_after).into());
        }
        let cap = self.config.profile().max_response_bytes as usize;
        if response
            .content_length()
            .is_some_and(|length| length > cap as u64)
        {
            return Err(failure("web.response_limit_exceeded").into());
        }
        let mut bytes = Vec::with_capacity(cap.min(4096));
        while let Some(chunk) = response.chunk().await.map_err(transport_failure)? {
            let take = chunk.len().min(cap + 1 - bytes.len());
            bytes.extend_from_slice(&chunk[..take]);
            self.retained.store(bytes.len(), Ordering::SeqCst);
            if bytes.len() > cap {
                return Err(failure("web.response_limit_exceeded").into());
            }
        }
        serde_json::from_slice(&bytes).map_err(|_| failure("web.provider_response_invalid").into())
    }
}
pub(super) fn failure(code: &str) -> RetrievalError {
    RetrievalError::new(code)
        .with_dispatched(true)
        .with_retryable(matches!(
            code,
            "web.timeout" | "web.rate_limited" | "web.provider_unavailable"
        ))
}
fn transport_failure(error: reqwest::Error) -> RetrievalError {
    failure(if error.is_timeout() {
        "web.timeout"
    } else {
        "web.provider_unavailable"
    })
    .with_retryable(true)
}
fn client_build_failure(_: reqwest::Error) -> RetrievalError {
    RetrievalError::new("web.provider_unavailable").with_retryable(true)
}
#[cfg(test)]
mod tests {
    #[test]
    fn web_client_build_failure_is_not_dispatched_or_secret_bearing() {
        let error = reqwest::Client::builder()
            .user_agent("fixture-tavily-secret\n")
            .build()
            .unwrap_err();
        let mapped = super::client_build_failure(error);
        assert_eq!(mapped.reason_code(), "web.provider_unavailable");
        assert!(
            !mapped.dispatched(),
            "construction precedes entering the provider port"
        );
        assert!(!format!("{mapped:?}").contains("fixture-tavily-secret"));
    }
}
