//! Personal-edition workbench web search settings, secret storage, and hot-reload bridge.

use std::sync::Arc;
use std::time::Instant;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_adapters::{
    normalize_workbench_web_search_endpoint, ProviderProfileMutationError, SqliteRuntimeStateStore,
    StoredWorkbenchWebSearchConfig, TavilyWebRetrieval, ValidatedWebConfig,
};
use zen_agent_app::{
    ReloadableWebRetrievalRuntime, RuntimeWebRetrievalDeps, WebSearchPolicyOverrides,
};
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
    RetrievalError, SearchDepth, SearchTopic, WebSearchInput, WebSearchRequest,
};
use zen_agent_http::workbench::web_search::{
    WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchConfigUpdateRequest,
    WorkbenchWebSearchConfigView, WorkbenchWebSearchControlError, WorkbenchWebSearchControlPort,
    WorkbenchWebSearchTestOutcome, WorkbenchWebSearchTestRequest,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ResolvedCredentialSecret,
    WebRetrievalPort,
};
use zeroize::Zeroizing;

use crate::secret_backend::DynProtectedSecretBackend;
use crate::workbench_zenkb::mask_secret_hint;

pub const WORKBENCH_WEB_SEARCH_CREDENTIAL_REF: &str = "provider.web_search.workbench";
pub const WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT: &str = "zen-agent/workbench/web-search/default";
const TEST_PROBE_TIMEOUT_SECS: u64 = 10;

struct WorkbenchWebSearchCredentialPool {
    base: Arc<dyn CredentialPoolPort>,
    secret_backend: Arc<dyn DynProtectedSecretBackend>,
    api_key_env: Option<String>,
    has_secret_hint: bool,
}

impl WorkbenchWebSearchCredentialPool {
    fn is_workbench_ref(reference: &CredentialReference) -> bool {
        reference.as_str() == WORKBENCH_WEB_SEARCH_CREDENTIAL_REF
    }

    async fn resolve_workbench_secret_with_source(
        &self,
    ) -> Result<Option<(Zeroizing<String>, CredentialSource)>> {
        if self.has_secret_hint {
            if let Some(secret) = self
                .secret_backend
                .get_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT)
                .await?
                .map(|s| Zeroizing::new(s.trim().to_owned()))
                .filter(|s| !s.is_empty())
            {
                return Ok(Some((secret, CredentialSource::LocalEncryptedStore)));
            }
        }
        if let Some(env_name) = self.api_key_env.as_deref() {
            if let Some(value) = std::env::var(env_name)
                .ok()
                .map(|s| Zeroizing::new(s.trim().to_owned()))
                .filter(|s| !s.is_empty())
            {
                return Ok(Some((value, CredentialSource::Env)));
            }
        }
        Ok(None)
    }
}

#[async_trait]
impl CredentialPoolPort for WorkbenchWebSearchCredentialPool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        if Self::is_workbench_ref(&request.credential_ref) {
            let (secret, _) = self
                .resolve_workbench_secret_with_source()
                .await?
                .ok_or_else(|| anyhow!("web.credential_missing"))?;
            return Ok(ResolvedCredentialSecret::new(secret.as_str().to_owned()));
        }
        self.base.resolve_secret(request).await
    }

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        if Self::is_workbench_ref(&request.credential_ref) {
            let resolved = self.resolve_workbench_secret_with_source().await?;
            let (secret_present, source) = match resolved {
                Some((_, source)) => (true, source),
                None => (
                    false,
                    if self.has_secret_hint {
                        CredentialSource::LocalEncryptedStore
                    } else {
                        CredentialSource::Env
                    },
                ),
            };
            return Ok(Some(CredentialMetadataSnapshot {
                credential_ref: request.credential_ref,
                kind: CredentialKind::ApiKey,
                scope: CredentialScope::Provider,
                source,
                state: if secret_present {
                    CredentialState::Configured
                } else {
                    CredentialState::Missing
                },
                redaction_marker: "redacted".to_owned(),
                missing_env_key: self.api_key_env.clone(),
                last_checked_at: OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .ok(),
                rotation_hint: None,
                reason_code: None,
            }));
        }
        self.base.get_metadata(request).await
    }

    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        let mut items = self.base.list_metadata(query.clone()).await?;
        if query.scope.is_none_or(|s| s == CredentialScope::Provider) {
            if let Some(meta) = self
                .get_metadata(CredentialLookupRequest {
                    credential_ref: CredentialReference::new(WORKBENCH_WEB_SEARCH_CREDENTIAL_REF)?,
                })
                .await?
            {
                items.push(meta);
            }
        }
        Ok(items)
    }

    async fn readiness_snapshot(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        self.base.readiness_snapshot(query).await
    }
}

