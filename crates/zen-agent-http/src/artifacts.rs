use crate::{error::ApiError, json::StrictJson, state::HttpState};
use axum::{
    extract::{rejection::QueryRejection, Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::Value;
use zen_agent_app::mobile_access::service::artifact_view;
use zen_agent_domain::mobile_access::{
    AccessError, AuthenticatedPrincipal, PageQuery, SaveArtifactCommand,
};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListQuery {
    limit: Option<usize>,
    cursor: Option<String>,
    kind: Option<String>,
}
pub(crate) async fn save(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    StrictJson(c): StrictJson<SaveArtifactCommand>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if uuid::Uuid::parse_str(&c.source_result_id).is_err() {
        return Err(AccessError::invalid_input().into());
    }
    let outcome = s.access.save_artifact(&p, &c).await?;
    Ok((
        if outcome.created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(artifact_view(&outcome.artifact)?),
    ))
}
pub(crate) async fn get(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(s.access.get_artifact(&p, &id).await?))
}
pub(crate) async fn list(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|_| AccessError::invalid_input())?;
    let q = PageQuery::new(q.limit.unwrap_or(20), q.cursor, q.kind)?;
    Ok(Json(s.access.list_artifacts(&p, &q).await?))
}
