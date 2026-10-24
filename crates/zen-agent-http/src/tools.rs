use crate::{error::ApiError, json::StrictJson, state::HttpState};
use axum::{
    extract::{Extension, Path, State},
    Json,
};
use serde_json::Value;
use zen_agent_domain::mobile_access::{AuthenticatedPrincipal, ToolCallCommand};
pub(crate) async fn call(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    StrictJson(c): StrictJson<ToolCallCommand>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(s.access.call_tool(&p, c.clone()).await.map_err(
        |e| ApiError::new(e).with_request(&c.request_id),
    )?))
}
pub(crate) async fn result(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(s.access.get_receipt(&p, &id).await?))
}
