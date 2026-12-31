use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    error::{WorkbenchApiError, WorkbenchJson, WorkbenchOptionalJson},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";
const MAX_URL_BYTES: usize = 2048;
const MAX_SECRET_BYTES: usize = 4096;
const MAX_DOMAINS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchWebSearchConfigView {
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub api_key_env: Option<String>,
    pub has_secret: bool,
    pub secret_hint: Option<String>,
    pub max_results: usize,
    pub safe_search: String,
    pub allowed_domains: Vec<String>,
    pub blocked_domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchWebSearchConfigSnapshot {
    pub revision: u64,
    pub config: WorkbenchWebSearchConfigView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hot_reloaded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchWebSearchConfigUpdateRequest {
    pub expected_revision: u64,
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub clear_secret: bool,
    pub max_results: usize,
    pub safe_search: String,
    pub allowed_domains: Vec<String>,
    pub blocked_domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkbenchWebSearchTestRequest {
    pub provider: Option<String>,
    pub endpoint: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchWebSearchTestOutcome {
    pub ok: bool,
    pub status: String,
    pub reason_code: String,
    pub message: String,
    pub provider: String,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchWebSearchControlError {
    InvalidInput(String),
    Conflict(String),
    Forbidden,
    Unavailable(String),
}

impl WorkbenchWebSearchControlError {
    pub fn into_api_error(self) -> WorkbenchApiError {
        match self {
            Self::InvalidInput(_) => WorkbenchApiError::invalid_input(),
            Self::Conflict(message) => WorkbenchApiError::conflict(message),
            Self::Forbidden => {
                WorkbenchApiError::forbidden("web search configuration is not available")
            }
            Self::Unavailable(_) => WorkbenchApiError::unavailable(),
        }
    }
}

#[axum::async_trait]
pub trait WorkbenchWebSearchControlPort: Send + Sync {
    async fn get_config(
        &self,
    ) -> Result<WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchControlError>;

    async fn update_config(
        &self,
        request: WorkbenchWebSearchConfigUpdateRequest,
    ) -> Result<WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchControlError>;

    async fn test_config(
        &self,
        request: WorkbenchWebSearchTestRequest,
    ) -> Result<WorkbenchWebSearchTestOutcome, WorkbenchWebSearchControlError>;
}

fn require_port(
    state: &WorkbenchState,
) -> Result<std::sync::Arc<dyn WorkbenchWebSearchControlPort>, WorkbenchApiError> {
    state
        .web_search_control
        .clone()
        .ok_or_else(WorkbenchApiError::unavailable)
}

fn validate_provider(raw: &str) -> Result<(), WorkbenchApiError> {
    if raw == "tavily" {
        Ok(())
    } else {
        Err(WorkbenchApiError::invalid_input())
    }
}

fn validate_safe_search(raw: &str) -> Result<(), WorkbenchApiError> {
    if matches!(raw, "off" | "moderate" | "strict") {
        Ok(())
    } else {
        Err(WorkbenchApiError::invalid_input())
    }
}

fn validate_env_name(raw: Option<&str>) -> Result<Option<String>, WorkbenchApiError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed != raw
        || trimmed.len() > 128
        || !trimmed
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    Ok(Some(trimmed.to_owned()))
}

fn validate_endpoint(raw: &str) -> Result<String, WorkbenchApiError> {
    if raw.trim().is_empty() || raw.len() > MAX_URL_BYTES {
        return Err(WorkbenchApiError::invalid_input());
    }
    zen_agent_adapters::normalize_workbench_web_search_endpoint(raw)
        .map_err(|_| WorkbenchApiError::invalid_input())
}

fn validate_secret(
    raw: Option<String>,
    clear_secret: bool,
) -> Result<Option<String>, WorkbenchApiError> {
    match raw {
        Some(value) => {
            if clear_secret
                || value.trim().is_empty()
                || value.len() > MAX_SECRET_BYTES
                || value.chars().any(char::is_control)
            {
                return Err(WorkbenchApiError::invalid_input());
            }
            Ok(Some(value.trim().to_owned()))
        }
        None => Ok(None),
    }
}

fn validate_domains(domains: Vec<String>) -> Result<Vec<String>, WorkbenchApiError> {
    if domains.len() > MAX_DOMAINS {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut normalized = Vec::with_capacity(domains.len());
    for raw in domains {
        let domain = zen_agent_domain::normalize_retrieval_domain(&raw)
            .map_err(|_| WorkbenchApiError::invalid_input())?;
        if !normalized.contains(&domain) {
            normalized.push(domain);
        }
    }
    Ok(normalized)
}

pub(crate) async fn get_config(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let snapshot = port
        .get_config()
        .await
        .map_err(WorkbenchWebSearchControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "revision": snapshot.revision,
        "config": snapshot.config,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateWebSearchBody {
    expected_revision: u64,
    enabled: bool,
    provider: String,
    endpoint: String,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    clear_secret: bool,
    max_results: usize,
    safe_search: String,
    #[serde(default)]
    allowed_domains: Vec<String>,
    #[serde(default)]
    blocked_domains: Vec<String>,
}

pub(crate) async fn update_config(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<UpdateWebSearchBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    validate_provider(&body.provider)?;
    let endpoint = validate_endpoint(&body.endpoint)?;
    let api_key_env = validate_env_name(body.api_key_env.as_deref())?;
    let api_key = validate_secret(body.api_key, body.clear_secret)?;
    if !(1..=20).contains(&body.max_results) {
        return Err(WorkbenchApiError::invalid_input());
    }
    validate_safe_search(&body.safe_search)?;
    let allowed_domains = validate_domains(body.allowed_domains)?;
    let blocked_domains = validate_domains(body.blocked_domains)?;

    let snapshot = port
        .update_config(WorkbenchWebSearchConfigUpdateRequest {
            expected_revision: body.expected_revision,
            enabled: body.enabled,
            provider: body.provider,
            endpoint,
            api_key_env,
            api_key,
            clear_secret: body.clear_secret,
            max_results: body.max_results,
            safe_search: body.safe_search,
            allowed_domains,
            blocked_domains,
        })
        .await
        .map_err(WorkbenchWebSearchControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "revision": snapshot.revision,
        "config": snapshot.config,
        "hot_reloaded": snapshot.hot_reloaded.unwrap_or(false),
    })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TestWebSearchBody {
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
}

pub(crate) async fn test_config(
    State(state): State<WorkbenchState>,
    WorkbenchOptionalJson(body): WorkbenchOptionalJson<TestWebSearchBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let req = if let Some(body) = body {
        if let Some(ref provider) = body.provider {
            validate_provider(provider)?;
        }
        let endpoint = match body.endpoint {
            Some(raw) => Some(validate_endpoint(&raw)?),
            None => None,
        };
        let api_key_env = validate_env_name(body.api_key_env.as_deref())?;
        let api_key = validate_secret(body.api_key, false)?;
        WorkbenchWebSearchTestRequest {
            provider: body.provider,
            endpoint,
            api_key_env,
            api_key,
        }
    } else {
        WorkbenchWebSearchTestRequest::default()
    };
    let outcome = port
        .test_config(req)
        .await
        .map_err(WorkbenchWebSearchControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "result": outcome,
    })))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::http::{Method, StatusCode};
    use serde_json::json;

    use super::super::test_support::{call, fixture};
    use super::*;
    use crate::workbench::router;

    struct MockWebSearchState {
        revision: u64,
        config: WorkbenchWebSearchConfigView,
    }

    struct MockWebSearchControl {
        state: Mutex<MockWebSearchState>,
    }

    impl MockWebSearchControl {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(MockWebSearchState {
                    revision: 0,
                    config: WorkbenchWebSearchConfigView {
                        enabled: false,
                        provider: "tavily".to_owned(),
                        endpoint: "https://api.tavily.com".to_owned(),
                        api_key_env: Some("TAVILY_API_KEY".to_owned()),
                        has_secret: false,
                        secret_hint: None,
                        max_results: 5,
                        safe_search: "moderate".to_owned(),
                        allowed_domains: Vec::new(),
                        blocked_domains: Vec::new(),
                    },
                }),
            })
        }
    }

    #[axum::async_trait]
    impl WorkbenchWebSearchControlPort for MockWebSearchControl {
        async fn get_config(
            &self,
        ) -> Result<WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchControlError> {
            let guard = self.state.lock().unwrap();
            Ok(WorkbenchWebSearchConfigSnapshot {
                revision: guard.revision,
                config: guard.config.clone(),
                hot_reloaded: None,
            })
        }

        async fn update_config(
            &self,
            request: WorkbenchWebSearchConfigUpdateRequest,
        ) -> Result<WorkbenchWebSearchConfigSnapshot, WorkbenchWebSearchControlError> {
            let mut guard = self.state.lock().unwrap();
            if request.expected_revision != guard.revision {
                return Err(WorkbenchWebSearchControlError::Conflict(
                    "revision conflict".to_owned(),
                ));
            }
            let (has_secret, secret_hint) = if request.clear_secret {
                (false, None)
            } else if let Some(secret) = request.api_key {
                let tail = &secret[secret.len().saturating_sub(4)..];
                (true, Some(format!("tvl...{tail}")))
            } else {
                (guard.config.has_secret, guard.config.secret_hint.clone())
            };
            guard.revision += 1;
            guard.config = WorkbenchWebSearchConfigView {
                enabled: request.enabled,
                provider: request.provider,
                endpoint: request.endpoint,
                api_key_env: request.api_key_env,
                has_secret,
                secret_hint,
                max_results: request.max_results,
                safe_search: request.safe_search,
                allowed_domains: request.allowed_domains,
                blocked_domains: request.blocked_domains,
            };
            Ok(WorkbenchWebSearchConfigSnapshot {
                revision: guard.revision,
                config: guard.config.clone(),
                hot_reloaded: Some(request.enabled),
            })
        }

        async fn test_config(
            &self,
            _request: WorkbenchWebSearchTestRequest,
        ) -> Result<WorkbenchWebSearchTestOutcome, WorkbenchWebSearchControlError> {
            Ok(WorkbenchWebSearchTestOutcome {
                ok: true,
                status: "ready".to_owned(),
                reason_code: "web.check_ready".to_owned(),
                message: "Web search connectivity succeeded".to_owned(),
                provider: "tavily".to_owned(),
                latency_ms: 14,
            })
        }
    }

    #[tokio::test]
    async fn web_search_endpoints_return_503_when_port_missing() {
        let (router, _app, _state) = fixture().await;
        for (method, path, body) in [
            (Method::GET, "/api/workbench/v1/config/web-search", None),
            (
                Method::PUT,
                "/api/workbench/v1/config/web-search",
                Some(json!({
                    "expected_revision": 0,
                    "enabled": false,
                    "provider": "tavily",
                    "endpoint": "https://api.tavily.com",
                    "max_results": 5,
                    "safe_search": "moderate"
                })),
            ),
            (
                Method::POST,
                "/api/workbench/v1/config/web-search/test",
                None,
            ),
        ] {
            let (status, _, payload) = call(&router, method, path, body.as_ref()).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {payload}");
        }
    }

    #[tokio::test]
    async fn web_search_crud_validation_conflict_redaction_and_test() {
        let (_router, _app, state) = fixture().await;
        let router = router(state.with_web_search_control(MockWebSearchControl::new()));

        let (status, _, capabilities) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capabilities}");
        assert_eq!(capabilities["features"]["web_search_config"], true);

        let raw_secret = "tvly-super-secret-value-4321";
        let (status, _, updated) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/web-search",
            Some(&json!({
                "expected_revision": 0,
                "enabled": true,
                "provider": "tavily",
                "endpoint": "https://api.tavily.com",
                "api_key": raw_secret,
                "max_results": 8,
                "safe_search": "strict",
                "allowed_domains": ["docs.rs"],
                "blocked_domains": ["spam.example"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["revision"], 1);
        assert_eq!(updated["config"]["has_secret"], true);
        assert_eq!(updated["hot_reloaded"], true);
        assert!(!updated.to_string().contains(raw_secret));

        // Reject plain HTTP to non-loopback host.
        let (status, _, bad) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/web-search",
            Some(&json!({
                "expected_revision": 1,
                "enabled": true,
                "provider": "tavily",
                "endpoint": "http://api.tavily.com",
                "max_results": 5,
                "safe_search": "moderate"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

        // Reject stale revision.
        let (status, _, conflict) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/web-search",
            Some(&json!({
                "expected_revision": 0,
                "enabled": false,
                "provider": "tavily",
                "endpoint": "https://api.tavily.com",
                "max_results": 5,
                "safe_search": "moderate"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

        let (status, _, test_resp) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/config/web-search/test",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{test_resp}");
        assert_eq!(test_resp["result"]["ok"], true);
    }
}
