use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, HeaderMap, Method, Request, StatusCode},
    Router,
};
use futures::StreamExt;
use serde_json::Value;
use std::net::SocketAddr;
use std::pin::Pin;
use zen_agent_app::{RuntimeTestBuilder, ZenAgentApp};

use super::{router, WorkbenchConfig, WorkbenchState};

pub(crate) const TOKEN: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
pub(crate) const HOST: &str = "127.0.0.1:54321";
pub(crate) const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";

pub(crate) async fn fixture() -> (Router, ZenAgentApp, WorkbenchState) {
    fixture_with_limit(8).await
}

pub(crate) async fn fixture_with_limit(
    max_sse_connections: usize,
) -> (Router, ZenAgentApp, WorkbenchState) {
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
            max_sse_connections,
        },
        TOKEN,
    );
    let router = router(state.clone());
    (router, app, state)
}

pub(crate) fn authorized_request(
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Request<Body> {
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
    request
}

pub(crate) async fn call(
    router: &Router,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, HeaderMap, Value) {
    let request = authorized_request(method, path, body);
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

pub(crate) async fn open_sse(
    router: &Router,
    path: &str,
    last_event_id: Option<&str>,
) -> (StatusCode, HeaderMap, Body) {
    let mut request = authorized_request(Method::GET, path, None);
    if let Some(last_event_id) = last_event_id {
        request
            .headers_mut()
            .insert("last-event-id", last_event_id.parse().unwrap());
    }
    let response = tower::ServiceExt::oneshot(router.clone(), request)
        .await
        .expect("router response");
    let status = response.status();
    let headers = response.headers().clone();
    (status, headers, response.into_body())
}

pub(crate) struct SseFrame {
    pub id: Option<String>,
    pub event: Option<String>,
    pub data: Value,
}

pub(crate) struct SseFrames {
    stream: Pin<Box<dyn futures::Stream<Item = Result<axum::body::Bytes, axum::Error>> + Send>>,
    buffer: Vec<u8>,
}

impl SseFrames {
    pub(crate) fn new(body: Body) -> Self {
        Self {
            stream: Box::pin(body.into_data_stream()),
            buffer: Vec::new(),
        }
    }

    pub(crate) async fn next_frame(&mut self) -> Option<SseFrame> {
        loop {
            if let Some(position) = self.buffer.windows(2).position(|window| window == b"\n\n") {
                let block = self.buffer[..position].to_vec();
                self.buffer.drain(..position + 2);
                let frame = parse_frame(&block);
                if frame.is_some() {
                    return frame;
                }
                continue;
            }
            match self.stream.next().await? {
                Ok(chunk) => self.buffer.extend_from_slice(&chunk),
                Err(_) => return None,
            }
        }
    }
}

fn parse_frame(block: &[u8]) -> Option<SseFrame> {
    let text = std::str::from_utf8(block).ok()?;
    let mut id = None;
    let mut event = None;
    let mut data = String::new();
    for line in text.lines() {
        if line.starts_with(':') {
            continue;
        }
        if let Some(value) = line.strip_prefix("id:") {
            id = Some(value.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("event:") {
            event = Some(value.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(value.trim_start());
        }
    }
    if id.is_none() && event.is_none() && data.is_empty() {
        return None;
    }
    let data = if data.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&data).unwrap_or(Value::String(data))
    };
    Some(SseFrame { id, event, data })
}
