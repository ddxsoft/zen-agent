//! Authenticated, bounded audit queries and streaming exports.
use crate::team_auth::TeamIngress;
use axum::{
    body::Body,
    extract::{Extension, Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use zen_agent_domain::{ActorContext, TeamAuditEvent, TeamAuditQuery, TEAM_AUDIT_COLUMNS};
use zen_agent_ports::{TeamAuditPort, TeamIdentityStorePort};

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route("/api/v1/team/audit", get(query))
        .route("/api/v1/team/audit/export", get(export))
        .route("/api/v1/team/usage", get(team_usage))
        .route(
            "/api/v1/team/users/:user_id/quotas",
            get(user_quotas).patch(set_user_quotas),
        )
        .route(
            "/api/v1/team/projects/:project_id/quotas",
            get(project_quotas).patch(set_project_quotas),
        )
        .route(
            "/api/v1/team/users/:user_id",
            axum::routing::patch(patch_user),
        )
        .route(
            "/api/v1/team/projects/:project_id",
            axum::routing::patch(set_project_enabled),
        )
        .route(
            "/api/v1/team/projects/:project_id/members/:user_id",
            axum::routing::put(set_project_member).delete(remove_project_member),
        )
        .route(
            "/api/v1/team/users/:user_id/tokens",
            get(admin_list_user_tokens),
        )
        .route(
            "/api/v1/team/users/:user_id/tokens/:token_id",
            axum::routing::delete(admin_revoke_user_token),
        )
        .route("/api/v1/me/tokens", get(list_my_tokens))
        .route(
            "/api/v1/me/tokens/:token_id",
            axum::routing::delete(revoke_my_token),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserGovernancePatch {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    org_role: Option<zen_agent_domain::OrgRole>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectEnabledPatch {
    enabled: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectMemberPatch {
    role: zen_agent_domain::ProjectRole,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageQuery {
    date: Option<String>,
    limit: Option<u16>,
}

async fn patch_user(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(user): Path<uuid::Uuid>,
    Json(patch): Json<UserGovernancePatch>,
) -> Response {
    if patch.enabled.is_none() && patch.org_role.is_none() {
        return zen_agent_http::team::TeamApiError::from_code(
            StatusCode::BAD_REQUEST,
            "team.governance.empty_patch",
        )
        .into_response();
    }
    let user_id = zen_agent_domain::UserId(user);
    if let Some(org_role) = patch.org_role {
        let resp = govern(
            state.clone(),
            actor.clone(),
            zen_agent_ports::TeamGovernanceChange::UserOrgRole { user_id, org_role },
        )
        .await;
        if !resp.status().is_success() || patch.enabled.is_none() {
            return resp;
        }
    }
    if let Some(enabled) = patch.enabled {
        return govern(
            state,
            actor,
            zen_agent_ports::TeamGovernanceChange::UserEnabled { user_id, enabled },
        )
        .await;
    }
    StatusCode::ACCEPTED.into_response()
}

async fn set_project_enabled(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(project): Path<uuid::Uuid>,
    Json(patch): Json<ProjectEnabledPatch>,
) -> Response {
    govern(
        state,
        actor,
        zen_agent_ports::TeamGovernanceChange::ProjectEnabled {
            project_id: zen_agent_domain::ProjectId(project),
            enabled: patch.enabled,
        },
    )
    .await
}

async fn team_usage(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(query): Query<UsageQuery>,
) -> Response {
    let Some(store) = &state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store
        .team_daily_usage_report(
            &actor,
            query.date.as_deref(),
            usize::from(query.limit.unwrap_or(50)),
        )
        .await
    {
        Ok(items) => (StatusCode::OK, Json(serde_json::json!({ "items": items }))).into_response(),
        Err(error) => {
            let code = error.to_string();
            let status = match code.as_str() {
                "team.management.forbidden" => StatusCode::FORBIDDEN,
                "team.tokens.invalid_query" => StatusCode::BAD_REQUEST,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            zen_agent_http::team::TeamApiError::from_code(status, code).into_response()
        }
    }
}

async fn admin_list_user_tokens(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(user_id): Path<uuid::Uuid>,
) -> Response {
    let Some(store) = &state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if zen_agent_app::team_resources::TeamResourceService::new(store.clone())
        .require_admin(&actor)
        .await
        .is_err()
    {
        return zen_agent_http::team::TeamApiError::from_code(
            StatusCode::FORBIDDEN,
            "team.admin.required",
        )
        .into_response();
    }
    match store
        .list_user_device_tokens(&zen_agent_domain::UserId(user_id), 100)
        .await
    {
        Ok(items) => (StatusCode::OK, Json(serde_json::json!({ "items": items }))).into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn admin_revoke_user_token(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((user_id, token_id)): Path<(uuid::Uuid, String)>,
) -> Response {
    let Some(store) = &state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if zen_agent_app::team_resources::TeamResourceService::new(store.clone())
        .require_admin(&actor)
        .await
        .is_err()
    {
        return zen_agent_http::team::TeamApiError::from_code(
            StatusCode::FORBIDDEN,
            "team.admin.required",
        )
        .into_response();
    }
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    match store
        .revoke_user_device_token(
            &zen_agent_domain::UserId(user_id),
            &token_id,
            Some(actor.user_id()),
            now,
        )
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => zen_agent_http::team::TeamApiError::from_code(
            StatusCode::NOT_FOUND,
            "team.token.not_found",
        )
        .into_response(),
        Err(error) => zen_agent_http::team::TeamApiError::from_code(
            StatusCode::BAD_REQUEST,
            error.to_string(),
        )
        .into_response(),
    }
}

async fn list_my_tokens(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
) -> Response {
    let Some(store) = &state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store.list_user_device_tokens(&actor.user_id(), 100).await {
        Ok(items) => (StatusCode::OK, Json(serde_json::json!({ "items": items }))).into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

async fn revoke_my_token(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(token_id): Path<String>,
) -> Response {
    let Some(store) = &state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    match store
        .revoke_user_device_token(&actor.user_id(), &token_id, Some(actor.user_id()), now)
        .await
    {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => zen_agent_http::team::TeamApiError::from_code(
            StatusCode::NOT_FOUND,
            "team.token.not_found",
        )
        .into_response(),
        Err(error) => zen_agent_http::team::TeamApiError::from_code(
            StatusCode::BAD_REQUEST,
            error.to_string(),
        )
        .into_response(),
    }
}
async fn set_project_member(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((project, user)): Path<(uuid::Uuid, uuid::Uuid)>,
    Json(patch): Json<ProjectMemberPatch>,
) -> Response {
    govern(
        state,
        actor,
        zen_agent_ports::TeamGovernanceChange::ProjectMember {
            project_id: zen_agent_domain::ProjectId(project),
            user_id: zen_agent_domain::UserId(user),
            role: Some(patch.role),
        },
    )
    .await
}
async fn remove_project_member(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((project, user)): Path<(uuid::Uuid, uuid::Uuid)>,
) -> Response {
    govern(
        state,
        actor,
        zen_agent_ports::TeamGovernanceChange::ProjectMember {
            project_id: zen_agent_domain::ProjectId(project),
            user_id: zen_agent_domain::UserId(user),
            role: None,
        },
    )
    .await
}
async fn govern(
    state: TeamIngress,
    actor: ActorContext,
    change: zen_agent_ports::TeamGovernanceChange,
) -> Response {
    let Some(store) = &state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if let Err(error) = store.apply_team_governance(&actor, &change).await {
        if error.to_string() == "team.governance.last_enabled_admin" {
            return zen_agent_http::team::TeamApiError::from_code(
                StatusCode::CONFLICT,
                "team.governance.last_enabled_admin",
            )
            .into_response();
        }
        let code = match error.to_string().as_str() {
            "team.governance.forbidden" => StatusCode::FORBIDDEN,
            "team.governance.not_found" => StatusCode::NOT_FOUND,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        return zen_agent_http::team::TeamApiError::from_code(code, "team.governance.rejected")
            .into_response();
    }
    if let (Some(app), Some(files)) = (&state.governance_app, &state.workspace_files) {
        if files.reconcile_team_governance(app).await.is_err() {
            tracing::warn!(reason_code = "team.governance.stop_pending");
        }
    }
    // A committed revocation remains successful even if Docker is unavailable.
    let pending = store
        .pending_team_stops(1)
        .await
        .map_or(true, |p| !p.is_empty());
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({"updated":true,"stops_pending":pending})),
    )
        .into_response()
}
fn failure(error: &anyhow::Error) -> Response {
    let code = if error.to_string() == "team.audit.forbidden" {
        StatusCode::FORBIDDEN
    } else if error.to_string().starts_with("team.audit.invalid_")
        || error.is::<time::error::Parse>()
    {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    zen_agent_http::team::TeamApiError::from_code(code, "team.audit.unavailable_or_invalid_query")
        .into_response()
}
async fn query(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(query): Query<TeamAuditQuery>,
) -> Response {
    let Some(store) = state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store.query_events(&actor, &query).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(&e),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportQuery {
    format: String,
    from: Option<String>,
    to: Option<String>,
    cursor: Option<String>,
    limit: Option<u16>,
    project_id: Option<String>,
    session_id: Option<String>,
}
async fn export(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Query(args): Query<ExportQuery>,
) -> Response {
    if !matches!(args.format.as_str(), "csv" | "jsonl") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(store) = state.team_audit else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let bounded = TeamAuditQuery {
        from: args.from,
        to: args.to,
        cursor: args.cursor,
        limit: args.limit,
        project_id: args.project_id,
        session_id: args.session_id,
    }
    .bounded();
    let mut query = match bounded {
        Ok(q) => q,
        Err(e) => return failure(&e),
    };
    let _first = match store.query_events(&actor, &query).await {
        Ok(p) => p,
        Err(e) => return failure(&e),
    };
    let mut audit = match TeamAuditEvent::new(Some(&actor), "audit.export") {
        Ok(e) => e,
        Err(e) => return failure(&e),
    };
    audit.execution_status = Some("intent".into());
    audit.dedup_key = Some(format!("export:{}:intent", audit.event_id));
    if store.append_detached(&audit).await.is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let csv = args.format == "csv";
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(2);
    tokio::spawn(async move {
        let started = std::time::Instant::now();
        let result: anyhow::Result<()> = async {
            if csv {
                sender
                    .send(Ok(
                        format!("{}\r\n", TEAM_AUDIT_COLUMNS.join(",")).into_bytes()
                    ))
                    .await?;
            }
            loop {
                let permit = sender.reserve().await?;
                token.require_current(&store, &actor).await?;
                let page = store.query_events(&actor, &query).await?;
                let mut batch = Vec::new();
                for event in page.events {
                    if csv {
                        batch.extend(zen_agent_domain::team_audit_csv_row(&event)?.as_bytes())
                    } else {
                        serde_json::to_writer(&mut batch, &event)?;
                        batch.push(b'\n');
                    }
                }
                if !batch.is_empty() {
                    permit.send(Ok(batch));
                }
                let Some(cursor) = page.next_cursor else {
                    break;
                };
                query.cursor = Some(cursor);
                // Recheck current authority after backpressure on the next page.
            }
            Ok(())
        }
        .await;
        let operation_id = audit.event_id.clone();
        audit.event_id = uuid::Uuid::new_v4().to_string();
        audit.occurred_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or(audit.occurred_at);
        audit.execution_status = Some(
            if result.is_ok() {
                "stream_prepared"
            } else {
                "stream_failed"
            }
            .into(),
        );
        audit.duration_ms = Some(started.elapsed().as_millis().min(i64::MAX as u128) as i64);
        audit.dedup_key = Some(format!("export:{operation_id}:outcome"));
        // Completion means prepared into the bounded stream, not client delivery.
        let audit_result = store.append_detached(&audit).await;
        if result.is_err() || audit_result.is_err() {
            let _ = sender
                .send(Err(std::io::Error::other("team.audit.export_failed")))
                .await;
        }
    });
    let mut response =
        Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(receiver)).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        if csv {
            "text/csv; charset=utf-8"
        } else {
            "application/x-ndjson"
        }
        .parse()
        .unwrap(),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        if csv {
            "attachment; filename=team-audit.csv"
        } else {
            "attachment; filename=team-audit.jsonl"
        }
        .parse()
        .unwrap(),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
}

fn quota_failure(error: anyhow::Error) -> Response {
    let status = match error.to_string().as_str() {
        "team.quota.forbidden" => StatusCode::FORBIDDEN,
        "team.quota.not_found" => StatusCode::NOT_FOUND,
        code if code.starts_with("team.quota.invalid_") => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    zen_agent_http::team::TeamApiError::from_code(status, "team.quota.unavailable_or_denied")
        .into_response()
}

async fn user_quotas(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
) -> Response {
    let (Some(store), Some(files)) = (state.team_audit, state.workspace_files) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store
        .user_quotas(
            &actor,
            &zen_agent_domain::UserId(id),
            files.file_limits().private_bytes,
        )
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(e) => quota_failure(e),
    }
}

async fn set_user_quotas(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Json(patch): Json<zen_agent_domain::TeamUserQuotaPatch>,
) -> Response {
    let (Some(store), Some(files)) = (state.team_audit, state.workspace_files) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store
        .set_user_quotas(
            &actor,
            &zen_agent_domain::UserId(id),
            &patch,
            files.file_limits().private_bytes,
        )
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(e) => quota_failure(e),
    }
}

async fn project_quotas(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
) -> Response {
    let (Some(store), Some(files)) = (state.team_audit, state.workspace_files) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store
        .project_quotas(
            &actor,
            &zen_agent_domain::ProjectId(id),
            files.file_limits().project_bytes,
        )
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(e) => quota_failure(e),
    }
}

async fn set_project_quotas(
    State(state): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Json(patch): Json<zen_agent_domain::TeamProjectQuotaPatch>,
) -> Response {
    let (Some(store), Some(files)) = (state.team_audit, state.workspace_files) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    match store
        .set_project_quotas(
            &actor,
            &zen_agent_domain::ProjectId(id),
            &patch,
            files.file_limits().project_bytes,
        )
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(e) => quota_failure(e),
    }
}

#[cfg(test)]
#[path = "team_quotas_tests.rs"]
mod quota_tests;
#[cfg(test)]
#[path = "team_revocation_tests.rs"]
mod revocation_tests;
