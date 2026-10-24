use crate::{error::ApiError, state::HttpState};
use axum::{
    extract::{Extension, State},
    Json,
};
use serde_json::Value;
use zen_agent_domain::mobile_access::AuthenticatedPrincipal;
pub(crate) async fn me(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(s.access.me(&p).await?))
}
pub(crate) async fn capabilities(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(s.access.capabilities(&p).await?))
}
pub(crate) async fn bindings(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(s.access.tool_bindings(&p).await?))
}
