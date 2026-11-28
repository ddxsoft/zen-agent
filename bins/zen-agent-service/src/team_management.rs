//! Small management endpoints over the existing team authority and file service.
use crate::team_auth::TeamIngress;
use anyhow::Result;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use zen_agent_domain::*;
use zen_agent_ports::TeamIdentityStorePort;

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route("/api/v1/team/users", get(users).post(create_user))
        .route(
            "/api/v1/team/users/:user_id/pairing-codes",
            get(list_pairing_codes).post(issue_pairing_code),
        )
        .route(
            "/api/v1/team/pairing-codes/:pairing_id",
            axum::routing::delete(revoke_pairing_code),
        )
        .route("/api/v1/team/projects", get(projects).post(create_project))
        .route("/api/v1/team/projects/:project_id/members", get(members))
        .route("/api/v1/team/policy", get(policy))
        .route("/api/v1/workspaces", get(workspaces).post(create_workspace))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    cursor: Option<String>,
    limit: Option<u16>,
}
impl PageQuery {
    fn limit(&self) -> usize {
        usize::from(self.limit.unwrap_or(50))
    }
}

fn store(s: &TeamIngress) -> Result<&zen_agent_adapters::SqliteRuntimeStateStore> {
    s.team_audit
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))
}

fn response<T: Serialize>(result: Result<T>, success: StatusCode) -> Response {
    match result {
        Ok(value) => (success, Json(value)).into_response(),
        Err(error) => {
            let code = error.to_string();
            let status = match code.as_str() {
                "team.management.forbidden"
                | "team.governance.forbidden"
                | "team.admin.required"
                | "team.resource.denied" => StatusCode::FORBIDDEN,
                "team.management.not_found"
                | "team.pairing.user_not_found"
                | "team.pairing.not_found" => StatusCode::NOT_FOUND,
                "team.pairing.limit_reached" => StatusCode::CONFLICT,
                "team.pairing.user_disabled" => StatusCode::BAD_REQUEST,
                _ if code.starts_with("team.management.invalid_")
                    || code.starts_with("team.pairing.invalid_") =>
                {
                    StatusCode::BAD_REQUEST
                }
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            let code = if status == StatusCode::SERVICE_UNAVAILABLE {
                "team.management.unavailable"
            } else {
                &code
            };
            zen_agent_http::team::TeamApiError::from_code(status, code.to_owned()).into_response()
        }
    }
}

async fn users(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(q): Query<PageQuery>,
) -> Response {
    response(
        async {
            store(&s)?
                .managed_users(&actor, q.cursor.as_deref(), q.limit())
                .await
        }
        .await,
        StatusCode::OK,
    )
}
async fn projects(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(q): Query<PageQuery>,
) -> Response {
    response(
        async {
            store(&s)?
                .managed_projects(&actor, q.cursor.as_deref(), q.limit())
                .await
        }
        .await,
        StatusCode::OK,
    )
}
async fn members(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Query(q): Query<PageQuery>,
) -> Response {
    response(
        async {
            store(&s)?
                .managed_project_members(&actor, &ProjectId(id), q.cursor.as_deref(), q.limit())
                .await
        }
        .await,
        StatusCode::OK,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateUser {
    display_name: String,
}
async fn create_user(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Json(input): Json<CreateUser>,
) -> Response {
    response(
        async {
            let id = UserId(uuid::Uuid::new_v4());
            store(&s)?
                .apply_team_governance(
                    &actor,
                    &zen_agent_ports::TeamGovernanceChange::CreateUser {
                        user_id: id,
                        display_name: input.display_name.clone(),
                    },
                )
                .await?;
            Ok(TeamUserSummary {
                user_id: id,
                display_name: input.display_name.trim().into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
        }
        .await,
        StatusCode::CREATED,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateProject {
    name: String,
}
async fn create_project(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Json(input): Json<CreateProject>,
) -> Response {
    response(
        async {
            let id = ProjectId(uuid::Uuid::new_v4());
            store(&s)?
                .apply_team_governance(
                    &actor,
                    &zen_agent_ports::TeamGovernanceChange::CreateProject {
                        project_id: id,
                        name: input.name.clone(),
                    },
                )
                .await?;
            Ok(TeamProjectSummary {
                project_id: id,
                name: input.name.trim().into(),
                enabled: true,
            })
        }
        .await,
        StatusCode::CREATED,
    )
}

async fn workspaces(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(q): Query<PageQuery>,
) -> Response {
    response(
        async {
            s.workspace_files
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))?
                .owned_workspace_page(&actor, q.cursor.as_deref(), q.limit())
                .await
        }
        .await,
        StatusCode::OK,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateWorkspace {
    name: String,
    project_id: Option<ProjectId>,
}
async fn create_workspace(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Json(input): Json<CreateWorkspace>,
) -> Response {
    response(
        async {
            s.workspace_files
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))?
                .create_owned_workspace(&actor, &input.name, input.project_id.as_ref())
                .await
        }
        .await,
        StatusCode::CREATED,
    )
}

async fn policy(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
) -> Response {
    response(
        async {
            let runtime = s
                .team_audit
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))?;
            zen_agent_app::team_resources::TeamResourceService::new(runtime.clone())
                .require_admin(&actor)
                .await?;
            s.governance_app
                .as_ref()
                .and_then(|app| app.team_policy_summary())
                .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))
        }
        .await,
        StatusCode::OK,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IssuePairingCodeInput {
    device_kind: Option<String>,
    #[serde(default)]
    label: String,
    ttl_secs: Option<u32>,
}

async fn require_admin_auth<'a>(
    s: &'a TeamIngress,
    actor: &ActorContext,
) -> Result<&'a std::sync::Arc<zen_agent_app::team_auth::TeamAuthService>> {
    let runtime = s
        .team_audit
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))?;
    zen_agent_app::team_resources::TeamResourceService::new(runtime.clone())
        .require_admin(actor)
        .await?;
    s.auth()
        .ok_or_else(|| anyhow::anyhow!("team.management.unavailable"))
}