struct EphemeralProbeCredentialPool {
    secret: Zeroizing<String>,
}

#[async_trait]
impl CredentialPoolPort for EphemeralProbeCredentialPool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        if request.credential_ref.as_str() == WORKBENCH_WEB_SEARCH_CREDENTIAL_REF {
            return Ok(ResolvedCredentialSecret::new(
                self.secret.as_str().to_owned(),
            ));
        }
        anyhow::bail!("web.credential_missing")
    }

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        if request.credential_ref.as_str() == WORKBENCH_WEB_SEARCH_CREDENTIAL_REF {
            return Ok(Some(CredentialMetadataSnapshot {
                credential_ref: request.credential_ref,
                kind: CredentialKind::ApiKey,
                scope: CredentialScope::Provider,
                source: CredentialSource::LocalEncryptedStore,
                state: CredentialState::Configured,
                redaction_marker: "redacted".to_owned(),
                missing_env_key: None,
                last_checked_at: OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .ok(),
                rotation_hint: None,
                reason_code: None,
            }));
        }
        Ok(None)
    }

    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        if query.scope.is_none_or(|s| s == CredentialScope::Provider) {
            return Ok(self
                .get_metadata(CredentialLookupRequest {
                    credential_ref: CredentialReference::new(WORKBENCH_WEB_SEARCH_CREDENTIAL_REF)?,
                })
                .await?
                .into_iter()
                .collect());
        }
        Ok(Vec::new())
    }

    async fn readiness_snapshot(
        &self,
        _query: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        anyhow::bail!("not supported for ephemeral probe pool")
    }
}

pub struct ServiceWorkbenchWebSearchControl {
    team_enforced: bool,
    store: SqliteRuntimeStateStore,
    secret_backend: Arc<dyn DynProtectedSecretBackend>,
    base_credentials: Arc<dyn CredentialPoolPort>,
    web_runtime: Arc<ReloadableWebRetrievalRuntime>,
    static_web_profile: Option<WebRetrievalProfileConfig>,
    reload_lock: Arc<tokio::sync::Mutex<()>>,
}

