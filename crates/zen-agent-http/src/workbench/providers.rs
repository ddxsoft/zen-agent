use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    error::{WorkbenchApiError, WorkbenchJson, WorkbenchOptionalJson},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";
const MAX_PROVIDER_FIELD_BYTES: usize = 256;
const MAX_PROVIDER_URL_BYTES: usize = 2048;
const MAX_PROVIDER_SECRET_BYTES: usize = 4096;
const MAX_PROVIDER_MODELS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderStatus {
    pub provider: String,
    pub active_model: String,
    pub active_profile_name: Option<String>,
    pub base_url_redacted: Option<String>,
    pub runtime_implementation: String,
    pub configured_model_count: usize,
    pub latest_check_status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderModel {
    pub model: String,
    pub display_name: String,
    pub max_context_units: Option<u32>,
    pub supports_tools: bool,
    pub supports_streaming: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderModels {
    pub active_model: String,
    pub models: Vec<WorkbenchProviderModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderProfileSummary {
    pub profile_name: String,
    pub provider: String,
    pub active_model: String,
    pub base_url_redacted: Option<String>,
    pub model_count: usize,
    pub latest_check_status: Option<String>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub api_format: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub has_secret: bool,
    #[serde(default)]
    pub secret_hint: Option<String>,
    #[serde(default)]
    pub api_version: Option<String>,
    #[serde(default)]
    pub models: Vec<WorkbenchProviderModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderProfiles {
    pub active_profile_name: Option<String>,
    pub profiles: Vec<WorkbenchProviderProfileSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderModelSwitch {
    pub previous_model: String,
    pub status: WorkbenchProviderStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderProfileSwitch {
    pub previous_profile_name: Option<String>,
    pub status: WorkbenchProviderStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchProviderProfileUpsertRequest {
    pub expected_revision: Option<u64>,
    pub provider: String,
    pub api_format: Option<String>,
    pub base_url: Option<String>,
    pub api_version: Option<String>,
    pub api_key_env: Option<String>,
    pub api_key: Option<String>,
    pub clear_secret: bool,
    pub default_model: String,
    pub active_model: Option<String>,
    pub models: Vec<WorkbenchProviderModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderProfileUpsertOutcome {
    pub profile: WorkbenchProviderProfileSummary,
    pub status: WorkbenchProviderStatus,
    pub hot_reloaded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderProfileDeleteOutcome {
    pub deleted_profile_name: String,
    pub active_profile_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchProviderProfileTestOutcome {
    pub ok: bool,
    pub status: String,
    pub reason_code: String,
    pub message: String,
    pub checked_at: String,
    pub latency_ms: u64,
    pub latest_check_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchProviderControlError {
    InvalidInput,
    NotFound,
    Conflict(String),
    Forbidden,
    Unavailable,
}

impl WorkbenchProviderControlError {
    pub fn into_api_error(self) -> WorkbenchApiError {
        match self {
            Self::InvalidInput => WorkbenchApiError::invalid_input(),
            Self::NotFound => WorkbenchApiError::not_found(),
            Self::Conflict(message) => WorkbenchApiError::conflict(message),
            Self::Forbidden => WorkbenchApiError::forbidden("provider control is not available"),
            Self::Unavailable => WorkbenchApiError::unavailable(),
        }
    }
}

#[axum::async_trait]
pub trait WorkbenchProviderControlPort: Send + Sync {
    async fn get_provider_status(
        &self,
    ) -> Result<WorkbenchProviderStatus, WorkbenchProviderControlError>;

    async fn list_models(&self) -> Result<WorkbenchProviderModels, WorkbenchProviderControlError>;

    async fn switch_model(
        &self,
        model: &str,
    ) -> Result<WorkbenchProviderModelSwitch, WorkbenchProviderControlError>;

    async fn list_provider_profiles(
        &self,
    ) -> Result<WorkbenchProviderProfiles, WorkbenchProviderControlError>;

    async fn switch_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<WorkbenchProviderProfileSwitch, WorkbenchProviderControlError>;

    async fn upsert_provider_profile(
        &self,
        profile_name: &str,
        request: WorkbenchProviderProfileUpsertRequest,
    ) -> Result<WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderControlError>;

    async fn delete_provider_profile(
        &self,
        profile_name: &str,
        expected_revision: u64,
    ) -> Result<WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderControlError>;

    async fn test_provider_profile(
        &self,
        profile_name: &str,
    ) -> Result<WorkbenchProviderProfileTestOutcome, WorkbenchProviderControlError>;
}

pub fn redact_provider_base_url(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    let mut url = url::Url::parse(raw).ok()?;
    if !url.username().is_empty() {
        let _ = url.set_username("");
    }
    if url.password().is_some() {
        let _ = url.set_password(None);
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

fn require_port(
    state: &WorkbenchState,
) -> Result<std::sync::Arc<dyn WorkbenchProviderControlPort>, WorkbenchApiError> {
    state
        .provider_control
        .clone()
        .ok_or_else(WorkbenchApiError::unavailable)
}

pub(crate) async fn provider_status(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let status = port
        .get_provider_status()
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "status": status,
    })))
}

pub(crate) async fn provider_models(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let models = port
        .list_models()
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "active_model": models.active_model,
        "models": models.models,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SwitchModelBody {
    model: String,
}

fn validate_provider_field(raw: &str) -> Result<&str, WorkbenchApiError> {
    if raw.is_empty()
        || raw.trim() != raw
        || raw.len() > MAX_PROVIDER_FIELD_BYTES
        || raw.chars().any(char::is_control)
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    Ok(raw)
}

pub(crate) async fn switch_model(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<SwitchModelBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let model = validate_provider_field(&body.model)?;
    let outcome = port
        .switch_model(model)
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "previous_model": outcome.previous_model,
        "status": outcome.status,
    })))
}

pub(crate) async fn provider_profiles(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let profiles = port
        .list_provider_profiles()
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "active_profile_name": profiles.active_profile_name,
        "profiles": profiles.profiles,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SwitchProfileBody {
    profile_name: String,
}

pub(crate) async fn switch_provider_profile(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<SwitchProfileBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    validate_provider_field(&body.profile_name)?;
    let profile_name = zen_agent_domain::ProviderProfileName::new(body.profile_name)
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    let outcome = port
        .switch_provider_profile(profile_name.as_str())
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "previous_profile_name": outcome.previous_profile_name,
        "status": outcome.status,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpsertProfileBody {
    #[serde(default)]
    expected_revision: Option<u64>,
    provider: String,
    #[serde(default)]
    api_format: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_version: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    clear_secret: bool,
    default_model: String,
    #[serde(default)]
    active_model: Option<String>,
    #[serde(default)]
    models: Vec<WorkbenchProviderModel>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EmptyTestBody {}

fn validate_optional_env_name(raw: Option<&str>) -> Result<Option<String>, WorkbenchApiError> {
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

fn validate_optional_url(raw: Option<&str>) -> Result<Option<String>, WorkbenchApiError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed != raw
        || trimmed.len() > MAX_PROVIDER_URL_BYTES
        || trimmed.contains(['\\', '?', '#'])
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| WorkbenchApiError::invalid_input())?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port_or_known_default() == Some(0)
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    if parsed.scheme() == "http" {
        let is_loopback = match parsed.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(host)) => host == "localhost",
            None => false,
        };
        if !is_loopback {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    Ok(Some(trimmed.to_owned()))
}

fn parse_profile_name_path(
    path: Result<Path<String>, PathRejection>,
) -> Result<zen_agent_domain::ProviderProfileName, WorkbenchApiError> {
    let Path(raw) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    validate_provider_field(&raw)?;
    zen_agent_domain::ProviderProfileName::new(raw)
        .map_err(|_| WorkbenchApiError::invalid_input())
}

pub(crate) async fn upsert_provider_profile(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    WorkbenchJson(body): WorkbenchJson<UpsertProfileBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let profile_name = parse_profile_name_path(path)?;
    validate_provider_field(&body.provider)?;
    validate_provider_field(&body.default_model)?;
    if let Some(ref api_format) = body.api_format {
        validate_provider_field(api_format)?;
    }
    if let Some(ref api_version) = body.api_version {
        if !api_version.is_empty() {
            validate_provider_field(api_version)?;
        }
    }
    if let Some(ref active_model) = body.active_model {
        validate_provider_field(active_model)?;
    }
    let base_url = validate_optional_url(body.base_url.as_deref())?;
    let api_key_env = validate_optional_env_name(body.api_key_env.as_deref())?;
    let api_key = match body.api_key {
        Some(raw) => {
            if raw.trim().is_empty()
                || raw.len() > MAX_PROVIDER_SECRET_BYTES
                || raw.chars().any(char::is_control)
            {
                return Err(WorkbenchApiError::invalid_input());
            }
            if body.clear_secret {
                return Err(WorkbenchApiError::invalid_input());
            }
            Some(raw.trim().to_owned())
        }
        None => None,
    };
    if body.models.is_empty() || body.models.len() > MAX_PROVIDER_MODELS {
        return Err(WorkbenchApiError::invalid_input());
    }
    for model in &body.models {
        validate_provider_field(&model.model)?;
        validate_provider_field(&model.display_name)?;
    }
    if !body.models.iter().any(|m| m.model == body.default_model) {
        return Err(WorkbenchApiError::invalid_input());
    }
    if let Some(ref active) = body.active_model {
        if !body.models.iter().any(|m| m.model == *active) {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let outcome = port
        .upsert_provider_profile(
            profile_name.as_str(),
            WorkbenchProviderProfileUpsertRequest {
                expected_revision: body.expected_revision,
                provider: body.provider,
                api_format: body.api_format,
                base_url,
                api_version: body.api_version,
                api_key_env,
                api_key,
                clear_secret: body.clear_secret,
                default_model: body.default_model,
                active_model: body.active_model,
                models: body.models,
            },
        )
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "profile": outcome.profile,
        "status": outcome.status,
        "hot_reloaded": outcome.hot_reloaded,
    })))
}

pub(crate) async fn delete_provider_profile(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let profile_name = parse_profile_name_path(path)?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let mut expected_revision: Option<u64> = None;
    for (key, value) in params {
        if key != "expected_revision" || expected_revision.is_some() {
            return Err(WorkbenchApiError::invalid_input());
        }
        expected_revision = Some(
            value
                .parse::<u64>()
                .map_err(|_| WorkbenchApiError::invalid_input())?,
        );
    }
    let expected_revision = expected_revision.ok_or_else(WorkbenchApiError::invalid_input)?;
    let outcome = port
        .delete_provider_profile(profile_name.as_str(), expected_revision)
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "deleted_profile_name": outcome.deleted_profile_name,
        "active_profile_name": outcome.active_profile_name,
    })))
}

pub(crate) async fn test_provider_profile(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    WorkbenchOptionalJson(_body): WorkbenchOptionalJson<EmptyTestBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let profile_name = parse_profile_name_path(path)?;
    let outcome = port
        .test_provider_profile(profile_name.as_str())
        .await
        .map_err(WorkbenchProviderControlError::into_api_error)?;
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
    use super::{
        redact_provider_base_url, WorkbenchProviderControlError, WorkbenchProviderControlPort,
        WorkbenchProviderModel, WorkbenchProviderModelSwitch, WorkbenchProviderModels,
        WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderProfileSummary,
        WorkbenchProviderProfileSwitch, WorkbenchProviderProfileTestOutcome,
        WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderProfileUpsertRequest,
        WorkbenchProviderProfiles, WorkbenchProviderStatus,
    };
    use crate::workbench::router;

    #[derive(Default)]
    struct MockProviderState {
        active_model: String,
        active_profile_name: Option<String>,
        base_url: Option<String>,
        models: Vec<WorkbenchProviderModel>,
        profiles: Vec<WorkbenchProviderProfileSummary>,
    }

    struct MockProviderControl {
        state: Mutex<MockProviderState>,
    }

    impl MockProviderControl {
        fn new() -> Arc<Self> {
            let state = MockProviderState {
                active_model: "gpt-4o-mini".to_owned(),
                active_profile_name: Some("default".to_owned()),
                base_url: Some("https://user:secret@api.example/v1?api_key=sk-123#frag".to_owned()),
                models: vec![
                    WorkbenchProviderModel {
                        model: "gpt-4o-mini".to_owned(),
                        display_name: "GPT-4o mini".to_owned(),
                        max_context_units: Some(128000),
                        supports_tools: true,
                        supports_streaming: true,
                    },
                    WorkbenchProviderModel {
                        model: "gpt-4o".to_owned(),
                        display_name: "GPT-4o".to_owned(),
                        max_context_units: Some(128000),
                        supports_tools: true,
                        supports_streaming: false,
                    },
                ],
                profiles: vec![
                    WorkbenchProviderProfileSummary {
                        profile_name: "default".to_owned(),
                        provider: "openai".to_owned(),
                        active_model: "gpt-4o-mini".to_owned(),
                        base_url_redacted: Some("https://api.example/v1".to_owned()),
                        model_count: 2,
                        latest_check_status: Some("passed".to_owned()),
                        revision: 1,
                        api_format: "openai_compatible".to_owned(),
                        default_model: "gpt-4o-mini".to_owned(),
                        api_key_env: Some("OPENAI_API_KEY".to_owned()),
                        has_secret: false,
                        secret_hint: None,
                        api_version: None,
                        models: vec![
                            WorkbenchProviderModel {
                                model: "gpt-4o-mini".to_owned(),
                                display_name: "GPT-4o mini".to_owned(),
                                max_context_units: Some(128000),
                                supports_tools: true,
                                supports_streaming: true,
                            },
                            WorkbenchProviderModel {
                                model: "gpt-4o".to_owned(),
                                display_name: "GPT-4o".to_owned(),
                                max_context_units: Some(128000),
                                supports_tools: true,
                                supports_streaming: false,
                            },
                        ],
                    },
                    WorkbenchProviderProfileSummary {
                        profile_name: "backup".to_owned(),
                        provider: "taiyi".to_owned(),
                        active_model: "taiyi-pro".to_owned(),
                        base_url_redacted: None,
                        model_count: 1,
                        latest_check_status: None,
                        revision: 1,
                        api_format: "openai_compatible".to_owned(),
                        default_model: "taiyi-pro".to_owned(),
                        api_key_env: None,
                        has_secret: false,
                        secret_hint: None,
                        api_version: None,
                        models: vec![WorkbenchProviderModel {
                            model: "taiyi-pro".to_owned(),
                            display_name: "Taiyi Pro".to_owned(),
                            max_context_units: Some(128000),
                            supports_tools: true,
                            supports_streaming: true,
                        }],
                    },
                ],
            };
            Arc::new(Self {
                state: Mutex::new(state),
            })
        }

        fn status(&self, guard: &MockProviderState) -> WorkbenchProviderStatus {
            WorkbenchProviderStatus {
                provider: "openai".to_owned(),
                active_model: guard.active_model.clone(),
                active_profile_name: guard.active_profile_name.clone(),
                base_url_redacted: redact_provider_base_url(guard.base_url.as_deref()),
                runtime_implementation: "openai_compatible".to_owned(),
                configured_model_count: guard.models.len(),
                latest_check_status: Some("passed".to_owned()),
            }
        }
    }

    #[axum::async_trait]
    impl WorkbenchProviderControlPort for MockProviderControl {
        async fn get_provider_status(
            &self,
        ) -> Result<WorkbenchProviderStatus, WorkbenchProviderControlError> {
            let guard = self.state.lock().unwrap();
            Ok(self.status(&guard))
        }

        async fn list_models(
            &self,
        ) -> Result<WorkbenchProviderModels, WorkbenchProviderControlError> {
            let guard = self.state.lock().unwrap();
            Ok(WorkbenchProviderModels {
                active_model: guard.active_model.clone(),
                models: guard.models.clone(),
            })
        }

        async fn switch_model(
            &self,
            model: &str,
        ) -> Result<WorkbenchProviderModelSwitch, WorkbenchProviderControlError> {
            let mut guard = self.state.lock().unwrap();
            if !guard.models.iter().any(|entry| entry.model == model) {
                return Err(WorkbenchProviderControlError::InvalidInput);
            }
            let previous_model = std::mem::replace(&mut guard.active_model, model.to_owned());
            let status = self.status(&guard);
            Ok(WorkbenchProviderModelSwitch {
                previous_model,
                status,
            })
        }

        async fn list_provider_profiles(
            &self,
        ) -> Result<WorkbenchProviderProfiles, WorkbenchProviderControlError> {
            let guard = self.state.lock().unwrap();
            Ok(WorkbenchProviderProfiles {
                active_profile_name: guard.active_profile_name.clone(),
                profiles: guard.profiles.clone(),
            })
        }

        async fn switch_provider_profile(
            &self,
            profile_name: &str,
        ) -> Result<WorkbenchProviderProfileSwitch, WorkbenchProviderControlError> {
            let mut guard = self.state.lock().unwrap();
            let Some(profile) = guard
                .profiles
                .iter()
                .find(|profile| profile.profile_name == profile_name)
                .cloned()
            else {
                return Err(WorkbenchProviderControlError::NotFound);
            };
            let previous_profile_name =
                std::mem::replace(&mut guard.active_profile_name, Some(profile_name.to_owned()));
            guard.active_model = profile.active_model;
            let status = self.status(&guard);
            Ok(WorkbenchProviderProfileSwitch {
                previous_profile_name,
                status,
            })
        }

        async fn upsert_provider_profile(
            &self,
            profile_name: &str,
            request: WorkbenchProviderProfileUpsertRequest,
        ) -> Result<WorkbenchProviderProfileUpsertOutcome, WorkbenchProviderControlError> {
            let mut guard = self.state.lock().unwrap();
            let existing = guard
                .profiles
                .iter()
                .position(|p| p.profile_name == profile_name);
            let (next_rev, existing_has_secret, existing_hint) = match existing {
                Some(idx) => {
                    let p = &guard.profiles[idx];
                    if request.expected_revision != Some(p.revision) {
                        return Err(WorkbenchProviderControlError::Conflict(
                            "revision conflict".to_owned(),
                        ));
                    }
                    (p.revision + 1, p.has_secret, p.secret_hint.clone())
                }
                None => {
                    if request.expected_revision.is_some_and(|r| r != 0) {
                        return Err(WorkbenchProviderControlError::Conflict(
                            "revision conflict".to_owned(),
                        ));
                    }
                    (1, false, None)
                }
            };
            let (has_secret, secret_hint) = if request.clear_secret {
                (false, None)
            } else if let Some(ref secret) = request.api_key {
                let tail = &secret[secret.len().saturating_sub(4)..];
                (true, Some(format!("***{tail}")))
            } else {
                (existing_has_secret, existing_hint)
            };
            let active_model = request
                .active_model
                .unwrap_or_else(|| request.default_model.clone());
            let summary = WorkbenchProviderProfileSummary {
                profile_name: profile_name.to_owned(),
                provider: request.provider,
                active_model,
                base_url_redacted: redact_provider_base_url(request.base_url.as_deref()),
                model_count: request.models.len(),
                latest_check_status: None,
                revision: next_rev,
                api_format: request
                    .api_format
                    .unwrap_or_else(|| "openai_compatible".to_owned()),
                default_model: request.default_model,
                api_key_env: request.api_key_env,
                has_secret,
                secret_hint,
                api_version: request.api_version,
                models: request.models,
            };
            match existing {
                Some(idx) => guard.profiles[idx] = summary.clone(),
                None => guard.profiles.push(summary.clone()),
            }
            let hot_reloaded = guard.active_profile_name.as_deref() == Some(profile_name);
            let status = self.status(&guard);
            Ok(WorkbenchProviderProfileUpsertOutcome {
                profile: summary,
                status,
                hot_reloaded,
            })
        }

        async fn delete_provider_profile(
            &self,
            profile_name: &str,
            expected_revision: u64,
        ) -> Result<WorkbenchProviderProfileDeleteOutcome, WorkbenchProviderControlError> {
            let mut guard = self.state.lock().unwrap();
            let Some(idx) = guard
                .profiles
                .iter()
                .position(|p| p.profile_name == profile_name)
            else {
                return Err(WorkbenchProviderControlError::NotFound);
            };
            if guard.active_profile_name.as_deref() == Some(profile_name) {
                return Err(WorkbenchProviderControlError::Conflict(
                    "cannot delete active profile".to_owned(),
                ));
            }
            if guard.profiles[idx].revision != expected_revision {
                return Err(WorkbenchProviderControlError::Conflict(
                    "revision conflict".to_owned(),
                ));
            }
            guard.profiles.remove(idx);
            Ok(WorkbenchProviderProfileDeleteOutcome {
                deleted_profile_name: profile_name.to_owned(),
                active_profile_name: guard.active_profile_name.clone(),
            })
        }

        async fn test_provider_profile(
            &self,
            profile_name: &str,
        ) -> Result<WorkbenchProviderProfileTestOutcome, WorkbenchProviderControlError> {
            let mut guard = self.state.lock().unwrap();
            let Some(profile) = guard
                .profiles
                .iter_mut()
                .find(|p| p.profile_name == profile_name)
            else {
                return Err(WorkbenchProviderControlError::NotFound);
            };
            profile.latest_check_status = Some("ready".to_owned());
            Ok(WorkbenchProviderProfileTestOutcome {
                ok: true,
                status: "ready".to_owned(),
                reason_code: "provider.openai_compatible.check.ready".to_owned(),
                message: "Provider check succeeded".to_owned(),
                checked_at: "2026-12-31T12:00:00Z".to_owned(),
                latency_ms: 12,
                latest_check_status: "ready".to_owned(),
            })
        }
    }

    async fn router_with_mock(port: Arc<dyn WorkbenchProviderControlPort>) -> axum::Router {
        let (_router, _app, state) = fixture().await;
        router(state.with_provider_control(port))
    }

    #[test]
    fn redact_provider_base_url_strips_userinfo_query_and_fragment() {
        assert_eq!(
            redact_provider_base_url(Some(
                "https://user:secret@api.example/v1?api_key=sk-123#frag"
            )),
            Some("https://api.example/v1".to_owned())
        );
        assert_eq!(
            redact_provider_base_url(Some("http://api.example:8080/v1")),
            Some("http://api.example:8080/v1".to_owned())
        );
        assert_eq!(
            redact_provider_base_url(Some("https://user@api.example/v1")),
            Some("https://api.example/v1".to_owned())
        );
        assert_eq!(
            redact_provider_base_url(Some("https://:secret@api.example/v1")),
            Some("https://api.example/v1".to_owned())
        );
        assert_eq!(
            redact_provider_base_url(Some("https://api.example/v1/chat#frag?x=1")),
            Some("https://api.example/v1/chat".to_owned())
        );
        assert_eq!(redact_provider_base_url(Some("not a url")), None);
        assert_eq!(redact_provider_base_url(Some("  ")), None);
        assert_eq!(redact_provider_base_url(None), None);
    }

    #[tokio::test]
    async fn provider_endpoints_return_503_when_port_not_configured_and_capability_is_false() {
        let (router, _app, _state) = fixture().await;
        let (status, _, capabilities) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capabilities}");
        assert_eq!(capabilities["features"]["provider_control"], false);
        assert_eq!(capabilities["features"]["provider_config_write"], false);
        assert_eq!(capabilities["features"]["zenkb_config"], false);
        assert_eq!(capabilities["features"]["web_search_config"], false);
        assert_eq!(capabilities["features"]["skills_config_write"], false);
        assert_eq!(capabilities["features"]["mcp_config_write"], false);

        for (method, path, body) in [
            (Method::GET, "/api/workbench/v1/provider/status", None),
            (Method::GET, "/api/workbench/v1/provider/models", None),
            (
                Method::PUT,
                "/api/workbench/v1/provider/model",
                Some(json!({"model": "gpt-4o"})),
            ),
            (Method::GET, "/api/workbench/v1/provider/profiles", None),
            (
                Method::PUT,
                "/api/workbench/v1/provider/profile",
                Some(json!({"profile_name": "default"})),
            ),
        ] {
            let (status, _, payload) = call(&router, method, path, body.as_ref()).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {payload}");
            assert_eq!(payload["schema_version"], "zen.workbench.error/v1");
            assert_eq!(payload["error"], "workbench.unavailable");
        }
    }

    #[tokio::test]
    async fn provider_status_models_and_profiles_return_redacted_v1_payloads() {
        let port = MockProviderControl::new();
        let router = router_with_mock(port).await;

        let (status, _, capabilities) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capabilities}");
        assert_eq!(capabilities["features"]["provider_control"], true);

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/provider/status",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        let snapshot = &body["status"];
        assert_eq!(snapshot["provider"], "openai");
        assert_eq!(snapshot["active_model"], "gpt-4o-mini");
        assert_eq!(snapshot["active_profile_name"], "default");
        assert_eq!(snapshot["base_url_redacted"], "https://api.example/v1");
        assert_eq!(snapshot["runtime_implementation"], "openai_compatible");
        assert_eq!(snapshot["configured_model_count"], 2);
        assert_eq!(snapshot["latest_check_status"], "passed");
        let rendered = body.to_string();
        assert!(!rendered.contains("secret"), "{rendered}");
        assert!(!rendered.contains("sk-123"), "{rendered}");
        for forbidden in ["api_key", "secret_ref", "bootstrap_token"] {
            assert!(!rendered.contains(forbidden), "{forbidden}: {rendered}");
        }

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/provider/models",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["active_model"], "gpt-4o-mini");
        let models = body["models"].as_array().expect("models");
        assert_eq!(models.len(), 2);
        assert_eq!(models[1]["model"], "gpt-4o");
        assert_eq!(models[1]["display_name"], "GPT-4o");
        assert_eq!(models[1]["max_context_units"], 128000);
        assert_eq!(models[1]["supports_tools"], true);
        assert_eq!(models[1]["supports_streaming"], false);

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/provider/profiles",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["active_profile_name"], "default");
        let profiles = body["profiles"].as_array().expect("profiles");
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0]["profile_name"], "default");
        assert_eq!(profiles[0]["provider"], "openai");
        assert_eq!(profiles[0]["active_model"], "gpt-4o-mini");
        assert_eq!(profiles[0]["base_url_redacted"], "https://api.example/v1");
        assert_eq!(profiles[0]["model_count"], 2);
        assert_eq!(profiles[0]["latest_check_status"], "passed");
        assert_eq!(profiles[1]["profile_name"], "backup");
        assert!(profiles[1]["base_url_redacted"].is_null());
        assert!(profiles[1]["latest_check_status"].is_null());
    }

    #[tokio::test]
    async fn switch_model_and_profile_update_active_state_and_validate_inputs() {
        let port = MockProviderControl::new();
        let router = router_with_mock(port).await;

        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/model",
            Some(&json!({"model": "gpt-4o"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["previous_model"], "gpt-4o-mini");
        assert_eq!(body["status"]["active_model"], "gpt-4o");

        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/model",
            Some(&json!({"model": "unknown-model"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench.error/v1");
        assert_eq!(body["error"], "workbench.invalid_input");

        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/model",
            Some(&json!({"model": "gpt-4o", "unexpected": true})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");

        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/profile",
            Some(&json!({"profile_name": "backup"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["previous_profile_name"], "default");
        assert_eq!(body["status"]["active_profile_name"], "backup");
        assert_eq!(body["status"]["active_model"], "taiyi-pro");

        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/profile",
            Some(&json!({"profile_name": "missing"})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"], "workbench.not_found");

        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/profile",
            Some(&json!({"profile_name": "backup", "extra": 1})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");
    }

    #[tokio::test]
    async fn provider_requests_require_bearer_auth() {
        let router = router_with_mock(MockProviderControl::new()).await;
        let mut request = axum::http::Request::builder()
            .method(Method::GET)
            .uri("/api/workbench/v1/provider/status")
            .header(axum::http::header::HOST, super::super::test_support::HOST)
            .header(
                axum::http::header::ORIGIN,
                super::super::test_support::ALLOWED_ORIGIN,
            )
            .body(axum::body::Body::empty())
            .expect("request");
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            "127.0.0.1:50001".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = tower::ServiceExt::oneshot(router, request)
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn provider_profile_upsert_delete_test_enforce_revision_and_redact_secret() {
        let router = router_with_mock(MockProviderControl::new()).await;

        let (status, _, capabilities) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capabilities}");
        assert_eq!(capabilities["features"]["provider_config_write"], true);

        let raw_secret = "sk-super-secret-value-89ab";
        let (status, _, body) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/profiles/custom",
            Some(&json!({
                "expected_revision": 0,
                "provider": "openai_compatible",
                "base_url": "https://api.openai.com/v1",
                "api_key_env": "OPENAI_API_KEY",
                "api_key": raw_secret,
                "default_model": "gpt-4.1",
                "models": [{
                    "model": "gpt-4.1",
                    "display_name": "GPT-4.1",
                    "max_context_units": 128000,
                    "supports_tools": true,
                    "supports_streaming": true
                }]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["profile"]["revision"], 1);
        assert_eq!(body["profile"]["has_secret"], true);
        assert!(!body.to_string().contains(raw_secret));

        // Stale revision rejected with 409.
        let (status, _, conflict) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/provider/profiles/custom",
            Some(&json!({
                "expected_revision": 0,
                "provider": "openai_compatible",
                "default_model": "gpt-4.1",
                "models": [{
                    "model": "gpt-4.1",
                    "display_name": "GPT-4.1",
                    "max_context_units": 128000,
                    "supports_tools": true,
                    "supports_streaming": true
                }]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

        // Test endpoint updates check status.
        let (status, _, test_body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/provider/profiles/custom/test",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{test_body}");
        assert_eq!(test_body["result"]["ok"], true);
        assert_eq!(test_body["result"]["latest_check_status"], "ready");

        // Deleting active profile returns 409.
        let (status, _, body) = call(
            &router,
            Method::DELETE,
            "/api/workbench/v1/provider/profiles/default?expected_revision=1",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");

        // Deleting non-active profile succeeds with matching revision.
        let (status, _, body) = call(
            &router,
            Method::DELETE,
            "/api/workbench/v1/provider/profiles/custom?expected_revision=1",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["deleted_profile_name"], "custom");
    }
}
