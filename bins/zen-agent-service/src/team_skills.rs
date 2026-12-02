//! Team-authenticated HTTP endpoints for skill discovery, 2-step session attachment, and admin governance.
use crate::team_auth::{TeamIngress, TeamTokenHash};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use zen_agent_app::{
    ConfirmSkillUseRequest, DetachSessionSkillRequest, GetSessionSkillUsageRequest,
    GetWorkspaceSkillUsageRequest, ListSkillCatalogRequest, PrepareSkillUseRequest,
    RecommendSkillsRequest, SessionSkillOperatorSource, SkillUseOutcome,
};
use zen_agent_domain::{ActorContext, SessionId, TeamAuditEvent, WorkspaceId};
use zen_agent_ports::TeamAuditPort;

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route("/api/v1/skills/catalog", get(list_catalog))
        .route("/api/v1/skills/usage", get(workspace_usage))
        .route("/api/v1/skills/recommendations", post(recommend_skills))
        .route("/api/v1/sessions/:id/skills", get(session_usage))
        .route("/api/v1/sessions/:id/skills/prepare", post(prepare_use))
        .route("/api/v1/sessions/:id/skills/confirm", post(confirm_use))
        .route(
            "/api/v1/sessions/:id/skills/:skill_name",
            delete(detach_skill),
        )
        .route(
            "/api/v1/team/skills/packages/:skill_name/state",
            post(set_package_state),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogQuery {
    #[serde(default)]
    refresh: bool,
    workspace_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageQuery {
    workspace_id: Option<String>,
    page_size: Option<u32>,
    page_token: Option<String>,
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecommendBody {
    prompt_preview: String,
    session_id: Option<String>,
    #[serde(default)]
    active_skill_names: Vec<String>,
    limit: Option<u32>,
    workspace_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareBody {
    skill_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmBody {
    skill_name: String,
    proposal_id: String,
    expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DetachQuery {
    expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageStateBody {
    enabled: bool,
    reason: Option<String>,
}

fn err_response(status: StatusCode, code: &str) -> Response {
    zen_agent_http::team::TeamApiError::from_code(status, code.to_owned()).into_response()
}

async fn require_owned_session(
    state: &TeamIngress,
    actor: &ActorContext,
    session_id: &str,
) -> Result<(), Response> {
    let parsed = uuid::Uuid::parse_str(session_id)
        .map(SessionId)
        .map_err(|_| err_response(StatusCode::NOT_FOUND, "resource_not_found"))?;
    let Some(store) = &state.team_audit else {
        return Err(err_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
        ));
    };
    let resources = zen_agent_app::team_resources::TeamResourceService::new(store.clone());
    match resources.get_session(actor, &parsed).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(err_response(StatusCode::NOT_FOUND, "resource_not_found")),
        Err(_) => Err(err_response(StatusCode::FORBIDDEN, "permission_denied")),
    }
}

async fn append_audit(
    state: &TeamIngress,
    actor: &ActorContext,
    action: &str,
    resource_id: Option<&str>,
) {
    if let Some(store) = &state.team_audit {
        if let Ok(mut event) = TeamAuditEvent::new(Some(actor), action) {
            event.execution_status = Some("completed".to_owned());
            event.dedup_key =
                resource_id.map(|id| format!("skill:{action}:{id}:{}", event.event_id));
            let _ = store.append_detached(&event).await;
        }
    }
}

async fn list_catalog(
    State(state): State<TeamIngress>,
    Extension(_actor): Extension<ActorContext>,
    Query(query): Query<CatalogQuery>,
) -> Response {
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    let req = ListSkillCatalogRequest {
        refresh: query.refresh,
    };
    let result = match query
        .workspace_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(ws) => {
            app.extensions()
                .list_skill_catalog_for_workspace(&WorkspaceId(ws.to_owned()), req)
                .await
        }
        None => app.extensions().list_skill_catalog(req).await,
    };
    match result {
        Ok(projection) => {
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
            Json(json!({
                "workspace_id": projection.scope().to_metadata().workspace_id(),
                "entries": entries,
            }))
            .into_response()
        }
        Err(_) => err_response(StatusCode::SERVICE_UNAVAILABLE, "skill_catalog_unavailable"),
    }
}

async fn workspace_usage(
    State(state): State<TeamIngress>,
    Extension(_actor): Extension<ActorContext>,
    Query(query): Query<UsageQuery>,
) -> Response {
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    match app
        .extensions()
        .get_workspace_skill_usage(GetWorkspaceSkillUsageRequest {
            workspace_id: query.workspace_id,
            page_size: query.page_size.unwrap_or(20).clamp(1, 100),
            page_token: query.page_token,
            refresh: query.refresh,
        })
        .await
    {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(error) => err_response(StatusCode::BAD_REQUEST, error.reason_code()),
    }
}

async fn recommend_skills(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Json(body): Json<RecommendBody>,
) -> Response {
    if let Some(session_id) = body
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        if let Err(resp) = require_owned_session(&state, &actor, session_id).await {
            return resp;
        }
    }
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    let req = RecommendSkillsRequest {
        prompt_preview: body.prompt_preview,
        session_id: body.session_id,
        active_skill_names: body.active_skill_names,
        limit: body.limit.unwrap_or(5).clamp(1, 20),
    };
    let result = match body
        .workspace_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(ws) => {
            app.extensions()
                .recommend_skills_for_workspace(&WorkspaceId(ws.to_owned()), req)
                .await
        }
        None => app.extensions().recommend_skills(req).await,
    };
    match result {
        Ok(snapshot) => Json(json!({
            "human_summary": snapshot.human_summary(),
            "entries": snapshot.entries().iter().map(|entry| json!({
                "skill_name": entry.identity().stable_name(),
                "display_name": entry.display_name(),
                "description": entry.description(),
                "final_score": entry.final_score(),
                "posture": entry.posture().as_str(),
            })).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(_) => err_response(StatusCode::BAD_REQUEST, "skill_recommendation_failed"),
    }
}

async fn session_usage(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(session_id): Path<String>,
    Query(query): Query<UsageQuery>,
) -> Response {
    if let Err(resp) = require_owned_session(&state, &actor, &session_id).await {
        return resp;
    }
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    match app
        .extensions()
        .get_session_skill_usage(GetSessionSkillUsageRequest {
            session_id,
            page_size: query.page_size.unwrap_or(20).clamp(1, 100),
            page_token: query.page_token,
            refresh: query.refresh,
        })
        .await
    {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(error) => err_response(StatusCode::BAD_REQUEST, error.reason_code()),
    }
}

async fn prepare_use(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(session_id): Path<String>,
    Json(body): Json<PrepareBody>,
) -> Response {
    if let Err(resp) = require_owned_session(&state, &actor, &session_id).await {
        return resp;
    }
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    match app
        .extensions()
        .prepare_skill_use(PrepareSkillUseRequest {
            session_id,
            skill_name: body.skill_name,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
    {
        Ok(review) => Json(review).into_response(),
        Err(error) => err_response(StatusCode::BAD_REQUEST, error.reason_code()),
    }
}

async fn confirm_use(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(session_id): Path<String>,
    Json(body): Json<ConfirmBody>,
) -> Response {
    if let Err(resp) = require_owned_session(&state, &actor, &session_id).await {
        return resp;
    }
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    let skill_name = body.skill_name.clone();
    match app
        .extensions()
        .confirm_skill_use(ConfirmSkillUseRequest {
            session_id,
            skill_name: body.skill_name,
            proposal_id: body.proposal_id,
            expected_revision: body.expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
    {
        Ok(mutation) => {
            if mutation.outcome == SkillUseOutcome::Attached {
                append_audit(&state, &actor, "skill.session.confirmed", Some(&skill_name)).await;
            }
            let status = if matches!(
                mutation.outcome,
                SkillUseOutcome::Conflict | SkillUseOutcome::Expired | SkillUseOutcome::Stale
            ) {
                StatusCode::CONFLICT
            } else {
                StatusCode::OK
            };
            (status, Json(mutation)).into_response()
        }
        Err(error) => err_response(StatusCode::BAD_REQUEST, error.reason_code()),
    }
}

async fn detach_skill(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((session_id, skill_name)): Path<(String, String)>,
    Query(query): Query<DetachQuery>,
) -> Response {
    if let Err(resp) = require_owned_session(&state, &actor, &session_id).await {
        return resp;
    }
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    match app
        .extensions()
        .detach_session_skill(DetachSessionSkillRequest {
            session_id,
            skill_name: skill_name.clone(),
            expected_revision: query.expected_revision,
            operator_source: SessionSkillOperatorSource::Api,
        })
        .await
    {
        Ok(mutation) => {
            let status = match mutation.posture() {
                "revision_conflict" => StatusCode::CONFLICT,
                "detached" => {
                    append_audit(&state, &actor, "skill.session.detached", Some(&skill_name)).await;
                    StatusCode::OK
                }
                _ => StatusCode::OK,
            };
            (
                status,
                Json(json!({
                    "posture": mutation.posture(),
                    "human_summary": mutation.human_summary(),
                    "revision": mutation.state().revision(),
                })),
            )
                .into_response()
        }
        Err(error) => err_response(StatusCode::BAD_REQUEST, error.reason_code()),
    }
}

async fn set_package_state(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Extension(token_hash): Extension<TeamTokenHash>,
    Path(skill_name): Path<String>,
    Json(body): Json<PackageStateBody>,
) -> Response {
    if !actor.is_admin() {
        return err_response(StatusCode::FORBIDDEN, "team_admin_required");
    }
    let Some(store) = &state.team_audit else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    if token_hash.require_current(store, &actor).await.is_err() {
        return err_response(StatusCode::UNAUTHORIZED, "token_revoked");
    }
    let Some(app) = &state.governance_app else {
        return err_response(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable");
    };
    let result = if body.enabled {
        app.extensions()
            .enable_skill_package(skill_name.clone())
            .await
    } else {
        app.extensions()
            .disable_skill_package(skill_name.clone(), body.reason)
            .await
    };
    match result {
        Ok(snapshot) => {
            append_audit(
                &state,
                &actor,
                "skill.package.state_updated",
                Some(&skill_name),
            )
            .await;
            Json(json!({
                "skill_name": snapshot.skill_name,
                "runtime_state": snapshot.runtime_state,
                "disabled_reason": snapshot.disabled_reason,
                "updated_at": snapshot.updated_at,
            }))
            .into_response()
        }
        Err(_) => err_response(StatusCode::BAD_REQUEST, "skill_package_state_failed"),
    }
}
