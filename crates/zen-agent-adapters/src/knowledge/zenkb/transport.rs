use super::{
    ValidatedZenKbConfig, ZenKbCapabilities, ZenKbCollection, ZenKbCollectionPage,
    ZenKbCollectionState, ZenKbErrorCode, ZenKbErrorEnvelope, ZenKbResolveResponse,
    ZenKbSearchRequest, ZenKbSearchResponse,
};
use anyhow::Result;
use reqwest::{
    header::{HeaderValue, AUTHORIZATION},
    Client, Method,
};
use serde::de::DeserializeOwned;
use std::{collections::BTreeSet, future::Future, net::SocketAddr, sync::Arc, time::Duration};
use time::OffsetDateTime;
use tokio::time::Instant;
use uuid::Uuid;
use zen_agent_domain::{
    CredentialKind, CredentialScope, CredentialSource, CredentialState, ExternalSourceId,
    ExternalSourceKind, ExternalSourceTrustReadinessState, KnowledgeBackendFailure,
    KnowledgeBackendFailureKind as Kind, KnowledgeFetchError, SecretInjectionMode, SourceTransport,
    ToolPermissionLevel,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialPoolPort, ExternalSourceTrustPolicyStorePort,
};

const MAX_BODY_BYTES: usize = 524288;
pub(crate) fn failure(kind: Kind) -> anyhow::Error {
    KnowledgeBackendFailure::new(kind).into()
}

#[derive(Clone, Copy)]
pub(crate) struct RequestBudget {
    end: Instant,
}
impl RequestBudget {
    pub(crate) fn new(deadline: OffsetDateTime) -> Result<Self> {
        let remaining = deadline - OffsetDateTime::now_utc();
        if remaining <= time::Duration::ZERO {
            return Err(failure(Kind::Timeout));
        }
        let duration: Duration = remaining.try_into().map_err(|_| failure(Kind::Timeout))?;
        Ok(Self {
            end: Instant::now() + duration,
        })
    }
    pub(crate) fn remaining(self) -> Result<Duration> {
        self.end
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| failure(Kind::Timeout))
    }
    pub(crate) async fn run<T>(self, future: impl Future<Output = Result<T>>) -> Result<T> {
        self.remaining()?;
        tokio::time::timeout_at(self.end, future)
            .await
            .map_err(|_| failure(Kind::Timeout))?
    }
}

