use std::collections::HashSet;

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_app::{
    ConfirmSkillUseRequest, DetachSessionSkillRequest, GetSessionSkillStateRequest,
    GetSessionSkillUsageRequest, ListSkillCatalogRequest, PrepareSkillUseRequest,
    SessionSkillAttachmentServiceError, SessionSkillAttachmentServiceErrorKind,
    SessionSkillOperatorSource, SkillUsageError, SkillUsageErrorKind, SkillUseOutcome,
};

use super::{
    error::WorkbenchApiError,
    sessions::{map_app_error, require_session},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";

fn map_usage_error(error: SkillUsageError) -> WorkbenchApiError {
    match error.kind() {
        SkillUsageErrorKind::InvalidArgument => WorkbenchApiError::invalid_input(),
        SkillUsageErrorKind::NotFound => WorkbenchApiError::not_found(),
        SkillUsageErrorKind::Unavailable => WorkbenchApiError::unavailable(),
    }
}

fn map_attachment_error(error: SessionSkillAttachmentServiceError) -> WorkbenchApiError {
    match error.kind() {
        SessionSkillAttachmentServiceErrorKind::InvalidArgument => {
            WorkbenchApiError::invalid_input()
        }
        SessionSkillAttachmentServiceErrorKind::NotFound => WorkbenchApiError::not_found(),
        SessionSkillAttachmentServiceErrorKind::Conflict => {
            WorkbenchApiError::conflict("session skill state changed")
        }
        SessionSkillAttachmentServiceErrorKind::Unavailable
        | SessionSkillAttachmentServiceErrorKind::Internal => WorkbenchApiError::unavailable(),
    }
}

fn session_skill_state_value(
    snapshot: &zen_agent_app::SessionSkillStateSnapshot,
) -> Value {
    json!({
        "session_id": snapshot.session_id(),
        "revision": snapshot.revision(),
        "active_stage": snapshot.active_stage(),
        "active": snapshot
            .active()
            .iter()
            .map(|attachment| json!({
                "skill_name": attachment.stable_skill_name(),
                "content_identity_digest": attachment.content_identity_digest(),
                "proposal_id": attachment.proposal_id(),
                "attached_by": attachment.attached_by(),
                "attached_at_unix_secs": attachment.attached_at_unix_secs(),
            }))
            .collect::<Vec<_>>(),
        "pending": snapshot
            .pending()
            .iter()
            .map(|proposal| json!({
                "proposal_id": proposal.proposal_id(),
                "skill_name": proposal.stable_skill_name(),
                "status": proposal.status(),
                "content_identity_digest": proposal.content_identity_digest(),
                "created_at_unix_secs": proposal.created_at_unix_secs(),
                "expires_at_unix_secs": proposal.expires_at_unix_secs(),
                "reason_codes": proposal.reason_codes(),
            }))
            .collect::<Vec<_>>(),
        "updated_at_unix_secs": snapshot.updated_at_unix_secs(),
    })
}

fn parse_query_keys(
    params: Vec<(String, String)>,
    allowed: &[&str],
) -> Result<std::collections::HashMap<String, String>, WorkbenchApiError> {
    let mut seen = HashSet::new();
    let mut values = std::collections::HashMap::new();
    for (key, value) in params {
        if !allowed.contains(&key.as_str()) || !seen.insert(key.clone()) {
            return Err(WorkbenchApiError::invalid_input());
        }
        values.insert(key, value);
    }
    Ok(values)
}

fn parse_bool_flag(value: Option<&String>) -> Result<bool, WorkbenchApiError> {
    match value.map(String::as_str) {
        None => Ok(false),
        Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(WorkbenchApiError::invalid_input()),
    }
}

pub(crate) async fn catalog(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(params, &["refresh", "workspace_id"])?;
    let refresh = parse_bool_flag(query.get("refresh"))?;
    let bootstrap_workspace = zen_agent_app::build_bootstrap_workspace();
    let workspace = match query.get("workspace_id") {
        Some(workspace_id) if workspace_id == &bootstrap_workspace.0 => bootstrap_workspace,
        Some(_) => return Err(WorkbenchApiError::invalid_input()),
        None => bootstrap_workspace,
    };
    let projection = state
        .app
        .extensions()
        .list_skill_catalog_for_workspace(&workspace, ListSkillCatalogRequest { refresh })
        .await
        .map_err(map_app_error)?;
    let items = projection
        .entries()
        .iter()
        .map(|entry| {
            json!({
                "skill_name": entry.identity().stable_name(),
                "display_name": entry.display_name(),
                "description": entry.description(),
                "package_version": entry.package_version(),
                "manifest_sha256": entry.manifest_sha256(),
                "stages": entry.stages(),
                "exclusive_group": entry.exclusive_group(),
                "availability": serde_json::to_value(entry.availability()).unwrap_or(Value::Null),
                "is_attachable": entry.is_attachable(),
                "runtime_state": entry.runtime_state(),
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "workspace_id": workspace.0,
        "items": items,
    })))
}

pub(crate) async fn list_session_skills(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(params, &["refresh"])?;
    let refresh = parse_bool_flag(query.get("refresh"))?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    if refresh {
        state
            .app
            .extensions()
            .get_session_skill_usage(GetSessionSkillUsageRequest {
                session_id: uuid.to_string(),
                page_size: 1,
                page_token: None,
                refresh: true,
            })
            .await
            .map_err(map_usage_error)?;
    }
    let snapshot = state
        .app
        .extensions()
        .get_session_skill_state(GetSessionSkillStateRequest {
            session_id: uuid.to_string(),
        })
        .await
        .map_err(map_attachment_error)?;
    let mut body = session_skill_state_value(&snapshot);
    body["schema_version"] = json!(WORKBENCH_SCHEMA_VERSION);
    Ok(Json(body))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrepareSkillBody {
    skill_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmSkillBody {
    skill_name: String,
    proposal_id: String,
    expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageSkillBody {
    stage: Value,
    expected_revision: u64,
}

fn validate_skill_name(raw: &str) -> Result<String, WorkbenchApiError> {
    let parsed = zen_agent_domain::SessionSkillName::new(raw)
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    Ok(parsed.as_str().to_owned())
}

fn validate_detach_skill_name(raw: &str) -> Result<String, WorkbenchApiError> {
    if raw.is_empty()
        || raw.trim() != raw
        || raw.len() > 128
        || raw.chars().any(char::is_control)
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    if zen_agent_domain::SessionSkillName::new(raw).is_ok()
        || zen_agent_domain::SessionSkillName::from_stored_name(raw.to_owned()).is_ok()
    {
        Ok(raw.to_owned())
    } else {
        Err(WorkbenchApiError::invalid_input())
    }
}

pub(crate) async fn prepare_skill(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    crate::workbench::error::WorkbenchJson(body): crate::workbench::error::WorkbenchJson<
        PrepareSkillBody,
    >,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let skill_name = validate_skill_name(&body.skill_name)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let review = state
        .app
        .extensions()
        .prepare_skill_use(PrepareSkillUseRequest {
            session_id: uuid.to_string(),
            skill_name,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
        .map_err(map_usage_error)?;
    let mut value = serde_json::to_value(&review).map_err(|_| WorkbenchApiError::unavailable())?;
    value["schema_version"] = json!(WORKBENCH_SCHEMA_VERSION);
    Ok(Json(value))
}

pub(crate) async fn confirm_skill(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    crate::workbench::error::WorkbenchJson(body): crate::workbench::error::WorkbenchJson<
        ConfirmSkillBody,
    >,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let skill_name = validate_skill_name(&body.skill_name)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let mutation = state
        .app
        .extensions()
        .confirm_skill_use(ConfirmSkillUseRequest {
            session_id: uuid.to_string(),
            skill_name,
            proposal_id: body.proposal_id,
            expected_revision: body.expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
        .map_err(map_usage_error)?;
    if matches!(
        mutation.outcome,
        SkillUseOutcome::Conflict | SkillUseOutcome::Stale | SkillUseOutcome::Expired
    ) {
        return Err(WorkbenchApiError::conflict("skill proposal or revision changed"));
    }
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": mutation.session_id,
        "skill_name": mutation.skill_name,
        "outcome": mutation.outcome.as_str(),
        "reason_codes": mutation.reason_codes,
        "primary_action": mutation.primary_action.as_str(),
        "human_summary": mutation.human_summary,
        "state": session_skill_state_value(&mutation.state),
    })))
}

pub(crate) async fn detach_skill(
    State(state): State<WorkbenchState>,
    path: Result<Path<(String, String)>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path((session_id, skill_name)) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(params, &["expected_revision"])?;
    let expected_revision = query
        .get("expected_revision")
        .ok_or_else(WorkbenchApiError::invalid_input)?
        .parse::<u64>()
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    let skill_name = validate_detach_skill_name(&skill_name)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let mutation = state
        .app
        .extensions()
        .detach_session_skill(DetachSessionSkillRequest {
            session_id: uuid.to_string(),
            skill_name,
            expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
        .map_err(map_attachment_error)?;
    if mutation.posture() == "revision_conflict" {
        return Err(WorkbenchApiError::conflict("session skill state changed"));
    }
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "posture": mutation.posture(),
        "reason_code": mutation.reason_code(),
        "state": session_skill_state_value(mutation.state()),
    })))
}

pub(crate) async fn set_skill_stage(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    crate::workbench::error::WorkbenchJson(body): crate::workbench::error::WorkbenchJson<
        StageSkillBody,
    >,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let stage = match body.stage {
        Value::Null => None,
        Value::String(value) => {
            if value.trim().is_empty() {
                return Err(WorkbenchApiError::invalid_input());
            }
            Some(value)
        }
        _ => return Err(WorkbenchApiError::invalid_input()),
    };
    let (uuid, _) = require_session(&state, &session_id).await?;
    let mutation = state
        .app
        .extensions()
        .set_session_skill_stage(
            uuid.to_string(),
            stage,
            body.expected_revision,
        )
        .await
        .map_err(map_attachment_error)?;
    if mutation.posture() == "revision_conflict" {
        return Err(WorkbenchApiError::conflict("session skill state changed"));
    }
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "posture": mutation.posture(),
        "reason_code": mutation.reason_code(),
        "state": session_skill_state_value(mutation.state()),
    })))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use serde_json::json;

    use super::super::test_support::{call, fixture_with_skill_catalog};

    async fn create_session(router: &axum::Router) -> String {
        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{body}");
        body["session_id"].as_str().unwrap().to_owned()
    }

    #[tokio::test]
    async fn skills_catalog_exposes_stages_exclusive_group_and_manifest_sha256() {
        let (router, _app, _state, _dir) = fixture_with_skill_catalog().await;
        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/skills/catalog?refresh=true",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        let entry = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["skill_name"] == "skill.workbench")
            .expect("catalog entry");
        assert!(
            entry["description"]
                .as_str()
                .is_some_and(|value| value.contains("Workbench fixture skill")),
            "{entry}"
        );
        assert_eq!(entry["package_version"], "1.2.3");
        assert!(entry["manifest_sha256"]
            .as_str()
            .is_some_and(|digest| digest.starts_with("sha256:")));
        assert_eq!(entry["stages"], json!(["plan", "review"]));
        assert_eq!(entry["exclusive_group"], "workflow");
        assert!(entry["availability"].is_string());

        let (status, _, foreign) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/skills/catalog?workspace_id=foreign-workspace",
            None,
        )
        .await;
        assert_eq!(status, 400, "{foreign}");
        assert_eq!(foreign["error"], "workbench.invalid_input");
    }

    #[tokio::test]
    async fn skills_two_step_prepare_confirm_and_detach_with_cas_revision() {
        let (router, _app, _state, _dir) = fixture_with_skill_catalog().await;
        let session_id = create_session(&router).await;
        let (status, _, state) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/skills"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{state}");
        assert_eq!(state["revision"], 0);
        assert!(state["active"].as_array().is_some_and(Vec::is_empty));

        let (status, _, prepared) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/skills/prepare"),
            Some(&json!({"skill_name": "skill.workbench"})),
        )
        .await;
        assert_eq!(status, 200, "{prepared}");
        assert_eq!(prepared["outcome"], "confirmation_required");
        let proposal_id = prepared["proposal_id"]
            .as_str()
            .expect("proposal_id")
            .to_owned();
        let expected_revision = prepared["expected_revision"].as_u64().unwrap();

        let (status, _, stale) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/skills/confirm"),
            Some(&json!({
                "skill_name": "skill.workbench",
                "proposal_id": proposal_id,
                "expected_revision": expected_revision + 10,
            })),
        )
        .await;
        assert_eq!(status, 409, "{stale}");
        assert_eq!(stale["error"], "workbench.conflict");

        let (status, _, confirmed) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/skills/confirm"),
            Some(&json!({
                "skill_name": "skill.workbench",
                "proposal_id": proposal_id,
                "expected_revision": expected_revision,
            })),
        )
        .await;
        assert_eq!(status, 200, "{confirmed}");
        assert_eq!(confirmed["outcome"], "attached");
        let revision = confirmed["state"]["revision"].as_u64().unwrap();
        assert!(revision >= 1);
        assert_eq!(
            confirmed["state"]["active"][0]["skill_name"],
            "skill.workbench"
        );

        let (status, _, detached) = call(
            &router,
            Method::DELETE,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/skills/skill.workbench?expected_revision={revision}"
            ),
            None,
        )
        .await;
        assert_eq!(status, 200, "{detached}");
        assert_eq!(detached["posture"], "detached");
        assert!(detached["state"]["active"]
            .as_array()
            .is_some_and(Vec::is_empty));
    }

    #[tokio::test]
    async fn skills_stage_set_clear_and_blank_stage_rejected() {
        let (router, _app, _state, _dir) = fixture_with_skill_catalog().await;
        let session_id = create_session(&router).await;
        let (status, _, set) = call(
            &router,
            Method::PUT,
            &format!("/api/workbench/v1/sessions/{session_id}/skills/stage"),
            Some(&json!({"stage": "review", "expected_revision": 0})),
        )
        .await;
        assert_eq!(status, 200, "{set}");
        assert_eq!(set["state"]["active_stage"], "review");
        assert_eq!(set["state"]["revision"], 1);

        let (status, _, cleared) = call(
            &router,
            Method::PUT,
            &format!("/api/workbench/v1/sessions/{session_id}/skills/stage"),
            Some(&json!({"stage": null, "expected_revision": 1})),
        )
        .await;
        assert_eq!(status, 200, "{cleared}");
        assert!(cleared["state"]["active_stage"].is_null());
        assert_eq!(cleared["state"]["revision"], 2);

        for stage in ["", "   "] {
            let (status, _, blank) = call(
                &router,
                Method::PUT,
                &format!("/api/workbench/v1/sessions/{session_id}/skills/stage"),
                Some(&json!({"stage": stage, "expected_revision": 2})),
            )
            .await;
            assert_eq!(status, 400, "{blank}");
            assert_eq!(blank["error"], "workbench.invalid_input");
        }

        let (status, _, conflict) = call(
            &router,
            Method::PUT,
            &format!("/api/workbench/v1/sessions/{session_id}/skills/stage"),
            Some(&json!({"stage": "plan", "expected_revision": 0})),
        )
        .await;
        assert_eq!(status, 409, "{conflict}");
        assert_eq!(conflict["error"], "workbench.conflict");
    }
}
