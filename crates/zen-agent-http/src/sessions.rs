use crate::{error::ApiError, json::StrictJson, state::HttpState};
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_app::mobile_access::service::timestamp;
use zen_agent_domain::mobile_access::*;
fn view(s: &OwnedSession) -> Result<Value, ApiError> {
    Ok(
        json!({"schema_version":"mobile-api-v1","session_id":s.session_id,"title":s.title,"created_at":timestamp(s.created_at)?}),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListQuery {
    limit: Option<usize>,
    cursor: Option<String>,
}
pub(crate) async fn create(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    StrictJson(c): StrictJson<CreateSessionCommand>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    Ok((
        StatusCode::CREATED,
        Json(view(
            &s.access.remote_sessions().create_session(&p, &c).await?,
        )?),
    ))
}
pub(crate) async fn get(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(view(
        &s.access.remote_sessions().get_session(&p, &id).await?,
    )?))
}
pub(crate) async fn list(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    q: Result<Query<ListQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = q.map_err(|_| AccessError::invalid_input())?;
    let page = s
        .access
        .remote_sessions()
        .list_sessions(&p, &PageQuery::new(q.limit.unwrap_or(20), q.cursor, None)?)
        .await?;
    let items = page.items.iter().map(view).collect::<Result<Vec<_>, _>>()?;
    Ok(Json(
        json!({"schema_version":"mobile-api-v1","items":items,"next_cursor":page.next_cursor}),
    ))
}
fn admission_view(r: &MessageAdmission) -> Value {
    json!({"schema_version":"mobile-api-v1","session_id":r.session_id,"client_message_id":r.client_message_id,"turn_id":r.turn_id,"status":r.status,"revision":r.revision,"execution_blocked":r.execution_blocked,"status_url":format!("/api/v1/sessions/{}/turns/{}",r.session_id,r.turn_id),"events_url":format!("/api/v1/sessions/{}/events",r.session_id)})
}
pub(crate) async fn message(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    StrictJson(c): StrictJson<MessageCommand>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if uuid::Uuid::parse_str(&c.client_message_id).is_err()
        || c.context_refs
            .iter()
            .any(|r| uuid::Uuid::parse_str(&r.artifact_id).is_err())
    {
        return Err(AccessError::invalid_input().into());
    }
    let r = s
        .access
        .remote_sessions()
        .accept_message(&p, &id, c)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(admission_view(&r))))
}
pub(crate) async fn turn(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path((id, turn)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let r = s.access.remote_sessions().get_turn(&p, &id, &turn).await?;
    Ok(Json(admission_view(&r)))
}

pub(crate) async fn history(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    q: Result<Query<ListQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = q.map_err(|_| AccessError::invalid_input())?;
    let page = s
        .access
        .remote_sessions()
        .history(
            &p,
            &id,
            &PageQuery::new(q.limit.unwrap_or(20), q.cursor, None)?,
        )
        .await?;
    Ok(Json(
        json!({"schema_version":"mobile-api-v1","items":page.items,"next_cursor":page.next_cursor}),
    ))
}
pub(crate) async fn cancel(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path((id, turn)): Path<(String, String)>,
    request: axum::extract::Request,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    crate::json::empty_cancel_body(request).await?;
    let r = s
        .access
        .remote_sessions()
        .cancel_turn(&p, &id, &turn)
        .await?;
    Ok((
        if r.status.is_active() {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        },
        Json(admission_view(&r)),
    ))
}
pub(crate) async fn events(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    let subscription = s.access.events().subscribe(&p, &id).await?;
    let stream = futures::stream::unfold(subscription, |mut sub| async move {
        let value = sub.next_event().await?;
        let kind = value["type"].as_str().unwrap_or("event").to_owned();
        let event = axum::response::sse::Event::default()
            .event(kind)
            .json_data(value)
            .ok()?;
        Some((Ok::<_, std::convert::Infallible>(event), sub))
    });
    Ok(axum::response::Sse::new(stream).keep_alive(
        axum::response::sse::KeepAlive::new().interval(std::time::Duration::from_secs(15)),
    ))
}