/// No proxy, redirect, credential or authorization cache. Each request revalidates current policy.
#[derive(Clone)]
pub struct ZenKbTransport {
    pub(crate) config: Arc<ValidatedZenKbConfig>,
    credentials: Arc<dyn CredentialPoolPort>,
    trust_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
}
impl ZenKbTransport {
    pub fn new(
        config: Arc<ValidatedZenKbConfig>,
        credentials: Arc<dyn CredentialPoolPort>,
        trust_store: Arc<dyn ExternalSourceTrustPolicyStorePort>,
    ) -> Result<Self> {
        if super::validate_zenkb_endpoint(config.endpoint.as_str(), &config.allowed_addresses)?
            != config.endpoint
            || !config.allow_network
            || config.allow_local_process
            || config.collection_ids.is_empty()
        {
            return Err(failure(Kind::ScopeDenied));
        }
        Ok(Self {
            config,
            credentials,
            trust_store,
        })
    }
    pub async fn capabilities(&self, deadline: OffsetDateTime) -> Result<ZenKbCapabilities> {
        self.capabilities_in(RequestBudget::new(deadline)?).await
    }
    pub(crate) async fn capabilities_in(&self, budget: RequestBudget) -> Result<ZenKbCapabilities> {
        let capabilities: ZenKbCapabilities = self
            .json(Method::GET, "capabilities", None, None, budget)
            .await?
            .ok_or_else(|| failure(Kind::InvalidResponse))?;
        budget.remaining()?;
        capabilities.validate()?;
        if capabilities.instance_id != self.config.expected_instance_id {
            return Err(failure(Kind::InstanceMismatch));
        }
        Ok(capabilities)
    }
    pub async fn collections(&self, deadline: OffsetDateTime) -> Result<Vec<Uuid>> {
        let budget = RequestBudget::new(deadline)?;
        self.capabilities_in(budget).await?;
        self.collections_in(budget).await
    }
    pub(crate) async fn collections_in(&self, budget: RequestBudget) -> Result<Vec<Uuid>> {
        let mut cursor = None;
        let mut seen_cursors = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let mut seen_ids = BTreeSet::new();
        let mut total = 0usize;
        // A bounded number of pages also prevents empty-page streams with ever-changing cursors.
        for _ in 0..200 {
            let mut query = vec![("limit".to_owned(), "100".to_owned())];
            if let Some(cursor) = cursor.take() {
                query.push(("cursor".into(), cursor));
            }
            let page: ZenKbCollectionPage = self
                .json(Method::GET, "collections", Some(&query), None, budget)
                .await?
                .ok_or_else(|| failure(Kind::InvalidResponse))?;
            total = total.saturating_add(page.items.len());
            if total > 200 {
                return Err(failure(Kind::ResponseLimit));
            }
            for item in page.items {
                if item.id.is_nil() || !seen_ids.insert(item.id) {
                    return Err(failure(Kind::InvalidResponse));
                }
                if item.state == ZenKbCollectionState::Active {
                    ids.insert(item.id);
                }
            }
            match page.next_cursor {
                None => return Ok(ids.into_iter().collect()),
                Some(next) => {
                    if next.is_empty() || next.len() > 4096 || !seen_cursors.insert(next.clone()) {
                        return Err(failure(Kind::InvalidResponse));
                    }
                    cursor = Some(next);
                }
            }
        }
        Err(failure(Kind::ResponseLimit))
    }
    pub async fn search(
        &self,
        body: ZenKbSearchRequest,
        deadline: OffsetDateTime,
    ) -> Result<ZenKbSearchResponse> {
        let budget = RequestBudget::new(deadline)?;
        let caps = self.capabilities_in(budget).await?;
        self.search_in(body, &caps, budget).await
    }
    pub(crate) async fn search_in(
        &self,
        mut body: ZenKbSearchRequest,
        caps: &ZenKbCapabilities,
        budget: RequestBudget,
    ) -> Result<ZenKbSearchResponse> {
        if !caps.features["search"].implemented {
            return Err(failure(Kind::IncompatibleContract));
        }
        if !caps.readiness["retrieval"].ready && !self.config.allow_degraded {
            return Err(failure(Kind::IndexNotReady));
        }
        // Revalidate at the last transport boundary, even when called without the retriever mapper.
        if body.collection_ids.is_empty()
            || body
                .collection_ids
                .iter()
                .any(|id| !self.config.collection_ids.contains(id))
            || body.allow_degraded != self.config.allow_degraded
            || body.query.is_empty()
            || body.query.len()
                > self
                    .config
                    .max_query_bytes
                    .min(caps.limits["query_bytes"] as usize)
            || body.top_k == 0
            || body.top_k > self.config.max_top_k.min(caps.limits["max_top_k"] as usize)
            || body.text_budget_bytes == 0
            || body.text_budget_bytes
                > self
                    .config
                    .max_result_bytes
                    .min(caps.limits["search_text_bytes"] as usize)
        {
            return Err(failure(Kind::ScopeDenied));
        }
        if body.filters.is_some() {
            return Err(failure(Kind::UnsupportedFilter));
        }
        let milliseconds = budget
            .remaining()?
            .as_millis()
            .saturating_add(1)
            .min(u64::MAX as u128) as u64;
        body.deadline_ms = milliseconds.min(caps.limits["max_deadline_ms"]);
        let value = serde_json::to_value(body).map_err(|_| failure(Kind::InvalidResponse))?;
        let result: ZenKbSearchResponse = self
            .json_bounded(
                Method::POST,
                "search",
                None,
                Some(&value),
                budget,
                MAX_BODY_BYTES.min(caps.limits["search_response_bytes"] as usize),
            )
            .await?
            .ok_or_else(|| failure(Kind::InvalidResponse))?;
        budget.remaining()?;
        result.validate()?;
        Ok(result)
    }
    pub async fn resolve(
        &self,
        native_reference: &str,
        deadline: OffsetDateTime,
    ) -> Result<Option<ZenKbResolveResponse>> {
        let budget = RequestBudget::new(deadline)?;
        let caps = self.capabilities_in(budget).await?;
        self.resolve_in(native_reference, &caps, budget).await
    }
    pub(crate) async fn resolve_in(
        &self,
        native_reference: &str,
        caps: &ZenKbCapabilities,
        budget: RequestBudget,
    ) -> Result<Option<ZenKbResolveResponse>> {
        if !caps.features["citations"].implemented || !caps.features["citations"].ready {
            return Err(failure(Kind::IncompatibleContract));
        }
        if native_reference.is_empty() || native_reference.len() > 16384 {
            return Err(failure(Kind::InvalidResponse));
        }
        // Full evidence is needed for integrity validation; tool display limits apply after validation.
        let body = serde_json::json!({"reference":native_reference,"before":0,"after":0,"text_budget_bytes":65536});
        self.json(Method::POST, "citations/resolve", None, Some(&body), budget)
            .await
    }
    pub(crate) async fn check_authorization(&self, budget: RequestBudget) -> Result<()> {
        budget.run(self.authorization_metadata()).await
    }
    async fn authorization_metadata(&self) -> Result<()> {
        if !self.config.policy.enabled {
            return Err(failure(Kind::ScopeDenied));
        }
        if !self.config.allow_unauthenticated_workbench {
            let lookup = CredentialLookupRequest {
                credential_ref: self.config.credential_ref.clone(),
            };
            let metadata = self
                .credentials
                .get_metadata(lookup.clone())
                .await
                .map_err(|_| failure(Kind::CredentialMissing))?
                .ok_or_else(|| failure(Kind::CredentialMissing))?;
            let source_allowed = metadata.source == CredentialSource::Env
                || (self.config.allow_protected_secret
                    && metadata.source == CredentialSource::LocalEncryptedStore);
            if metadata.credential_ref != self.config.credential_ref
                || metadata.scope != CredentialScope::Knowledge
                || metadata.kind != CredentialKind::BearerToken
                || !source_allowed
                || metadata.state != CredentialState::Configured
            {
                return Err(failure(Kind::CredentialMissing));
            }
        }
        let source_id = ExternalSourceId::new(self.config.backend_id.as_str())
            .map_err(|_| failure(Kind::ScopeDenied))?;
        let policy = self
            .trust_store
            .get_trust_policy_for_source(ExternalSourceKind::Knowledge, &source_id)
            .await
            .map_err(|_| failure(Kind::ScopeDenied))?
            .ok_or_else(|| failure(Kind::ScopeDenied))?;
        if policy.policy_id != self.config.trust_policy_ref
            || policy.source_kind != ExternalSourceKind::Knowledge
            || policy.source_id != source_id
            || policy.readiness_state != ExternalSourceTrustReadinessState::Trusted
            || !policy.allowed_transports.contains(&SourceTransport::Http)
            || !policy
                .allowed_credential_scopes
                .contains(&CredentialScope::Knowledge)
            || !policy
                .allowed_tool_permission_levels
                .contains(&ToolPermissionLevel::Read)
            || !policy.allow_network_egress
            || policy.allow_local_process
            || policy.secret_injection_mode != SecretInjectionMode::EnvReferenceOnly
        {
            return Err(failure(Kind::ScopeDenied));
        }
        Ok(())
    }
    async fn authorized_client(&self, budget: RequestBudget) -> Result<(Client, Option<HeaderValue>)> {
        self.check_authorization(budget).await?;
        let authorization = if self.config.allow_unauthenticated_workbench {
            None
        } else {
            let lookup = CredentialLookupRequest {
                credential_ref: self.config.credential_ref.clone(),
            };
            let secret = self
                .credentials
                .resolve_secret(lookup)
                .await
                .map_err(|_| failure(Kind::CredentialMissing))?;
            let mut header = HeaderValue::from_str(&format!("Bearer {}", secret.expose()))
                .map_err(|_| failure(Kind::CredentialMissing))?;
            header.set_sensitive(true);
            Some(header)
        };
        let port = self
            .config
            .endpoint
            .port_or_known_default()
            .ok_or_else(|| failure(Kind::ScopeDenied))?;
        let mut builder = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .timeout(budget.remaining()?)
            .connect_timeout(budget.remaining()?);
        if let Some(url::Host::Domain(domain)) = self.config.endpoint.host() {
            let addresses = tokio::net::lookup_host((domain, port))
                .await
                .map_err(|_| failure(Kind::BackendUnavailable))?
                .collect::<BTreeSet<SocketAddr>>();
            if addresses.is_empty() {
                return Err(failure(Kind::BackendUnavailable));
            }
            if addresses.iter().any(|address| {
                !self.config.allowed_addresses.contains(&address.ip())
                    || (self.config.endpoint.scheme() == "http" && !address.ip().is_loopback())
            }) {
                return Err(failure(Kind::ScopeDenied));
            }
            builder = builder.resolve_to_addrs(domain, &addresses.into_iter().collect::<Vec<_>>());
        }
        // Literal hosts have already been allowlisted. TLS verification and the original hostname remain intact.
        Ok((
            builder
                .build()
                .map_err(|_| failure(Kind::BackendUnavailable))?,
            authorization,
        ))
    }
    async fn json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&serde_json::Value>,
        budget: RequestBudget,
    ) -> Result<Option<T>> {
        self.json_bounded(method, path, query, body, budget, MAX_BODY_BYTES)
            .await
    }
    async fn json_bounded<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&serde_json::Value>,
        budget: RequestBudget,
        body_limit: usize,
    ) -> Result<Option<T>> {
        budget
            .run(async {
                let (client, authorization) = self.authorized_client(budget).await?;
                let mut url = self.config.endpoint.clone();
                url.set_path(&format!("/api/v1/{path}"));
                let mut request = client.request(method, url);
                if let Some(authorization) = authorization {
                    request = request.header(AUTHORIZATION, authorization);
                }
                if let Some(query) = query {
                    request = request.query(query);
                }
                if let Some(body) = body {
                    request = request.json(body);
                }
                budget.remaining()?;
                let mut response = request.send().await.map_err(network_failure)?;
                let status = response.status().as_u16();
                if response
                    .content_length()
                    .is_some_and(|size| size > body_limit as u64)
                {
                    return Err(failure(Kind::ResponseLimit));
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(network_failure)? {
                    if chunk.len() > body_limit.saturating_sub(bytes.len()) {
                        return Err(failure(Kind::ResponseLimit));
                    }
                    bytes.extend_from_slice(&chunk);
                    budget.remaining()?;
                }
                budget.remaining()?;
                if status == 200 {
                    let parsed = serde_json::from_slice(&bytes)
                        .map_err(|_| failure(Kind::InvalidResponse))?;
                    budget.remaining()?;
                    return Ok(Some(parsed));
                }
                let envelope = serde_json::from_slice::<ZenKbErrorEnvelope>(&bytes)
                    .map_err(|_| failure(Kind::InvalidResponse))?;
                if status == 404
                    && path == "citations/resolve"
                    && envelope.error.code == ZenKbErrorCode::ResourceUnavailable
                {
                    return Ok(None);
                }
                if status == 409
                    && path == "citations/resolve"
                    && envelope.error.code == ZenKbErrorCode::CitationMismatch
                {
                    return Err(KnowledgeFetchError::ResourceChanged.into());
                }
                Err(remote_failure(status, envelope))
            })
            .await
    }
}
fn network_failure(error: reqwest::Error) -> anyhow::Error {
    failure(if error.is_timeout() {
        Kind::Timeout
    } else {
        Kind::BackendUnavailable
    })
}
fn remote_failure(status: u16, envelope: ZenKbErrorEnvelope) -> anyhow::Error {
    use ZenKbErrorCode as Code;
    let kind = match (status, envelope.error.code) {
        (401, Code::AuthenticationRequired) => Kind::Authentication,
        (403, Code::ScopeDenied) => Kind::ScopeDenied,
        (409, Code::IndexNotReady) => Kind::IndexNotReady,
        (422, Code::InvalidRequest) => Kind::InvalidResponse,
        (429, Code::CapacityExceeded) => Kind::CapacityExceeded,
        (503, Code::ModelUnavailable) => Kind::ModelUnavailable,
        (503, Code::BackendUnavailable) => Kind::BackendUnavailable,
        (504, Code::DeadlineExceeded) => Kind::Timeout,
        _ => Kind::InvalidResponse,
    };
    KnowledgeBackendFailure::new(kind)
        .with_remote_context(status, envelope.error.code.as_str(), &envelope.request_id)
        .into()
}