impl ServiceWorkbenchWebSearchControl {
    pub fn new(
        team_enforced: bool,
        store: SqliteRuntimeStateStore,
        secret_backend: Arc<dyn DynProtectedSecretBackend>,
        base_credentials: Arc<dyn CredentialPoolPort>,
        web_runtime: Arc<ReloadableWebRetrievalRuntime>,
        static_web_profile: Option<WebRetrievalProfileConfig>,
    ) -> Self {
        Self {
            team_enforced,
            store,
            secret_backend,
            base_credentials,
            web_runtime,
            static_web_profile,
            reload_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    fn ensure_personal(&self) -> Result<(), WorkbenchWebSearchControlError> {
        if self.team_enforced {
            return Err(WorkbenchWebSearchControlError::Forbidden);
        }
        Ok(())
    }

    fn view_from_stored(stored: &StoredWorkbenchWebSearchConfig) -> WorkbenchWebSearchConfigView {
        WorkbenchWebSearchConfigView {
            enabled: stored.enabled,
            provider: stored.provider.clone(),
            endpoint: stored.endpoint.clone(),
            api_key_env: stored.api_key_env.clone(),
            has_secret: stored.secret_hint.is_some(),
            secret_hint: stored.secret_hint.clone(),
            max_results: stored.max_results,
            safe_search: stored.safe_search.clone(),
            allowed_domains: stored.allowed_domains.clone(),
            blocked_domains: stored.blocked_domains.clone(),
        }
    }

    fn build_profile(
        &self,
        enabled: bool,
        provider: &str,
        request_timeout_secs: u64,
    ) -> Result<WebRetrievalProfileConfig> {
        let mut profile = self.static_web_profile.clone().unwrap_or_default();
        profile.enabled = enabled;
        profile.provider = provider.to_owned();
        profile.credential_ref = WORKBENCH_WEB_SEARCH_CREDENTIAL_REF.to_owned();
        profile.request_timeout_secs = request_timeout_secs.clamp(1, 30);
        profile.search_routing = None;
        profile.validate()?;
        Ok(profile)
    }

    async fn reload_runtime(
        &self,
        stored: Option<&StoredWorkbenchWebSearchConfig>,
    ) -> Result<bool> {
        let _guard = self.reload_lock.lock().await;
        let Some(stored) = stored else {
            return Ok(false);
        };
        if !stored.enabled {
            self.web_runtime.replace(None);
            return Ok(true);
        }
        let endpoint = normalize_workbench_web_search_endpoint(&stored.endpoint)?;
        let profile = self.build_profile(true, &stored.provider, 30)?;
        let config = ValidatedWebConfig::try_from(&profile)?;
        let credentials: Arc<dyn CredentialPoolPort> = Arc::new(WorkbenchWebSearchCredentialPool {
            base: self.base_credentials.clone(),
            secret_backend: self.secret_backend.clone(),
            api_key_env: stored.api_key_env.clone(),
            has_secret_hint: stored.secret_hint.is_some(),
        });
        let port = Arc::new(TavilyWebRetrieval::new_with_endpoint(
            config.clone(),
            credentials.clone(),
            &endpoint,
        )?);
        let deps = RuntimeWebRetrievalDeps::new(config, port, credentials)
            .with_search_policy_overrides(WebSearchPolicyOverrides {
                max_results: stored.max_results,
                safe_search: stored.safe_search.clone(),
                allowed_domains: stored.allowed_domains.clone(),
                blocked_domains: stored.blocked_domains.clone(),
            });
        self.web_runtime.replace(Some(deps));
        Ok(true)
    }

    async fn resolve_probe_secret(
        &self,
        stored: Option<&StoredWorkbenchWebSearchConfig>,
        draft_api_key: Option<&str>,
        draft_api_key_env: Option<&str>,
    ) -> Result<Option<Zeroizing<String>>> {
        if let Some(raw) = draft_api_key.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(Some(Zeroizing::new(raw.to_owned())));
        }
        if stored.is_some_and(|s| s.secret_hint.is_some()) {
            if let Some(secret) = self
                .secret_backend
                .get_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT)
                .await?
                .map(|s| Zeroizing::new(s.trim().to_owned()))
                .filter(|s| !s.is_empty())
            {
                return Ok(Some(secret));
            }
        }
        let env_name = draft_api_key_env.or_else(|| stored.and_then(|s| s.api_key_env.as_deref()));
        if let Some(name) = env_name {
            if let Some(val) = std::env::var(name)
                .ok()
                .map(|s| Zeroizing::new(s.trim().to_owned()))
                .filter(|s| !s.is_empty())
            {
                return Ok(Some(val));
            }
        }
        Ok(None)
    }

    pub async fn restore_on_startup(&self) -> Result<bool> {
        let Some(stored) = self.store.get_workbench_web_search_config().await? else {
            return Ok(false);
        };
        self.reload_runtime(Some(&stored)).await
    }
}

#[async_trait]
impl WorkbenchWebSearchControlPort for ServiceWorkbenchWebSearchControl {
    async fn get_config(
        &self,
    ) -> Result<WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchControlError> {
        self.ensure_personal()?;
        let stored = self
            .store
            .get_workbench_web_search_config()
            .await
            .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?
            .unwrap_or_default();
        Ok(WorkbenchWebSearchConfigSnapshot {
            revision: stored.revision,
            config: Self::view_from_stored(&stored),
            hot_reloaded: None,
        })
    }

    async fn update_config(
        &self,
        request: WorkbenchWebSearchConfigUpdateRequest,
    ) -> Result<WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchControlError> {
        self.ensure_personal()?;
        let existing = self
            .store
            .get_workbench_web_search_config()
            .await
            .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?;
        let current_revision = existing.as_ref().map_or(0, |cfg| cfg.revision);
        if request.expected_revision != current_revision {
            return Err(WorkbenchWebSearchControlError::Conflict(format!(
                "expected revision {}, current revision {current_revision}",
                request.expected_revision
            )));
        }

        let endpoint = normalize_workbench_web_search_endpoint(&request.endpoint)
            .map_err(|error| WorkbenchWebSearchControlError::InvalidInput(error.to_string()))?;

        let prev_secret_hint = existing.as_ref().and_then(|cfg| cfg.secret_hint.clone());
        let prev_secret = if (request.clear_secret || request.api_key.is_some())
            && prev_secret_hint.is_some()
        {
            self.secret_backend
                .get_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT)
                .await
                .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?
        } else {
            None
        };

