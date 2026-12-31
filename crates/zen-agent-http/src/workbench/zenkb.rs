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
const MAX_KB_IDS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkbenchZenKbRetrievalConfig {
    pub mode: String,
    pub top_k: usize,
    pub score_threshold: f64,
    pub timeout_ms: u64,
    pub include_citations: bool,
}

impl Default for WorkbenchZenKbRetrievalConfig {
    fn default() -> Self {
        Self {
            mode: "hybrid".to_owned(),
            top_k: 8,
            score_threshold: 0.35,
            timeout_ms: 10_000,
            include_citations: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkbenchZenKbConfigView {
    pub enabled: bool,
    pub base_url: String,
    pub auth_mode: String,
    pub api_key_env: Option<String>,
    pub has_secret: bool,
    pub secret_hint: Option<String>,
    pub default_kb_ids: Vec<String>,
    pub retrieval: WorkbenchZenKbRetrievalConfig,
    pub expected_instance_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkbenchZenKbConfigSnapshot {
    pub revision: u64,
    pub config: WorkbenchZenKbConfigView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hot_reloaded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkbenchZenKbConfigUpdateRequest {
    pub expected_revision: u64,
    pub enabled: bool,
    pub base_url: String,
    pub auth_mode: String,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub clear_secret: bool,
    pub default_kb_ids: Vec<String>,
    pub retrieval: WorkbenchZenKbRetrievalConfig,
    pub expected_instance_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkbenchZenKbTestRequest {
    pub base_url: Option<String>,
    pub auth_mode: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchZenKbTestOutcome {
    pub ok: bool,
    pub status: String,
    pub reason_code: String,
    pub message: String,
    pub service_version: Option<String>,
    pub contract_version: Option<String>,
    pub instance_id: Option<String>,
    pub retrieval_ready: bool,
    pub collection_count: Option<usize>,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchZenKbCollectionItem {
    pub id: String,
    pub title: String,
    pub state: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchZenKbCollectionsOutcome {
    pub instance_id: Option<String>,
    pub collections: Vec<WorkbenchZenKbCollectionItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchZenKbControlError {
    InvalidInput(String),
    Conflict(String),
    Forbidden,
    Unavailable(String),
}

impl WorkbenchZenKbControlError {
    pub fn into_api_error(self) -> WorkbenchApiError {
        match self {
            Self::InvalidInput(_) => WorkbenchApiError::invalid_input(),
            Self::Conflict(message) => WorkbenchApiError::conflict(message),
            Self::Forbidden => {
                WorkbenchApiError::forbidden("ZenKB configuration is not available")
            }
            Self::Unavailable(_) => WorkbenchApiError::unavailable(),
        }
    }
}

#[axum::async_trait]
pub trait WorkbenchZenKbControlPort: Send + Sync {
    async fn get_config(&self) -> Result<WorkbenchZenKbConfigSnapshot, WorkbenchZenKbControlError>;

    async fn update_config(
        &self,
        request: WorkbenchZenKbConfigUpdateRequest,
    ) -> Result<WorkbenchZenKbConfigSnapshot, WorkbenchZenKbControlError>;

    async fn test_config(
        &self,
        request: WorkbenchZenKbTestRequest,
    ) -> Result<WorkbenchZenKbTestOutcome, WorkbenchZenKbControlError>;

    async fn list_collections(
        &self,
    ) -> Result<WorkbenchZenKbCollectionsOutcome, WorkbenchZenKbControlError>;
}

fn require_port(
    state: &WorkbenchState,
) -> Result<std::sync::Arc<dyn WorkbenchZenKbControlPort>, WorkbenchApiError> {
    state
        .zenkb_control
        .clone()
        .ok_or_else(WorkbenchApiError::unavailable)
}

fn validate_auth_mode(raw: &str) -> Result<(), WorkbenchApiError> {
    if matches!(raw, "bearer_env" | "bearer_secret" | "none") {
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

fn validate_base_url(raw: &str, allow_empty: bool) -> Result<String, WorkbenchApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if allow_empty {
            Ok(String::new())
        } else {
            Err(WorkbenchApiError::invalid_input())
        };
    }
    if trimmed != raw || trimmed.len() > MAX_URL_BYTES {
        return Err(WorkbenchApiError::invalid_input());
    }
    zen_agent_adapters::normalize_workbench_zenkb_endpoint(trimmed)
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    Ok(trimmed.to_owned())
}

fn validate_secret(raw: Option<String>, clear_secret: bool) -> Result<Option<String>, WorkbenchApiError> {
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

fn validate_retrieval(retrieval: &WorkbenchZenKbRetrievalConfig) -> Result<(), WorkbenchApiError> {
    if !matches!(retrieval.mode.as_str(), "hybrid" | "vector" | "keyword")
        || !(1..=20).contains(&retrieval.top_k)
        || !retrieval.score_threshold.is_finite()
        || !(0.0..=1.0).contains(&retrieval.score_threshold)
        || !(100..=60_000).contains(&retrieval.timeout_ms)
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    Ok(())
}

pub(crate) async fn get_config(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let snapshot = port
        .get_config()
        .await
        .map_err(WorkbenchZenKbControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "revision": snapshot.revision,
        "config": snapshot.config,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateZenKbBody {
    expected_revision: u64,
    enabled: bool,
    base_url: String,
    auth_mode: String,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    clear_secret: bool,
    #[serde(default)]
    default_kb_ids: Vec<String>,
    retrieval: WorkbenchZenKbRetrievalConfig,
    #[serde(default)]
    expected_instance_id: Option<String>,
}

pub(crate) async fn update_config(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<UpdateZenKbBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    validate_auth_mode(&body.auth_mode)?;
    let base_url = validate_base_url(&body.base_url, !body.enabled)?;
    let api_key_env = validate_env_name(body.api_key_env.as_deref())?;
    let api_key = validate_secret(body.api_key, body.clear_secret)?;
    validate_retrieval(&body.retrieval)?;
    if body.default_kb_ids.len() > MAX_KB_IDS {
        return Err(WorkbenchApiError::invalid_input());
    }
    for id in &body.default_kb_ids {
        if id.trim().is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
        if body.enabled {
            let parsed = uuid::Uuid::parse_str(id).map_err(|_| WorkbenchApiError::invalid_input())?;
            if parsed.is_nil() {
                return Err(WorkbenchApiError::invalid_input());
            }
        }
    }
    let expected_instance_id = match body.expected_instance_id {
        Some(ref raw) if !raw.trim().is_empty() => {
            let parsed =
                uuid::Uuid::parse_str(raw.trim()).map_err(|_| WorkbenchApiError::invalid_input())?;
            if parsed.is_nil() {
                return Err(WorkbenchApiError::invalid_input());
            }
            Some(parsed.to_string())
        }
        _ => None,
    };

    let snapshot = port
        .update_config(WorkbenchZenKbConfigUpdateRequest {
            expected_revision: body.expected_revision,
            enabled: body.enabled,
            base_url,
            auth_mode: body.auth_mode,
            api_key_env,
            api_key,
            clear_secret: body.clear_secret,
            default_kb_ids: body.default_kb_ids,
            retrieval: body.retrieval,
            expected_instance_id,
        })
        .await
        .map_err(WorkbenchZenKbControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "revision": snapshot.revision,
        "config": snapshot.config,
        "hot_reloaded": snapshot.hot_reloaded.unwrap_or(false),
    })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TestZenKbBody {
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    auth_mode: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

pub(crate) async fn test_config(
    State(state): State<WorkbenchState>,
    WorkbenchOptionalJson(body): WorkbenchOptionalJson<TestZenKbBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let req = if let Some(body) = body {
        let base_url = match body.base_url {
            Some(raw) => Some(validate_base_url(&raw, false)?),
            None => None,
        };
        if let Some(ref mode) = body.auth_mode {
            validate_auth_mode(mode)?;
        }
        let api_key_env = validate_env_name(body.api_key_env.as_deref())?;
        let api_key = validate_secret(body.api_key, false)?;
        if let Some(timeout_ms) = body.timeout_ms {
            if !(100..=60_000).contains(&timeout_ms) {
                return Err(WorkbenchApiError::invalid_input());
            }
        }
        WorkbenchZenKbTestRequest {
            base_url,
            auth_mode: body.auth_mode,
            api_key_env,
            api_key,
            timeout_ms: body.timeout_ms,
        }
    } else {
        WorkbenchZenKbTestRequest::default()
    };
    let outcome = port
        .test_config(req)
        .await
        .map_err(WorkbenchZenKbControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "result": outcome,
    })))
}

pub(crate) async fn list_collections(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let outcome = port
        .list_collections()
        .await
        .map_err(WorkbenchZenKbControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "instance_id": outcome.instance_id,
        "collections": outcome.collections,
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

    struct MockZenKbState {
        revision: u64,
        config: WorkbenchZenKbConfigView,
    }

    struct MockZenKbControl {
        state: Mutex<MockZenKbState>,
    }

    impl MockZenKbControl {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(MockZenKbState {
                    revision: 0,
                    config: WorkbenchZenKbConfigView {
                        enabled: false,
                        base_url: String::new(),
                        auth_mode: "bearer_env".to_owned(),
                        api_key_env: Some("ZENKB_API_KEY".to_owned()),
                        has_secret: false,
                        secret_hint: None,
                        default_kb_ids: Vec::new(),
                        retrieval: WorkbenchZenKbRetrievalConfig::default(),
                        expected_instance_id: None,
                    },
                }),
            })
        }
    }

    #[axum::async_trait]
    impl WorkbenchZenKbControlPort for MockZenKbControl {
        async fn get_config(
            &self,
        ) -> Result<WorkbenchZenKbConfigSnapshot, WorkbenchZenKbControlError> {
            let guard = self.state.lock().unwrap();
            Ok(WorkbenchZenKbConfigSnapshot {
                revision: guard.revision,
                config: guard.config.clone(),
                hot_reloaded: None,
            })
        }

        async fn update_config(
            &self,
            request: WorkbenchZenKbConfigUpdateRequest,
        ) -> Result<WorkbenchZenKbConfigSnapshot, WorkbenchZenKbControlError> {
            let mut guard = self.state.lock().unwrap();
            if request.expected_revision != guard.revision {
                return Err(WorkbenchZenKbControlError::Conflict(
                    "revision conflict".to_owned(),
                ));
            }
            let (has_secret, secret_hint) = if request.clear_secret {
                (false, None)
            } else if let Some(secret) = request.api_key {
                let tail = &secret[secret.len().saturating_sub(4)..];
                (true, Some(format!("***{tail}")))
            } else {
                (guard.config.has_secret, guard.config.secret_hint.clone())
            };
            guard.revision += 1;
            guard.config = WorkbenchZenKbConfigView {
                enabled: request.enabled,
                base_url: request.base_url,
                auth_mode: request.auth_mode,
                api_key_env: request.api_key_env,
                has_secret,
                secret_hint,
                default_kb_ids: request.default_kb_ids,
                retrieval: request.retrieval,
                expected_instance_id: request.expected_instance_id,
            };
            Ok(WorkbenchZenKbConfigSnapshot {
                revision: guard.revision,
                config: guard.config.clone(),
                hot_reloaded: Some(request.enabled),
            })
        }

        async fn test_config(
            &self,
            _request: WorkbenchZenKbTestRequest,
        ) -> Result<WorkbenchZenKbTestOutcome, WorkbenchZenKbControlError> {
            Ok(WorkbenchZenKbTestOutcome {
                ok: true,
                status: "ready".to_owned(),
                reason_code: "knowledge.backend_check_ready".to_owned(),
                message: "ZenKB ready".to_owned(),
                service_version: Some("1.0.0".to_owned()),
                contract_version: Some("3.0".to_owned()),
                instance_id: Some("11111111-1111-4111-8111-111111111111".to_owned()),
                retrieval_ready: true,
                collection_count: Some(1),
                latency_ms: 8,
            })
        }

        async fn list_collections(
            &self,
        ) -> Result<WorkbenchZenKbCollectionsOutcome, WorkbenchZenKbControlError> {
            Ok(WorkbenchZenKbCollectionsOutcome {
                instance_id: Some("11111111-1111-4111-8111-111111111111".to_owned()),
                collections: vec![WorkbenchZenKbCollectionItem {
                    id: "22222222-2222-4222-8222-222222222222".to_owned(),
                    title: "Engineering Docs".to_owned(),
                    state: "active".to_owned(),
                    updated_at: "2026-12-31T12:00:00Z".to_owned(),
                }],
            })
        }
    }

    #[tokio::test]
    async fn zenkb_endpoints_return_503_when_port_missing() {
        let (router, _app, _state) = fixture().await;
        for (method, path, body) in [
            (Method::GET, "/api/workbench/v1/config/zenkb", None),
            (
                Method::PUT,
                "/api/workbench/v1/config/zenkb",
                Some(json!({
                    "expected_revision": 0,
                    "enabled": false,
                    "base_url": "",
                    "auth_mode": "bearer_env",
                    "retrieval": {
                        "mode": "hybrid",
                        "top_k": 8,
                        "score_threshold": 0.35,
                        "timeout_ms": 10000,
                        "include_citations": true
                    }
                })),
            ),
            (Method::POST, "/api/workbench/v1/config/zenkb/test", None),
            (
                Method::GET,
                "/api/workbench/v1/config/zenkb/collections",
                None,
            ),
        ] {
            let (status, _, payload) = call(&router, method, path, body.as_ref()).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {payload}");
        }
    }

    #[tokio::test]
    async fn zenkb_crud_revision_conflict_redaction_test_and_collections() {
        let (_router, _app, state) = fixture().await;
        let router = router(state.with_zenkb_control(MockZenKbControl::new()));

        let (status, _, capabilities) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capabilities}");
        assert_eq!(capabilities["features"]["zenkb_config"], true);

        let raw_secret = "zkb-secret-token-9876";
        let (status, _, updated) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/zenkb",
            Some(&json!({
                "expected_revision": 0,
                "enabled": true,
                "base_url": "http://127.0.0.1:8080",
                "auth_mode": "bearer_secret",
                "api_key": raw_secret,
                "default_kb_ids": ["22222222-2222-4222-8222-222222222222"],
                "retrieval": {
                    "mode": "hybrid",
                    "top_k": 8,
                    "score_threshold": 0.35,
                    "timeout_ms": 10000,
                    "include_citations": true
                }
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
            "/api/workbench/v1/config/zenkb",
            Some(&json!({
                "expected_revision": 1,
                "enabled": true,
                "base_url": "http://example.com:8080",
                "auth_mode": "bearer_env",
                "default_kb_ids": ["22222222-2222-4222-8222-222222222222"],
                "retrieval": {
                    "mode": "hybrid",
                    "top_k": 8,
                    "score_threshold": 0.35,
                    "timeout_ms": 10000,
                    "include_citations": true
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

        // Reject stale revision.
        let (status, _, conflict) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/zenkb",
            Some(&json!({
                "expected_revision": 0,
                "enabled": false,
                "base_url": "",
                "auth_mode": "bearer_env",
                "default_kb_ids": [],
                "retrieval": {
                    "mode": "hybrid",
                    "top_k": 8,
                    "score_threshold": 0.35,
                    "timeout_ms": 10000,
                    "include_citations": true
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

        let (status, _, test_resp) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/config/zenkb/test",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{test_resp}");
        assert_eq!(test_resp["result"]["ok"], true);

        let (status, _, cols) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/config/zenkb/collections",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cols}");
        assert_eq!(cols["collections"].as_array().unwrap().len(), 1);
    }
}