/// SSRF-safe probe transport for workbench ZenKB test and collection discovery.
/// Does not require pre-selected `collection_ids` or a pre-registered trust policy.
#[derive(Clone)]
pub struct ZenKbProbeTransport {
    endpoint: url::Url,
    allowed_addresses: Option<Vec<std::net::IpAddr>>,
    bearer_token: Option<zeroize::Zeroizing<String>>,
    timeout: Duration,
}

impl ZenKbProbeTransport {
    pub fn new(
        raw_endpoint: &str,
        allowed_addresses: Option<Vec<std::net::IpAddr>>,
        bearer_token: Option<zeroize::Zeroizing<String>>,
        timeout: Duration,
    ) -> Result<Self> {
        let endpoint = super::normalize_workbench_zenkb_endpoint(raw_endpoint)?;
        if let Some(ref allowed) = allowed_addresses {
            if allowed
                .iter()
                .any(|ip| ip.is_unspecified() || ip.is_multicast())
            {
                return Err(failure(Kind::ScopeDenied));
            }
        }
        Ok(Self {
            endpoint,
            allowed_addresses,
            bearer_token,
            timeout: timeout.clamp(Duration::from_millis(100), Duration::from_secs(60)),
        })
    }

    pub fn endpoint(&self) -> &url::Url {
        &self.endpoint
    }