async fn issue_pairing_code(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(user_id): Path<uuid::Uuid>,
    Json(input): Json<IssuePairingCodeInput>,
) -> Response {
    response(
        async {
            let auth = require_admin_auth(&s, &actor).await?;
            let issued = auth
                .issue_pairing_code(
                    UserId(user_id),
                    Some(actor.user_id()),
                    input.device_kind.as_deref(),
                    &input.label,
                    input.ttl_secs,
                )
                .await?;
            Ok(serde_json::json!({
                "pairing_id": issued.pairing_id,
                "user_id": issued.user_id.0.to_string(),
                "pairing_code": issued.pairing_code,
                "allowed_device_kind": issued.allowed_device_kind,
                "label": issued.label,
                "expires_at": issued.expires_at,
                "expires_in": issued.expires_in,
                "qr_payload": {
                    "origin": s.origin(),
                    "pairing_code": issued.pairing_code,
                }
            }))
        }
        .await,
        StatusCode::CREATED,
    )
}

async fn list_pairing_codes(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(user_id): Path<uuid::Uuid>,
    Query(q): Query<PageQuery>,
) -> Response {
    response(
        async {
            let auth = require_admin_auth(&s, &actor).await?;
            let items = auth.list_pairing_codes(UserId(user_id), q.limit()).await?;
            Ok(serde_json::json!({ "items": items }))
        }
        .await,
        StatusCode::OK,
    )
}

async fn revoke_pairing_code(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(pairing_id): Path<uuid::Uuid>,
) -> Response {
    let result: Result<()> = async {
        let auth = require_admin_auth(&s, &actor).await?;
        let revoked = auth
            .revoke_pairing_code(&pairing_id.to_string(), Some(actor.user_id()))
            .await?;
        anyhow::ensure!(revoked, "team.pairing.not_found");
        Ok(())
    }
    .await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => response::<()>(Err(error), StatusCode::NO_CONTENT),
    }
}
