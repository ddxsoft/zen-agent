//! Authenticated metadata and bounded binary delivery over the durable export service.
use crate::{error::ApiError, json::StrictJson, state::HttpState};
use axum::{
    body::{Body, Bytes},
    extract::{Extension, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use futures::Stream;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::OwnedSemaphorePermit, task::JoinHandle, time::Instant};
use zen_agent_domain::{document_delivery::*, mobile_access::*};

fn checked_id(id: &str) -> AccessResult<()> {
    if uuid::Uuid::parse_str(id).map(|u| u.to_string()).as_deref() != Ok(id) {
        return Err(AccessError::invalid_input());
    }
    Ok(())
}
fn view(v: DocumentExportView) -> AccessResult<Value> {
    let ready = v.phase == DocumentExportPhase::Ready;
    let file = ready.then(|| format!("/api/v1/document-exports/{}/file", v.export_id));
    let pages: Vec<_> = if ready {
        (1..=v.page_count.unwrap_or(0))
            .map(|page| format!("/api/v1/document-exports/{}/pages/{page}", v.export_id))
            .collect()
    } else {
        Vec::new()
    };
    let mut value = serde_json::to_value(v).map_err(|_| AccessError::invalid_result())?;
    value["schema_version"] = json!("mobile-api-v1");
    value["file_url"] = json!(file);
    value["page_urls"] = json!(pages);
    Ok(value)
}
fn bounded(value: Value) -> Result<Json<Value>, ApiError> {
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
    StrictJson(c): StrictJson<DocumentExportCommand>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    checked_id(&id)?;
    Ok((
        StatusCode::ACCEPTED,
        bounded(view(s.access.documents()?.accept(&p, &id, c).await?)?)?,
    ))
}
pub(crate) async fn get(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    checked_id(&id)?;
    bounded(view(s.access.documents()?.get(&p, &id).await?)?)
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
    Path(id): Path<String>,
    query: Result<Query<ListQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    checked_id(&id)?;
    let Query(q) = query.map_err(|_| AccessError::invalid_input())?;
    let limit = q.limit.unwrap_or(20);
    if !(1..=50).contains(&limit) {
        return Err(AccessError::invalid_input().into());
    }
    let page = s
        .access
        .documents()?
        .list(&p, &id, &PageQuery::new(limit, q.cursor, None)?)
        .await?;
    let items = page
        .items
        .into_iter()
        .map(view)
        .collect::<AccessResult<Vec<_>>>()?;
    bounded(
        json!({"schema_version":"mobile-api-v1", "items":items, "next_cursor":page.next_cursor}),
    )
}
pub(crate) async fn cancel(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    request: axum::extract::Request,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    checked_id(&id)?;
    crate::json::empty_cancel_body(request).await?;
    let v = s.access.documents()?.cancel(&p, &id).await?;
    Ok((
        if v.phase.terminal() {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        },
        bounded(view(v)?)?,
    ))
}
pub(crate) async fn delete(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    checked_id(&id)?;
    s.access.documents()?.delete(&p, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub(crate) async fn pdf(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    download(s, p, id, None, headers).await
}
pub(crate) async fn page(
    State(s): State<HttpState>,
    Extension(p): Extension<AuthenticatedPrincipal>,
    Path((id, page)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let page = page
        .parse::<u16>()
        .ok()
        .filter(|n| (1..=20).contains(n))
        .ok_or_else(AccessError::not_found)?;
    download(s, p, id, Some(page), headers).await
}
async fn download(
    s: HttpState,
    p: AuthenticatedPrincipal,
    id: String,
    page: Option<u16>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    checked_id(&id)?;
    let service = s.access.documents()?;
    let v = service.get(&p, &id).await?;
    if v.phase != DocumentExportPhase::Ready {
        return Err(AccessError::conflict().into());
    }
    if headers.contains_key(header::RANGE) {
        return Err(AccessError::new("range_not_supported", 416, false).into());
    }
    if page.is_some_and(|page| page > v.page_count.unwrap_or(0)) {
        return Err(AccessError::not_found().into());
    }
    let permit = s
        .document_downloads
        .clone()
        .try_acquire_owned()
        .map_err(|_| AccessError::new("download_capacity_exceeded", 429, true))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let bytes = tokio::time::timeout_at(deadline, async {
        let bytes = match page {
            Some(page) => service.preview_page(&p, &id, page).await?,
            None => service.download_pdf(&p, &id).await?,
        };
        let v = service.get(&p, &id).await?;
        if v.phase != DocumentExportPhase::Ready {
            return Err(AccessError::conflict());
        }
        if bytes.is_empty()
            || bytes.len()
                > if page.is_some() {
                    1024 * 1024
                } else {
                    8 * 1024 * 1024
                }
        {
            return Err(AccessError::invalid_result());
        }
        Ok(bytes)
    })
    .await
    .map_err(|_| AccessError::new("download_deadline_exceeded", 504, false))??;
    let len = bytes.len();
    let body = DownloadBody::new(bytes, permit, deadline);
    let mut response = Response::builder()
        .header(
            header::CONTENT_TYPE,
            if page.is_some() {
                "image/png"
            } else {
                "application/pdf"
            },
        )
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff");
    if page.is_none() {
        response = response.header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"report-{id}.pdf\""),
        );
    }
    response
        .body(Body::from_stream(body))
        .map_err(|_| AccessError::invalid_result().into())
}

// Both the bytes and the instance-wide permit are owned by the response body.
// The deadline also runs while an idle client never polls its next frame.
struct DownloadLease {
    bytes: Option<Bytes>,
    permit: Option<OwnedSemaphorePermit>,
    offset: usize,
}
impl DownloadLease {
    fn release(&mut self) {
        self.bytes = None;
        self.permit = None;
    }
}
struct DownloadBody {
    lease: Arc<Mutex<DownloadLease>>,
    timer: JoinHandle<()>,
    deadline: Instant,
    finished: bool,
}
impl DownloadBody {
    fn new(bytes: Vec<u8>, permit: OwnedSemaphorePermit, deadline: Instant) -> Self {
        let lease = Arc::new(Mutex::new(DownloadLease {
            bytes: Some(Bytes::from(bytes)),
            permit: Some(permit),
            offset: 0,
        }));
        let weak = Arc::downgrade(&lease);
        let timer = tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            if let Some(lease) = weak.upgrade() {
                lease.lock().unwrap_or_else(|p| p.into_inner()).release();
            }
        });
        Self {
            lease,
            timer,
            deadline,
            finished: false,
        }
    }
}
impl Stream for DownloadBody {
    type Item = Result<Bytes, io::Error>;
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.finished {
            return Poll::Ready(None);
        }
        let mut lease = self.lease.lock().unwrap_or_else(|p| p.into_inner());
        if Instant::now() >= self.deadline || lease.bytes.is_none() {
            lease.release();
            drop(lease);
            self.finished = true;
            return Poll::Ready(Some(Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "download_deadline_exceeded",
            ))));
        }
        let bytes = lease.bytes.as_ref().unwrap();
        if lease.offset == bytes.len() {
            lease.release();
            drop(lease);
            self.finished = true;
            self.timer.abort();
            return Poll::Ready(None);
        }
        let end = (lease.offset + 16384).min(bytes.len());
        let chunk = bytes.slice(lease.offset..end);
        lease.offset = end;
        Poll::Ready(Some(Ok(chunk)))
    }
}
impl Drop for DownloadBody {
    fn drop(&mut self) {
        self.timer.abort();
        self.lease
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .release();
    }
}
