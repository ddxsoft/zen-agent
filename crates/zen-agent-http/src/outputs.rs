//! Generic output handlers delegate identity and lifecycle to the same access service.
use crate::{error::ApiError, json::StrictJson, state::HttpState};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_domain::mobile_access::*;
fn bounded<T: serde::Serialize>(value: T) -> Result<Json<T>, ApiError> {
    if serde_json::to_vec(&value)
        .map_err(|_| AccessError::invalid_result())?
        .len()
        > 65536
    {
        return Err(AccessError::new("result_too_large", 413, false).into());
    }
    Ok(Json(value))
}
pub(crate) async fn create(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    StrictJson(command): StrictJson<OutputCommand>,
) -> Result<(StatusCode, Json<OutputView>), ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        bounded(s.access.outputs()?.accept_output(&p, &id, command).await?)?,
    ))
}
pub(crate) async fn get(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<Json<OutputView>, ApiError> {
    bounded(s.access.outputs()?.get_output(&p, &id).await?)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListQuery {
    limit: Option<usize>,
    cursor: Option<String>,
}
pub(crate) async fn list(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    query: Result<Query<ListQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|_| AccessError::invalid_input())?;
    let page = s
        .access
        .outputs()?
        .list_outputs(&p, &PageQuery::new(q.limit.unwrap_or(20), q.cursor, None)?)
        .await?;
    bounded(
        json!({"schema_version":"mobile-api-v1","items":page.items,"next_cursor":page.next_cursor}),
    )
}
pub(crate) async fn cancel(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    request: axum::extract::Request,
) -> Result<(StatusCode, Json<OutputView>), ApiError> {
    crate::json::empty_cancel_body(request).await?;
    let view = s.access.outputs()?.cancel_output(&p, &id).await?;
    Ok((
        if view.phase.terminal() {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        bounded(view)?,
    ))
}