        let next_secret_hint = if request.clear_secret {
            None
        } else if let Some(ref secret) = request.api_key {
            Some(mask_secret_hint(secret))
        } else {
            prev_secret_hint
        };

        let mut secret_mutated = false;
        if request.clear_secret {
            self.secret_backend
                .delete_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT)
                .await
                .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?;
            secret_mutated = true;
        } else if let Some(ref secret) = request.api_key {
            self.secret_backend
                .set_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT, secret)
                .await
                .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?;
            secret_mutated = true;
        }

        let candidate = StoredWorkbenchWebSearchConfig {
            revision: current_revision,
            enabled: request.enabled,
            provider: request.provider,
            endpoint,
            api_key_env: request.api_key_env,
            secret_hint: next_secret_hint,
            max_results: request.max_results,
            safe_search: request.safe_search,
            allowed_domains: request.allowed_domains,
            blocked_domains: request.blocked_domains,
            updated_at: String::new(),
        };

        let saved = match self
            .store
            .upsert_workbench_web_search_config_checked(request.expected_revision, candidate)
            .await
        {
            Ok(saved) => saved,
            Err(error) => {
                if secret_mutated {
                    match prev_secret.as_deref() {
                        Some(old) => {
                            let _ = self
                                .secret_backend
                                .set_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT, old)
                                .await;
                        }
                        None => {
                            let _ = self
                                .secret_backend
                                .delete_secret(WORKBENCH_WEB_SEARCH_SECRET_ACCOUNT)
                                .await;
                        }
                    }
                }
                return Err(match error {
                    ProviderProfileMutationError::RevisionConflict { .. } => {
                        WorkbenchWebSearchControlError::Conflict(error.to_string())
                    }
                    ProviderProfileMutationError::InvalidInput(msg) => {
                        WorkbenchWebSearchControlError::InvalidInput(msg)
                    }
                    other => WorkbenchWebSearchControlError::Unavailable(other.to_string()),
                });
            }
        };

        let hot_reloaded = self.reload_runtime(Some(&saved)).await.unwrap_or(false);
        Ok(WorkbenchWebSearchConfigSnapshot {
            revision: saved.revision,
            config: Self::view_from_stored(&saved),
            hot_reloaded: Some(hot_reloaded),
        })
    }

    async fn test_config(
        &self,
        request: WorkbenchWebSearchTestRequest,
    ) -> Result<WorkbenchWebSearchTestOutcome, WorkbenchWebSearchControlError> {
        self.ensure_personal()?;
        let started = Instant::now();
        let stored = self
            .store
            .get_workbench_web_search_config()
            .await
            .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?;
        let defaults = StoredWorkbenchWebSearchConfig::default();

        let provider = request
            .provider
            .or_else(|| stored.as_ref().map(|s| s.provider.clone()))
            .unwrap_or(defaults.provider);
        let raw_endpoint = request
            .endpoint
            .or_else(|| stored.as_ref().map(|s| s.endpoint.clone()))
            .unwrap_or(defaults.endpoint);
        let endpoint = normalize_workbench_web_search_endpoint(&raw_endpoint)
            .map_err(|error| WorkbenchWebSearchControlError::InvalidInput(error.to_string()))?;

        let secret = self
            .resolve_probe_secret(
                stored.as_ref(),
                request.api_key.as_deref(),
                request.api_key_env.as_deref(),
            )
            .await
            .map_err(|error| WorkbenchWebSearchControlError::Unavailable(error.to_string()))?;
        let Some(secret) = secret else {
            return Ok(WorkbenchWebSearchTestOutcome {
                ok: false,
                status: "credential_missing".to_owned(),
                reason_code: "web.credential_missing".to_owned(),
                message: "No API key is configured for web search".to_owned(),
                provider,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
        };

        let profile = self
            .build_profile(true, &provider, TEST_PROBE_TIMEOUT_SECS)
            .map_err(|error| WorkbenchWebSearchControlError::InvalidInput(error.to_string()))?;
        let config = ValidatedWebConfig::try_from(&profile)
            .map_err(|error| WorkbenchWebSearchControlError::InvalidInput(error.to_string()))?;
        let probe_creds: Arc<dyn CredentialPoolPort> =
            Arc::new(EphemeralProbeCredentialPool { secret });
        let client = TavilyWebRetrieval::new_with_endpoint(config, probe_creds, &endpoint)
            .map_err(|error| WorkbenchWebSearchControlError::InvalidInput(error.to_string()))?;
        let deadline =
            OffsetDateTime::now_utc() + time::Duration::seconds(TEST_PROBE_TIMEOUT_SECS as i64);
        let probe_request = WebSearchRequest {
            input: WebSearchInput {
                query: "zen-agent connectivity check".to_owned(),
                max_results: 1,
                search_depth: SearchDepth::Basic,
                topic: SearchTopic::General,
                include_domains: Vec::new(),
                exclude_domains: Vec::new(),
                time_range: None,
                start_date: None,
                end_date: None,
                max_output_bytes: 4096,
                country: None,
                chunks_per_source: None,
                queries: None,
                search_provider: None,
            },
            deadline,
        };

        match client.search(probe_request).await {
            Ok(_) => Ok(WorkbenchWebSearchTestOutcome {
                ok: true,
                status: "ready".to_owned(),
                reason_code: "web.check_ready".to_owned(),
                message: "Web search connectivity succeeded".to_owned(),
                provider,
                latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            }),
            Err(error) => {
                let reason_code = error
                    .downcast_ref::<RetrievalError>()
                    .map(|e| e.reason_code().to_owned())
                    .unwrap_or_else(|| "web.provider_unavailable".to_owned());
                let (status, message) = match reason_code.as_str() {
                    "web.credential_rejected" => {
                        ("auth_failed", "Web search API key was rejected by provider")
                    }
                    "web.rate_limited" => {
                        ("rate_limited", "Web search provider rate limited probe")
                    }
                    "web.provider_quota_exhausted" => {
                        ("quota_exhausted", "Web search provider quota is exhausted")
                    }
                    "web.timeout" => ("timeout", "Web search probe timed out"),
                    _ => ("unreachable", "Web search connectivity check failed"),
                };
                Ok(WorkbenchWebSearchTestOutcome {
                    ok: false,
                    status: status.to_owned(),
                    reason_code,
                    message: message.to_owned(),
                    provider,
                    latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                })
            }
        }
    }
}

pub(crate) async fn restore_workbench_web_search_on_startup(
    store: &SqliteRuntimeStateStore,
    secret_backend: Arc<dyn DynProtectedSecretBackend>,
    base_credentials: Arc<dyn CredentialPoolPort>,
    web_runtime: Arc<ReloadableWebRetrievalRuntime>,
    static_web_profile: Option<WebRetrievalProfileConfig>,
) -> Result<bool> {
    let control = ServiceWorkbenchWebSearchControl::new(
        false,
        store.clone(),
        secret_backend,
        base_credentials,
        web_runtime,
        static_web_profile,
    );
    control.restore_on_startup().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::State as AxumState,
        http::{header, HeaderMap, StatusCode},
        routing::post,
        Json, Router,
    };
    use serde_json::{json, Value};
    use tokio::net::TcpListener;
    use zen_agent_adapters::{InMemoryProtectedSecretBackend, LocalCredentialPool};
    use zen_agent_domain::ApprovalTtlPolicy;

    #[derive(Clone)]
    struct MockTavily {
        expected_token: String,
    }

    async fn mock_search(
        AxumState(srv): AxumState<MockTavily>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Result<Json<Value>, StatusCode> {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if auth != format!("Bearer {}", srv.expected_token) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let query = body["query"].as_str().unwrap_or_default();
        Ok(Json(json!({
            "request_id": "req-tavily-1",
            "usage": { "credits": 1 },
            "results": [{
                "url": "https://docs.rs/serde/latest/serde/",
                "title": format!("Result for {query}"),
                "content": "Serde serialization framework for Rust."
            }]
        })))
    }

    #[tokio::test]
    async fn web_search_workbench_test_save_conflict_hot_reload_and_detach() -> Result<()> {
        let secret = "tvly-e2e-secret-token-9876".to_owned();
        let app_mock = Router::new()
            .route("/search", post(mock_search))
            .with_state(MockTavily {
                expected_token: secret.clone(),
            });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, app_mock).await;
        });

        let dir = tempfile::tempdir()?;
        let profile_dir = dir.path().join("profile");
        std::fs::create_dir_all(&profile_dir)?;
        let db_path = profile_dir.join("runtime.sqlite3");
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let secret_backend = Arc::new(InMemoryProtectedSecretBackend::default());
        let secret_backend_for_assert: Arc<dyn DynProtectedSecretBackend> = secret_backend.clone();
        let base_creds: Arc<dyn CredentialPoolPort> = Arc::new(LocalCredentialPool::empty());
        let web_runtime = Arc::new(ReloadableWebRetrievalRuntime::new(None));

        let control = ServiceWorkbenchWebSearchControl::new(
            false,
            store.clone(),
            secret_backend,
            base_creds,
            web_runtime.clone(),
            None,
        );

        let endpoint = format!("http://{addr}");

        // Initial snapshot is revision 0 and disabled.
        let initial = control.get_config().await.unwrap();
        assert_eq!(initial.revision, 0);
        assert!(!initial.config.enabled);
        assert!(!initial.config.has_secret);

        // Draft test with wrong key returns auth_failed.
        let bad_test = control
            .test_config(WorkbenchWebSearchTestRequest {
                provider: Some("tavily".to_owned()),
                endpoint: Some(endpoint.clone()),
                api_key_env: None,
                api_key: Some("tvly-wrong-key".to_owned()),
            })
            .await
            .unwrap();
        assert!(!bad_test.ok);
        assert_eq!(bad_test.status, "auth_failed");
        assert_eq!(bad_test.reason_code, "web.credential_rejected");

        // Draft test with valid key succeeds without incrementing revision.
        let good_test = control
            .test_config(WorkbenchWebSearchTestRequest {
                provider: Some("tavily".to_owned()),
                endpoint: Some(endpoint.clone()),
                api_key_env: None,
                api_key: Some(secret.clone()),
            })
            .await
            .unwrap();
        assert!(good_test.ok);
        assert_eq!(good_test.status, "ready");
        assert_eq!(control.get_config().await.unwrap().revision, 0);

        // Save enabled config with write-only secret and policy overrides.
        let saved = control
            .update_config(WorkbenchWebSearchConfigUpdateRequest {
                expected_revision: 0,
                enabled: true,
                provider: "tavily".to_owned(),
                endpoint: endpoint.clone(),
                api_key_env: Some("TAVILY_API_KEY".to_owned()),
                api_key: Some(secret.clone()),
                clear_secret: false,
                max_results: 6,
                safe_search: "strict".to_owned(),
                allowed_domains: vec!["docs.rs".to_owned()],
                blocked_domains: vec!["spam.example".to_owned()],
            })
            .await
            .unwrap();
        assert_eq!(saved.revision, 1);
        assert_eq!(saved.hot_reloaded, Some(true));
        assert!(saved.config.has_secret);
        let serialized = serde_json::to_string(&saved)?;
        assert!(!serialized.contains(&secret));

        // Raw secret must never be persisted in SQLite.
        let fenced_db = db_path.join("runtime-v0200.sqlite3");
        let db_bytes = std::fs::read(&fenced_db)?;
        assert!(
            !String::from_utf8_lossy(&db_bytes).contains(&secret),
            "raw secret leaked into SQLite"
        );
        let wal_path = db_path.join("runtime-v0200.sqlite3-wal");
        if wal_path.exists() {
            let wal_bytes = std::fs::read(&wal_path)?;
            assert!(
                !String::from_utf8_lossy(&wal_bytes).contains(&secret),
                "raw secret leaked into SQLite WAL"
            );
        }

        // Stale revision fails with Conflict.
        let conflict = control
            .update_config(WorkbenchWebSearchConfigUpdateRequest {
                expected_revision: 0,
                enabled: false,
                provider: "tavily".to_owned(),
                endpoint: endpoint.clone(),
                api_key_env: None,
                api_key: None,
                clear_secret: false,
                max_results: 5,
                safe_search: "moderate".to_owned(),
                allowed_domains: Vec::new(),
                blocked_domains: Vec::new(),
            })
            .await;
        assert!(matches!(
            conflict,
            Err(WorkbenchWebSearchControlError::Conflict(_))
        ));

        // Hot-reloaded runtime is active and saved credential pool resolves LocalEncryptedStore + Provider scope.
        assert!(
            web_runtime.snapshot().is_some(),
            "web runtime should be active"
        );
        let saved_stored = store
            .get_workbench_web_search_config()
            .await?
            .expect("saved config should exist");
        assert_eq!(saved_stored.max_results, 6);
        assert_eq!(saved_stored.safe_search, "strict");
        assert_eq!(saved_stored.allowed_domains, vec!["docs.rs"]);
        assert_eq!(saved_stored.blocked_domains, vec!["spam.example"]);
        assert!(
            !serde_json::to_string(&saved_stored)?.contains(&secret),
            "raw secret leaked into stored config row"
        );

        let pool: Arc<dyn CredentialPoolPort> = Arc::new(WorkbenchWebSearchCredentialPool {
            base: Arc::new(LocalCredentialPool::empty()),
            secret_backend: secret_backend_for_assert.clone(),
            api_key_env: saved_stored.api_key_env.clone(),
            has_secret_hint: saved_stored.secret_hint.is_some(),
        });
        let cred_meta = pool
            .get_metadata(CredentialLookupRequest {
                credential_ref: CredentialReference::new(WORKBENCH_WEB_SEARCH_CREDENTIAL_REF)?,
            })
            .await?
            .expect("workbench web search credential metadata should exist");
        assert_eq!(cred_meta.scope, CredentialScope::Provider);
        assert_eq!(cred_meta.kind, CredentialKind::ApiKey);
        assert_eq!(cred_meta.source, CredentialSource::LocalEncryptedStore);
        assert_eq!(cred_meta.state, CredentialState::Configured);

        let profile = WebRetrievalProfileConfig {
            enabled: true,
            provider: "tavily".to_owned(),
            credential_ref: WORKBENCH_WEB_SEARCH_CREDENTIAL_REF.to_owned(),
            ..WebRetrievalProfileConfig::default()
        };
        let live_client = TavilyWebRetrieval::new_with_endpoint(
            ValidatedWebConfig::try_from(&profile)?,
            pool,
            &endpoint,
        )?;
        let live_result = live_client
            .search(WebSearchRequest {
                input: WebSearchInput {
                    query: "serde".to_owned(),
                    max_results: 1,
                    search_depth: SearchDepth::Basic,
                    topic: SearchTopic::General,
                    include_domains: Vec::new(),
                    exclude_domains: Vec::new(),
                    time_range: None,
                    start_date: None,
                    end_date: None,
                    max_output_bytes: 4096,
                    country: None,
                    chunks_per_source: None,
                    queries: None,
                    search_provider: None,
                },
                deadline: OffsetDateTime::now_utc() + time::Duration::seconds(10),
            })
            .await?;
        assert_eq!(live_result.items.len(), 1);
        assert!(live_result.items[0].url.contains("docs.rs/serde"));

        let saved_probe = control
            .test_config(WorkbenchWebSearchTestRequest::default())
            .await
            .unwrap();
        assert!(
            saved_probe.ok,
            "saved secret probe should pass: {saved_probe:?}"
        );

        // Disabling detaches the runtime immediately.
        let disabled = control
            .update_config(WorkbenchWebSearchConfigUpdateRequest {
                expected_revision: 1,
                enabled: false,
                provider: "tavily".to_owned(),
                endpoint,
                api_key_env: None,
                api_key: None,
                clear_secret: true,
                max_results: 5,
                safe_search: "moderate".to_owned(),
                allowed_domains: Vec::new(),
                blocked_domains: Vec::new(),
            })
            .await
            .unwrap();
        assert_eq!(disabled.revision, 2);
        assert!(!disabled.config.enabled);
        assert!(!disabled.config.has_secret);
        assert!(web_runtime.snapshot().is_none());

        server_task.abort();
        Ok(())
    }
}
