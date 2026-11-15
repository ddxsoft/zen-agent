//! The authenticated target confirms metadata only. Apply remains host-only.
use crate::team_auth::TeamIngress;
use anyhow::{Context, Result};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use zen_agent_domain::ActorContext;
use zen_agent_ports::TeamIdentityStorePort;

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route("/api/v1/team/data-claims", get(list))
        .route("/api/v1/team/data-claims/:claim_id/confirm", post(confirm))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    cursor: Option<String>,
    limit: Option<u16>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    source_sha256: String,
}
fn response<T: Serialize>(result: Result<T>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let code = error.to_string();
            let status = match code.as_str() {
                "team.data.forbidden" => StatusCode::FORBIDDEN,
                "team.data.claim_not_found" => StatusCode::NOT_FOUND,
                "team.data.invalid_page" | "team.data.invalid_claim" => StatusCode::BAD_REQUEST,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            let code = if status == StatusCode::SERVICE_UNAVAILABLE {
                "team.data.unavailable"
            } else {
                &code
            };
            (status, Json(serde_json::json!({"error":code}))).into_response()
        }
    }
}
async fn list(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(page): Query<Page>,
) -> Response {
    response(
        async {
            s.team_audit
                .as_ref()
                .context("team.data.unavailable")?
                .data_claims(
                    &actor,
                    page.cursor.as_deref(),
                    usize::from(page.limit.unwrap_or(50)),
                )
                .await
        }
        .await,
    )
}
async fn confirm(
    State(s): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(claim): Path<uuid::Uuid>,
    Json(body): Json<Confirmation>,
) -> Response {
    response(
        async {
            s.team_audit
                .as_ref()
                .context("team.data.unavailable")?
                .confirm_data_claim(&actor, &claim.to_string(), &body.source_sha256)
                .await?;
            Ok(serde_json::json!({"confirmed":true}))
        }
        .await,
    )
}