    async fn build_client(
        &self,
        budget: RequestBudget,
    ) -> Result<(Client, Vec<std::net::IpAddr>, Option<HeaderValue>)> {
        let authorization = match self.bearer_token.as_ref() {
            Some(token) if !token.trim().is_empty() => {
                let mut value = HeaderValue::from_str(&format!("Bearer {}", token.trim()))
                    .map_err(|_| failure(Kind::CredentialMissing))?;
                value.set_sensitive(true);
                Some(value)
            }
            _ => None,
        };
        let port = self
            .endpoint
            .port_or_known_default()
            .ok_or_else(|| failure(Kind::ScopeDenied))?;
        let mut builder = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .pool_max_idle_per_host(0)
            .timeout(budget.remaining()?)
            .connect_timeout(budget.remaining()?);

        let resolved_ips: Vec<std::net::IpAddr> = match self.endpoint.host() {
            Some(url::Host::Ipv4(ip)) => {
                let ip = std::net::IpAddr::V4(ip);
                if ip.is_unspecified()
                    || ip.is_multicast()
                    || (self.endpoint.scheme() == "http" && !ip.is_loopback())
                    || self
                        .allowed_addresses
                        .as_ref()
                        .is_some_and(|allowed| !allowed.is_empty() && !allowed.contains(&ip))
                {
                    return Err(failure(Kind::ScopeDenied));
                }
                vec![ip]
            }
            Some(url::Host::Ipv6(ip)) => {
                let ip = std::net::IpAddr::V6(ip);
                if ip.is_unspecified()
                    || ip.is_multicast()
                    || (self.endpoint.scheme() == "http" && !ip.is_loopback())
                    || self
                        .allowed_addresses
                        .as_ref()
                        .is_some_and(|allowed| !allowed.is_empty() && !allowed.contains(&ip))
                {
                    return Err(failure(Kind::ScopeDenied));
                }
                vec![ip]
            }
            Some(url::Host::Domain(domain)) => {
                let addresses = tokio::net::lookup_host((domain, port))
                    .await
                    .map_err(|_| failure(Kind::BackendUnavailable))?
                    .collect::<BTreeSet<SocketAddr>>();
                if addresses.is_empty() {
                    return Err(failure(Kind::BackendUnavailable));
                }
                let ips: BTreeSet<std::net::IpAddr> = addresses.iter().map(SocketAddr::ip).collect();
                if ips.iter().any(|ip| {
                    ip.is_unspecified()
                        || ip.is_multicast()
                        || (self.endpoint.scheme() == "http" && !ip.is_loopback())
                        || self
                            .allowed_addresses
                            .as_ref()
                            .is_some_and(|allowed| !allowed.is_empty() && !allowed.contains(ip))
                }) {
                    return Err(failure(Kind::ScopeDenied));
                }
                builder =
                    builder.resolve_to_addrs(domain, &addresses.into_iter().collect::<Vec<_>>());
                ips.into_iter().collect()
            }
            None => return Err(failure(Kind::ScopeDenied)),
        };

        let client = builder
            .build()
            .map_err(|_| failure(Kind::BackendUnavailable))?;
        Ok((client, resolved_ips, authorization))
    }

