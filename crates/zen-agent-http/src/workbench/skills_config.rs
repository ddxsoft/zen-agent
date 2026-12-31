use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    error::{WorkbenchApiError, WorkbenchJson},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";
const MAX_EXTRA_DIRS: usize = 16;
const MAX_DIR_BYTES: usize = 1024;
const MAX_DEFAULT_SKILLS: usize = 64;
const MAX_SKILL_NAME_BYTES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchSkillsConfigView {
    pub extra_dirs: Vec<String>,
    pub auto_refresh_catalog: bool,
    pub default_workspace_skills: Vec<String>,
    #[serde(default)]
    pub allowed_roots: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkbenchSkillsConfigSnapshot {
    pub revision: u64,
    pub config: WorkbenchSkillsConfigView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hot_reloaded: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchSkillsConfigUpdateRequest {
    pub expected_revision: u64,
    pub extra_dirs: Vec<String>,
    pub auto_refresh_catalog: bool,
    pub default_workspace_skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchSkillsControlError {
    InvalidInput(String),
    Conflict(String),
    Forbidden,
    Unavailable(String),
}

impl WorkbenchSkillsControlError {
    pub fn into_api_error(self) -> WorkbenchApiError {
        match self {
            Self::InvalidInput(_) => WorkbenchApiError::invalid_input(),
            Self::Conflict(message) => WorkbenchApiError::conflict(message),
            Self::Forbidden => {
                WorkbenchApiError::forbidden("skills configuration is not available")
            }
            Self::Unavailable(_) => WorkbenchApiError::unavailable(),
        }
    }
}

#[axum::async_trait]
pub trait WorkbenchSkillsControlPort: Send + Sync {
    async fn get_config(&self) -> Result<WorkbenchSkillsConfigSnapshot, WorkbenchSkillsControlError>;

    async fn update_config(
        &self,
        request: WorkbenchSkillsConfigUpdateRequest,
    ) -> Result<WorkbenchSkillsConfigSnapshot, WorkbenchSkillsControlError>;
}

fn require_port(
    state: &WorkbenchState,
) -> Result<std::sync::Arc<dyn WorkbenchSkillsControlPort>, WorkbenchApiError> {
    state
        .skills_control
        .clone()
        .ok_or_else(WorkbenchApiError::unavailable)
}

fn validate_extra_dirs(dirs: Vec<String>) -> Result<Vec<String>, WorkbenchApiError> {
    if dirs.len() > MAX_EXTRA_DIRS {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut out = Vec::with_capacity(dirs.len());
    for raw in dirs {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_DIR_BYTES
            || trimmed.chars().any(char::is_control)
        {
            return Err(WorkbenchApiError::invalid_input());
        }
        let value = trimmed.to_owned();
        if !out.contains(&value) {
            out.push(value);
        }
    }
    Ok(out)
}

fn validate_default_skills(skills: Vec<String>) -> Result<Vec<String>, WorkbenchApiError> {
    if skills.len() > MAX_DEFAULT_SKILLS {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut out = Vec::with_capacity(skills.len());
    for raw in skills {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed != raw
            || trimmed.len() > MAX_SKILL_NAME_BYTES
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(WorkbenchApiError::invalid_input());
        }
        if !out.contains(&raw) {
            out.push(raw);
        }
    }
    Ok(out)
}

pub(crate) async fn get_config(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let snapshot = port
        .get_config()
        .await
        .map_err(WorkbenchSkillsControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "revision": snapshot.revision,
        "config": snapshot.config,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateSkillsBody {
    expected_revision: u64,
    #[serde(default)]
    extra_dirs: Vec<String>,
    auto_refresh_catalog: bool,
    #[serde(default)]
    default_workspace_skills: Vec<String>,
}

pub(crate) async fn update_config(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<UpdateSkillsBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let port = require_port(&state)?;
    let extra_dirs = validate_extra_dirs(body.extra_dirs)?;
    let default_workspace_skills = validate_default_skills(body.default_workspace_skills)?;
    let snapshot = port
        .update_config(WorkbenchSkillsConfigUpdateRequest {
            expected_revision: body.expected_revision,
            extra_dirs,
            auto_refresh_catalog: body.auto_refresh_catalog,
            default_workspace_skills,
        })
        .await
        .map_err(WorkbenchSkillsControlError::into_api_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "revision": snapshot.revision,
        "config": snapshot.config,
        "hot_reloaded": snapshot.hot_reloaded.unwrap_or(false),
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

    struct MockSkillsControl {
        state: Mutex<(u64, WorkbenchSkillsConfigView)>,
    }

    impl MockSkillsControl {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new((
                    0,
                    WorkbenchSkillsConfigView {
                        extra_dirs: Vec::new(),
                        auto_refresh_catalog: true,
                        default_workspace_skills: Vec::new(),
                        allowed_roots: vec!["workspace".to_owned(), "profile".to_owned()],
                    },
                )),
            })
        }
    }

    #[axum::async_trait]
    impl WorkbenchSkillsControlPort for MockSkillsControl {
        async fn get_config(
            &self,
        ) -> Result<WorkbenchSkillsConfigSnapshot, WorkbenchSkillsControlError> {
            let guard = self.state.lock().unwrap();
            Ok(WorkbenchSkillsConfigSnapshot {
                revision: guard.0,
                config: guard.1.clone(),
                hot_reloaded: None,
            })
        }

        async fn update_config(
            &self,
            request: WorkbenchSkillsConfigUpdateRequest,
        ) -> Result<WorkbenchSkillsConfigSnapshot, WorkbenchSkillsControlError> {
            let mut guard = self.state.lock().unwrap();
            if request.expected_revision != guard.0 {
                return Err(WorkbenchSkillsControlError::Conflict(
                    "revision conflict".to_owned(),
                ));
            }
            guard.0 += 1;
            guard.1.extra_dirs = request.extra_dirs;
            guard.1.auto_refresh_catalog = request.auto_refresh_catalog;
            guard.1.default_workspace_skills = request.default_workspace_skills;
            Ok(WorkbenchSkillsConfigSnapshot {
                revision: guard.0,
                config: guard.1.clone(),
                hot_reloaded: Some(true),
            })
        }
    }

    #[tokio::test]
    async fn skills_config_endpoints_return_503_when_port_missing() {
        let (router, _app, _state) = fixture().await;
        for (method, path, body) in [
            (Method::GET, "/api/workbench/v1/config/skills", None),
            (
                Method::PUT,
                "/api/workbench/v1/config/skills",
                Some(json!({
                    "expected_revision": 0,
                    "extra_dirs": [],
                    "auto_refresh_catalog": true,
                    "default_workspace_skills": []
                })),
            ),
        ] {
            let (status, _, payload) = call(&router, method, path, body.as_ref()).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}: {payload}");
        }
    }

    #[tokio::test]
    async fn skills_config_crud_validation_and_conflict() {
        let (_router, _app, state) = fixture().await;
        let router = router(state.with_skills_control(MockSkillsControl::new()));

        let (status, _, capabilities) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/capabilities",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{capabilities}");
        assert_eq!(capabilities["features"]["skills_config_write"], true);

        let (status, _, updated) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/skills",
            Some(&json!({
                "expected_revision": 0,
                "extra_dirs": ["team-skills"],
                "auto_refresh_catalog": true,
                "default_workspace_skills": ["research"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["revision"], 1);
        assert_eq!(updated["hot_reloaded"], true);
        assert_eq!(updated["config"]["extra_dirs"], json!(["team-skills"]));

        // Stale revision returns 409.
        let (status, _, conflict) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/skills",
            Some(&json!({
                "expected_revision": 0,
                "extra_dirs": [],
                "auto_refresh_catalog": true,
                "default_workspace_skills": []
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

        // Invalid skill name returns 400.
        let (status, _, bad) = call(
            &router,
            Method::PUT,
            "/api/workbench/v1/config/skills",
            Some(&json!({
                "expected_revision": 1,
                "extra_dirs": [],
                "auto_refresh_catalog": true,
                "default_workspace_skills": ["bad skill name!"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}
