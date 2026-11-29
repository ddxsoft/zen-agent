//! Personal Mobile HTTP skill discovery and 2-step session attachment endpoints.
use crate::{error::ApiError, json::StrictJson, state::HttpState};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_app::{
    ConfirmSkillUseRequest, DetachSessionSkillRequest, GetSessionSkillUsageRequest,
    GetWorkspaceSkillUsageRequest, ListSkillCatalogRequest, PrepareSkillUseRequest,
    RecommendSkillsRequest, SessionSkillOperatorSource, SkillUseOutcome,
};
use zen_agent_domain::{mobile_access::*, WorkspaceId};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogQuery {
    #[serde(default)]
    refresh: bool,
    workspace_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UsageQuery {
    workspace_id: Option<String>,
    page_size: Option<u32>,
    page_token: Option<String>,
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecommendBody {
    prompt_preview: String,
    session_id: Option<String>,
    #[serde(default)]
    active_skill_names: Vec<String>,
    limit: Option<u32>,
    workspace_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrepareBody {
    skill_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmBody {
    skill_name: String,
    proposal_id: String,
    expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DetachQuery {
    expected_revision: u64,
}

fn require_app(state: &HttpState) -> Result<&zen_agent_app::ZenAgentApp, ApiError> {
    state
        .app
        .as_ref()
        .ok_or_else(|| AccessError::unavailable().into())
}

pub(crate) async fn catalog(
    State(s): State<HttpState>,
    Extension(_p): Extension<AuthenticatedPrincipal>,
    q: Result<Query<CatalogQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = q.map_err(|_| AccessError::invalid_input())?;
    let app = require_app(&s)?;
    let req = ListSkillCatalogRequest { refresh: q.refresh };
    let projection = match q
        .workspace_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(ws) => app
            .extensions()
            .list_skill_catalog_for_workspace(&WorkspaceId(ws.to_owned()), req)
            .await
            .map_err(|_| AccessError::unavailable())?,
        None => app
            .extensions()
            .list_skill_catalog(req)
            .await
            .map_err(|_| AccessError::unavailable())?,
    };
    let entries: Vec<_> = projection
        .entries()
        .iter()
        .map(|entry| {
            json!({
                "skill_name": entry.identity().stable_name(),
                "display_name": entry.display_name(),
                "description": entry.description(),
                "availability": format!("{:?}", entry.availability()),
                "next_action": entry.next_action().as_str(),
            })
        })
        .collect();
    Ok(Json(json!({
        "schema_version": "mobile-api-v1",
        "workspace_id": projection.scope().to_metadata().workspace_id(),
        "entries": entries,
    })))
}

pub(crate) async fn workspace_usage(
    State(s): State<HttpState>,
    Extension(_p): Extension<AuthenticatedPrincipal>,
    q: Result<Query<UsageQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = q.map_err(|_| AccessError::invalid_input())?;
    let app = require_app(&s)?;
    let snapshot = app
        .extensions()
        .get_workspace_skill_usage(GetWorkspaceSkillUsageRequest {
            workspace_id: q.workspace_id,
            page_size: q.page_size.unwrap_or(20).clamp(1, 100),
            page_token: q.page_token,
            refresh: q.refresh,
        })
        .await
        .map_err(|_| AccessError::invalid_input())?;
    Ok(Json(json!({
        "schema_version": "mobile-api-v1",
        "usage": snapshot,
    })))
}

pub(crate) async fn recommend(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    StrictJson(body): StrictJson<RecommendBody>,
) -> Result<Json<Value>, ApiError> {
    if let Some(session_id) = body
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        s.access
            .remote_sessions()
            .get_session(&p, session_id)
            .await?;
    }
    let app = require_app(&s)?;
    let req = RecommendSkillsRequest {
        prompt_preview: body.prompt_preview,
        session_id: body.session_id,
        active_skill_names: body.active_skill_names,
        limit: body.limit.unwrap_or(5).clamp(1, 20),
    };
    let snapshot = match body
        .workspace_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(ws) => app
            .extensions()
            .recommend_skills_for_workspace(&WorkspaceId(ws.to_owned()), req)
            .await
            .map_err(|_| AccessError::invalid_input())?,
        None => app
            .extensions()
            .recommend_skills(req)
            .await
            .map_err(|_| AccessError::invalid_input())?,
    };
    Ok(Json(json!({
        "schema_version": "mobile-api-v1",
        "human_summary": snapshot.human_summary(),
        "entries": snapshot.entries().iter().map(|entry| json!({
            "skill_name": entry.identity().stable_name(),
            "display_name": entry.display_name(),
            "description": entry.description(),
            "final_score": entry.final_score(),
            "posture": entry.posture().as_str(),
        })).collect::<Vec<_>>(),
    })))
}

pub(crate) async fn session_usage(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    q: Result<Query<UsageQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = q.map_err(|_| AccessError::invalid_input())?;
    s.access.remote_sessions().get_session(&p, &id).await?;
    let app = require_app(&s)?;
    let snapshot = app
        .extensions()
        .get_session_skill_usage(GetSessionSkillUsageRequest {
            session_id: id,
            page_size: q.page_size.unwrap_or(20).clamp(1, 100),
            page_token: q.page_token,
            refresh: q.refresh,
        })
        .await
        .map_err(|_| AccessError::invalid_input())?;
    Ok(Json(json!({
        "schema_version": "mobile-api-v1",
        "usage": snapshot,
    })))
}

pub(crate) async fn prepare(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    StrictJson(body): StrictJson<PrepareBody>,
) -> Result<Json<Value>, ApiError> {
    s.access.remote_sessions().get_session(&p, &id).await?;
    let app = require_app(&s)?;
    let review = app
        .extensions()
        .prepare_skill_use(PrepareSkillUseRequest {
            session_id: id,
            skill_name: body.skill_name,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
        .map_err(|_| AccessError::invalid_input())?;
    Ok(Json(json!({
        "schema_version": "mobile-api-v1",
        "review": review,
    })))
}

pub(crate) async fn confirm(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    StrictJson(body): StrictJson<ConfirmBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    s.access.remote_sessions().get_session(&p, &id).await?;
    let app = require_app(&s)?;
    let mutation = app
        .extensions()
        .confirm_skill_use(ConfirmSkillUseRequest {
            session_id: id,
            skill_name: body.skill_name,
            proposal_id: body.proposal_id,
            expected_revision: body.expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
        .map_err(|_| AccessError::invalid_input())?;
    let status = if matches!(
        mutation.outcome,
        SkillUseOutcome::Conflict | SkillUseOutcome::Expired | SkillUseOutcome::Stale
    ) {
        StatusCode::CONFLICT
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(json!({
            "schema_version": "mobile-api-v1",
            "mutation": mutation,
        })),
    ))
}

pub(crate) async fn detach(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path((id, skill_name)): Path<(String, String)>,
    q: Result<Query<DetachQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let Query(q) = q.map_err(|_| AccessError::invalid_input())?;
    s.access.remote_sessions().get_session(&p, &id).await?;
    let app = require_app(&s)?;
    let mutation = app
        .extensions()
        .detach_session_skill(DetachSessionSkillRequest {
            session_id: id,
            skill_name,
            expected_revision: q.expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
        .map_err(|_| AccessError::invalid_input())?;
    let status = if mutation.posture() == "revision_conflict" {
        StatusCode::CONFLICT
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(json!({
            "schema_version": "mobile-api-v1",
            "posture": mutation.posture(),
            "human_summary": mutation.human_summary(),
            "revision": mutation.state().revision(),
        })),
    ))
}