    async fn get_json<T: DeserializeOwned>(
        &self,
        client: &Client,
        authorization: Option<&HeaderValue>,
        path: &str,
        query: Option<&[(String, String)]>,
        budget: RequestBudget,
    ) -> Result<T> {
        let mut url = self.endpoint.clone();
        url.set_path(&format!("/api/v1/{path}"));
        let mut request = client.request(Method::GET, url);
        if let Some(auth) = authorization {
            request = request.header(AUTHORIZATION, auth.clone());
        }
        if let Some(q) = query {
            request = request.query(q);
        }
        budget.remaining()?;
        let mut response = request.send().await.map_err(network_failure)?;
        let status = response.status().as_u16();
        if response
            .content_length()
            .is_some_and(|size| size > MAX_BODY_BYTES as u64)
        {
            return Err(failure(Kind::ResponseLimit));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network_failure)? {
            if chunk.len() > MAX_BODY_BYTES.saturating_sub(bytes.len()) {
                return Err(failure(Kind::ResponseLimit));
            }
            bytes.extend_from_slice(&chunk);
            budget.remaining()?;
        }
        budget.remaining()?;
        if status == 200 {
            let parsed =
                serde_json::from_slice(&bytes).map_err(|_| failure(Kind::InvalidResponse))?;
            budget.remaining()?;
            return Ok(parsed);
        }
        if let Ok(envelope) = serde_json::from_slice::<ZenKbErrorEnvelope>(&bytes) {
            return Err(remote_failure(status, envelope));
        }
        Err(failure(match status {
            401 => Kind::Authentication,
            403 => Kind::ScopeDenied,
            409 => Kind::IndexNotReady,
            429 => Kind::CapacityExceeded,
            503 => Kind::BackendUnavailable,
            504 => Kind::Timeout,
            _ => Kind::InvalidResponse,
        }))
    }

