use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, HeaderMap, Method, Request, StatusCode},
    Router,
};
use serde_json::Value;
use std::net::SocketAddr;
use zen_agent_app::{RuntimeTestBuilder, ZenAgentApp};

use super::{router, WorkbenchConfig, WorkbenchState};

pub(crate) const TOKEN: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
pub(crate) const HOST: &str = "127.0.0.1:54321";
pub(crate) const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";

pub(crate) async fn fixture() -> (Router, ZenAgentApp, WorkbenchState) {
    let app = RuntimeTestBuilder::sqlite()
        .build_app()
        .await
        .expect("test app");
    let state = WorkbenchState::new(
        app.clone(),
        WorkbenchConfig {
            listen_address: HOST.parse::<SocketAddr>().unwrap(),
            allowed_origins: vec![
                ALLOWED_ORIGIN.to_owned(),
                "http://localhost:5173".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            max_sse_connections: 8,
        },
        TOKEN,
    );
    let router = router(state.clone());
    (router, app, state)
}

pub(crate) async fn call(
    router: &Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, HeaderMap, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ALLOWED_ORIGIN)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    let body = match body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let mut request = builder.body(body).expect("request");
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:50001".parse::<SocketAddr>().unwrap()));
    let response = tower::ServiceExt::oneshot(router.clone(), request)
        .await
        .expect("router response");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("response body");
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            Value::String(String::from_utf8_lossy(&bytes).into_owned())
        })
    };
    (status, headers, value)
}
