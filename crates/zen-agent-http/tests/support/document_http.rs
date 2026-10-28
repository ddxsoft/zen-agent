#![allow(dead_code)]
#[path = "../../../zen-agent-app/tests/support/document_service.rs"]
pub mod delivery;
use axum::{
    body::{to_bytes, Body},
    http::Request,
    response::Response,
    Router,
};
pub use delivery::{command, Fixture};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

pub async fn fixture(approved: bool) -> (Fixture, Router) {
    let mut f = delivery::fixture(approved, false, false, false, false).await;
    let access = Arc::try_unwrap(f.content.access)
        .ok()
        .expect("unshared access");
    f.content.access = Arc::new(access.with_documents(Arc::new(f.service.clone())));
    let router = zen_agent_http::router(zen_agent_http::HttpState::new(f.content.access.clone()));
    (f, router)
}
pub async fn request(
    router: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
    range: Option<&str>,
) -> Response {
    let mut r = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "api.example")
        .header("content-type", "application/json");
    if let Some(token) = token {
        r = r.header("authorization", format!("Bearer {token}"));
    }
    if let Some(range) = range {
        r = r.header("range", range);
    }
    router
        .clone()
        .oneshot(r.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap()
}
pub async fn json(
    router: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, Value) {
    let response = request(router, method, path, token, body, None).await;
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}
pub async fn accept(f: &Fixture, router: &Router) -> String {
    let (status, value) = json(
        router,
        "POST",
        &format!("/api/v1/outputs/{}/exports", f.ready.output_id),
        Some("fixture-a"),
        &serde_json::to_string(&command()).unwrap(),
    )
    .await;
    assert_eq!(status, 202, "{value}");
    value["export_id"].as_str().unwrap().to_owned()
}
pub async fn ready(f: &Fixture, router: &Router) -> String {
    let id = accept(f, router).await;
    f.phase(
        &id,
        zen_agent_domain::document_delivery::DocumentExportPhase::Ready,
    )
    .await;
    id
}