    pub async fn probe_capabilities(&self) -> Result<(ZenKbCapabilities, Vec<std::net::IpAddr>)> {
        let budget = RequestBudget::new(
            OffsetDateTime::now_utc()
                + time::Duration::try_from(self.timeout).unwrap_or(time::Duration::seconds(10)),
        )?;
        budget
            .run(async {
                let (client, ips, auth) = self.build_client(budget).await?;
                let caps: ZenKbCapabilities = self
                    .get_json(&client, auth.as_ref(), "capabilities", None, budget)
                    .await?;
                caps.validate()?;
                Ok((caps, ips))
            })
            .await
    }

    pub async fn list_collections(
        &self,
    ) -> Result<(ZenKbCapabilities, Vec<ZenKbCollection>, Vec<std::net::IpAddr>)> {
        let budget = RequestBudget::new(
            OffsetDateTime::now_utc()
                + time::Duration::try_from(self.timeout).unwrap_or(time::Duration::seconds(10)),
        )?;
        budget
            .run(async {
                let (client, ips, auth) = self.build_client(budget).await?;
                let caps: ZenKbCapabilities = self
                    .get_json(&client, auth.as_ref(), "capabilities", None, budget)
                    .await?;
                caps.validate()?;
                let mut cursor = None;
                let mut seen_cursors = BTreeSet::new();
                let mut seen_ids = BTreeSet::new();
                let mut items = Vec::new();
                for _ in 0..200 {
                    let mut query = vec![("limit".to_owned(), "100".to_owned())];
                    if let Some(c) = cursor.take() {
                        query.push(("cursor".to_owned(), c));
                    }
                    let page: ZenKbCollectionPage = self
                        .get_json(
                            &client,
                            auth.as_ref(),
                            "collections",
                            Some(&query),
                            budget,
                        )
                        .await?;
                    if items.len().saturating_add(page.items.len()) > 200 {
                        return Err(failure(Kind::ResponseLimit));
                    }
                    for item in page.items {
                        if item.id.is_nil() || !seen_ids.insert(item.id) {
                            return Err(failure(Kind::InvalidResponse));
                        }
                        items.push(item);
                    }
                    match page.next_cursor {
                        None => return Ok((caps, items, ips)),
                        Some(next) => {
                            if next.is_empty()
                                || next.len() > 4096
                                || !seen_cursors.insert(next.clone())
                            {
                                return Err(failure(Kind::InvalidResponse));
                            }
                            cursor = Some(next);
                        }
                    }
                }
                Err(failure(Kind::ResponseLimit))
            })
            .await
    }
}
