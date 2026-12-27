use std::net::{IpAddr, SocketAddr};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use zen_agent_app::{LocalWorkbenchAuthProof, TrustedIngressContext};

use super::{
    error::WorkbenchApiError,
    WorkbenchState,
};

const QUERY_TOKEN_KEYS: [&str; 4] = ["token", "access_token", "bearer", "bootstrap_token"];

const X_CONTENT_TYPE_OPTIONS: HeaderName = HeaderName::from_static("x-content-type-options");
const X_FRAME_OPTIONS: HeaderName = HeaderName::from_static("x-frame-options");

pub(crate) async fn authorize(
    State(state): State<WorkbenchState>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(peer) = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect_info| connect_info.0)
    else {
        return apply_security_headers(WorkbenchApiError::non_loopback_peer().into_response(), None);
    };
    if !state.listen_address.ip().is_loopback() || !peer.ip().is_loopback() {
        return apply_security_headers(WorkbenchApiError::non_loopback_peer().into_response(), None);
    }
    let validated_host = match validate_host(&state, request.headers(), request.uri()) {
        Ok(host) => host,
        Err(error) => return apply_security_headers(error.into_response(), None),
    };
    let cors_origin = match validate_origin(&state, request.headers(), &validated_host) {
        Ok(origin) => origin,
        Err(error) => return apply_security_headers(error.into_response(), None),
    };
    if query_contains_token(request.uri()) {
        return apply_security_headers(
            WorkbenchApiError::query_token_forbidden().into_response(),
            cors_origin.as_deref(),
        );
    }
    if request.method() == Method::OPTIONS {
        let Some(origin) = cors_origin.as_deref() else {
            return apply_security_headers(
                WorkbenchApiError::origin_denied().into_response(),
                None,
            );
        };
        return apply_security_headers(preflight_response(), Some(origin));
    }
    let auth_proof = match authenticate(&state, request.headers()) {
        Ok(proof) => proof,
        Err(error) => return apply_security_headers(error.into_response(), cors_origin.as_deref()),
    };
    let ingress = match TrustedIngressContext::local_workbench(
        state.listen_address,
        peer,
        auth_proof,
    ) {
        Ok(ingress) => ingress,
        Err(_) => {
            return apply_security_headers(
                WorkbenchApiError::non_loopback_peer().into_response(),
                cors_origin.as_deref(),
            );
        }
    };
    request.extensions_mut().insert(ingress);
    let response = next.run(request).await;
    apply_security_headers(response, cors_origin.as_deref())
}

pub(crate) fn query_contains_token(uri: &axum::http::Uri) -> bool {
    uri.query().is_some_and(|query| {
        url::form_urlencoded::parse(query.as_bytes()).any(|(key, _)| {
            let key = key.to_ascii_lowercase();
            QUERY_TOKEN_KEYS.contains(&key.as_str())
        })
    })
}

fn expected_authorities(listen_address: SocketAddr) -> Vec<String> {
    let port = listen_address.port();
    let mut authorities = match listen_address.ip() {
        IpAddr::V4(ip) => vec![format!("{ip}:{port}"), format!("localhost:{port}")],
        IpAddr::V6(ip) => vec![format!("[{ip}]:{port}"), format!("localhost:{port}")],
    };
    if port == 80 {
        match listen_address.ip() {
            IpAddr::V4(ip) => {
                authorities.push(ip.to_string());
                authorities.push("localhost".to_owned());
            }
            IpAddr::V6(ip) => {
                authorities.push(format!("[{ip}]"));
                authorities.push("localhost".to_owned());
            }
        }
    }
    authorities
}

fn authorities_match(listen_address: SocketAddr, a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if listen_address.port() == 80 {
        let a = a.strip_suffix(":80").unwrap_or(a);
        let b = b.strip_suffix(":80").unwrap_or(b);
        return a.eq_ignore_ascii_case(b);
    }
    false
}

pub(crate) fn validate_host(
    state: &WorkbenchState,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
) -> Result<String, WorkbenchApiError> {
    let hosts = headers.get_all(header::HOST).iter().collect::<Vec<_>>();
    if hosts.len() != 1 {
        return Err(WorkbenchApiError::host_denied());
    }
    let host = hosts[0]
        .to_str()
        .map_err(|_| WorkbenchApiError::host_denied())?;
    let authorized = expected_authorities(state.listen_address)
        .iter()
        .any(|expected| expected.eq_ignore_ascii_case(host));
    if !authorized {
        return Err(WorkbenchApiError::host_denied());
    }
    if uri
        .authority()
        .is_some_and(|authority| !authorities_match(state.listen_address, authority.as_str(), host))
    {
        return Err(WorkbenchApiError::host_denied());
    }
    Ok(host.to_owned())
}

fn validate_origin(
    state: &WorkbenchState,
    headers: &HeaderMap,
    validated_host: &str,
) -> Result<Option<String>, WorkbenchApiError> {
    let origins = headers.get_all(header::ORIGIN).iter().collect::<Vec<_>>();
    if origins.len() > 1 {
        return Err(WorkbenchApiError::origin_denied());
    }
    let Some(value) = origins.first() else {
        return Ok(None);
    };
    let origin = value
        .to_str()
        .map_err(|_| WorkbenchApiError::origin_denied())?;
    if origin == "*" || origin.eq_ignore_ascii_case("null") {
        return Err(WorkbenchApiError::origin_denied());
    }
    if state
        .allowed_origins
        .iter()
        .any(|allowed| allowed == origin)
    {
        Ok(Some(origin.to_owned()))
    } else if state.static_dir.is_some()
        && origin.len() > 7
        && origin[..7].eq_ignore_ascii_case("http://")
        && authorities_match(state.listen_address, &origin[7..], validated_host)
    {
        Ok(None)
    } else {
        Err(WorkbenchApiError::origin_denied())
    }
}

fn authenticate(
    state: &WorkbenchState,
    headers: &HeaderMap,
) -> Result<LocalWorkbenchAuthProof, WorkbenchApiError> {
    let values = headers
        .get_all(header::AUTHORIZATION)
        .iter()
        .collect::<Vec<_>>();
    if values.len() != 1 {
        return Err(WorkbenchApiError::unauthenticated());
    }
    let raw = values[0]
        .to_str()
        .map_err(|_| WorkbenchApiError::unauthenticated())?;
    let Some((scheme, token)) = raw.split_once(' ') else {
        return Err(WorkbenchApiError::unauthenticated());
    };
    if !scheme.eq_ignore_ascii_case("bearer")
        || token.is_empty()
        || token.chars().any(char::is_whitespace)
    {
        return Err(WorkbenchApiError::unauthenticated());
    }
    state
        .token_verifier
        .verify_bearer(token)
        .ok_or_else(WorkbenchApiError::unauthenticated)
}

fn preflight_response() -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type, Last-Event-ID"),
    );
    response
}

fn apply_security_headers(mut response: Response, allowed_origin: Option<&str>) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if !headers
        .get_all(header::VARY)
        .iter()
        .any(|value| value.as_bytes().eq_ignore_ascii_case(b"Origin"))
    {
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    if let Some(origin) = allowed_origin {
        if let Ok(value) = HeaderValue::from_str(origin) {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
    }
    response
}

#[cfg(test)]
mod tests {
use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::{ConnectInfo, Extension},
    http::{header, HeaderMap, Method, Request, StatusCode},
    middleware,
    routing::get,
    Json, Router,
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use zen_agent_app::RuntimeTestBuilder;
use crate::workbench::WorkbenchConfig;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const HOST: &str = "127.0.0.1:54321";
const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";
const ALLOWED_ORIGIN_LOCALHOST: &str = "http://localhost:5173";

async fn test_state() -> WorkbenchState {
    let app = RuntimeTestBuilder::sqlite()
        .build_app()
        .await
        .expect("test app");
    WorkbenchState::new(
        app,
        WorkbenchConfig {
            listen_address: HOST.parse::<SocketAddr>().unwrap(),
            allowed_origins: vec![
                ALLOWED_ORIGIN.to_owned(),
                ALLOWED_ORIGIN_LOCALHOST.to_owned(),
                "tauri://localhost".to_owned(),
            ],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    )
}

#[derive(serde::Deserialize)]
struct ProbeInput {
    value: u32,
}

async fn probe_get(Extension(ctx): Extension<TrustedIngressContext>) -> Json<Value> {
    Json(json!({
        "local_workbench": ctx.is_local_workbench(),
        "reusable": ctx.allows_reusable(),
        "origin": ctx.origin().map(|origin| format!("{origin:?}")),
    }))
}

async fn probe_post(
    Extension(ctx): Extension<TrustedIngressContext>,
    crate::workbench::error::WorkbenchJson(input): crate::workbench::error::WorkbenchJson<
        ProbeInput,
    >,
) -> Json<Value> {
    Json(json!({
        "local_workbench": ctx.is_local_workbench(),
        "value": input.value,
    }))
}

fn probe_router(state: WorkbenchState) -> Router {
    Router::<WorkbenchState>::new()
        .route(
            "/api/workbench/v1/probe",
            get(probe_get).post(probe_post),
        )
        .layer(middleware::from_fn_with_state(state.clone(), authorize))
        .with_state(state)
}

fn valid_request(method: Method, path: &str) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ALLOWED_ORIGIN)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:50001".parse::<SocketAddr>().unwrap()));
    request
}

async fn send(router: Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = tower::ServiceExt::oneshot(router, request)
        .await
        .expect("router response");
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("response body");
    let value = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).expect("json body")
    };
    (status, headers, value)
}

#[tokio::test]
async fn rejects_non_loopback_peer_with_403() {
    let state = test_state().await;
    let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
    request
        .extensions_mut()
        .insert(ConnectInfo("192.0.2.1:50001".parse::<SocketAddr>().unwrap()));
    let (status, headers, body) = send(probe_router(state), request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.non_loopback_peer");
    assert_eq!(body["schema_version"], "zen.workbench.error/v1");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn rejects_dns_rebinding_host_mismatch_with_403() {
    let state = test_state().await;
    for host in ["evil.example:54321", "127.0.0.1:54322"] {
        let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
        request.headers_mut().insert(
            header::HOST,
            host.parse().unwrap(),
        );
        let (status, _, body) = send(probe_router(state.clone()), request).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "host {host}: {body}");
        assert_eq!(body["error"], "workbench.host_denied");
    }
    let mut duplicate = valid_request(Method::GET, "/api/workbench/v1/probe");
    duplicate.headers_mut().append(header::HOST, HOST.parse().unwrap());
    let (status, _, body) = send(probe_router(state.clone()), duplicate).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.host_denied");

    let mut authority = valid_request(
        Method::GET,
        "http://evil.example:54321/api/workbench/v1/probe",
    );
    authority.headers_mut().insert(header::HOST, HOST.parse().unwrap());
    let (status, _, body) = send(probe_router(state), authority).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.host_denied");
}

#[tokio::test]
async fn rejects_unlisted_origin_with_403() {
    let state = test_state().await;
    let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
    request
        .headers_mut()
        .insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    let (status, _, body) = send(probe_router(state.clone()), request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.origin_denied");

    let mut duplicate = valid_request(Method::GET, "/api/workbench/v1/probe");
    duplicate
        .headers_mut()
        .append(header::ORIGIN, ALLOWED_ORIGIN_LOCALHOST.parse().unwrap());
    let (status, _, body) = send(probe_router(state), duplicate).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.origin_denied");
}

#[tokio::test]
async fn rejects_query_token_with_400() {
    let state = test_state().await;
    for query in [
        "token=abc",
        "access_token=abc",
        "bearer=abc",
        "bootstrap_token=abc",
        "TOKEN=abc",
        "%74oken=abc",
    ] {
        let request = valid_request(
            Method::GET,
            &format!("/api/workbench/v1/probe?{query}"),
        );
        let (status, headers, body) = send(probe_router(state.clone()), request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "query {query}: {body}");
        assert_eq!(body["error"], "workbench.query_token_forbidden");
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], ALLOWED_ORIGIN);
    }
}

#[tokio::test]
async fn accepts_loopback_host_aliases_and_ipv6_bindings() {
    let state = test_state().await;
    for host in [HOST, "localhost:54321", "LOCALHOST:54321"] {
        let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        let (status, _, body) = send(probe_router(state.clone()), request).await;
        assert_eq!(status, StatusCode::OK, "host {host}: {body}");
    }

    let app = RuntimeTestBuilder::sqlite()
        .build_app()
        .await
        .expect("test app");
    let ipv6_state = WorkbenchState::new(
        app,
        WorkbenchConfig {
            listen_address: "[::1]:54321".parse().unwrap(),
            allowed_origins: vec![ALLOWED_ORIGIN.to_owned()],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    );
    for host in ["[::1]:54321", "localhost:54321"] {
        let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        let (status, _, body) = send(probe_router(ipv6_state.clone()), request).await;
        assert_eq!(status, StatusCode::OK, "host {host}: {body}");
    }
    let mut denied = valid_request(Method::GET, "/api/workbench/v1/probe");
    denied
        .headers_mut()
        .insert(header::HOST, "127.0.0.1:54321".parse().unwrap());
    let (status, _, body) = send(probe_router(ipv6_state), denied).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.host_denied");

    let app80 = RuntimeTestBuilder::sqlite()
        .build_app()
        .await
        .expect("test app");
    let port80_state = WorkbenchState::new(
        app80,
        WorkbenchConfig {
            listen_address: "127.0.0.1:80".parse().unwrap(),
            allowed_origins: vec![ALLOWED_ORIGIN.to_owned()],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    );
    for host in ["127.0.0.1", "localhost", "127.0.0.1:80", "localhost:80"] {
        let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
        request
            .headers_mut()
            .insert(header::HOST, host.parse().unwrap());
        let (status, _, body) = send(probe_router(port80_state.clone()), request).await;
        assert_eq!(status, StatusCode::OK, "port 80 host {host}: {body}");
    }
    let mut uri_port80 = valid_request(Method::GET, "http://127.0.0.1:80/api/workbench/v1/probe");
    uri_port80
        .headers_mut()
        .insert(header::HOST, "127.0.0.1".parse().unwrap());
    let (status, _, body) = send(probe_router(port80_state), uri_port80).await;
    assert_eq!(status, StatusCode::OK, "port 80 authority match: {body}");
}

#[tokio::test]
async fn rejects_missing_or_wrong_bearer_with_401() {
    let state = test_state().await;
    let mut missing = valid_request(Method::GET, "/api/workbench/v1/probe");
    missing.headers_mut().remove(header::AUTHORIZATION);
    let (status, _, body) = send(probe_router(state.clone()), missing).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "workbench.unauthenticated");

    for value in [
        "Bearer wrong".to_owned(),
        format!("Basic {TOKEN}"),
        TOKEN.to_owned(),
    ] {
        let mut request = valid_request(Method::GET, "/api/workbench/v1/probe");
        request
            .headers_mut()
            .insert(header::AUTHORIZATION, value.parse().unwrap());
        let (status, _, body) = send(probe_router(state.clone()), request).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "value {value}: {body}");
        assert_eq!(body["error"], "workbench.unauthenticated");
    }

    let mut duplicate = valid_request(Method::GET, "/api/workbench/v1/probe");
    duplicate
        .headers_mut()
        .append(header::AUTHORIZATION, format!("Bearer {TOKEN}").parse().unwrap());
    let (status, _, body) = send(probe_router(state), duplicate).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "workbench.unauthenticated");
}

#[tokio::test]
async fn allows_options_preflight_only_for_allowed_origin_without_credentials_or_wildcard() {
    let state = test_state().await;
    let mut preflight = valid_request(Method::OPTIONS, "/api/workbench/v1/probe");
    preflight.headers_mut().remove(header::AUTHORIZATION);
    preflight.headers_mut().insert(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        "POST".parse().unwrap(),
    );
    let (status, headers, body) = send(probe_router(state.clone()), preflight).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(body.is_null());
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], ALLOWED_ORIGIN);
    assert_eq!(headers[header::VARY], "Origin");
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
    assert_ne!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
    let allowed_headers = headers[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap();
    for expected in ["Authorization", "Content-Type", "Last-Event-ID"] {
        assert!(allowed_headers.contains(expected), "{allowed_headers}");
    }
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");

    let mut denied = valid_request(Method::OPTIONS, "/api/workbench/v1/probe");
    denied.headers_mut().remove(header::AUTHORIZATION);
    denied
        .headers_mut()
        .insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    let (status, _, body) = send(probe_router(state.clone()), denied).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.origin_denied");

    let mut missing = valid_request(Method::OPTIONS, "/api/workbench/v1/probe");
    missing.headers_mut().remove(header::AUTHORIZATION);
    missing.headers_mut().remove(header::ORIGIN);
    let (status, _, body) = send(probe_router(state), missing).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "workbench.origin_denied");
}

#[tokio::test]
async fn valid_bearer_and_headers_injects_local_workbench_ingress_and_security_headers() {
    let state = test_state().await;
    let request = valid_request(Method::GET, "/api/workbench/v1/probe");
    let (status, headers, body) = send(probe_router(state.clone()), request).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["local_workbench"], true);
    assert_eq!(body["reusable"], true);
    assert_eq!(body["origin"], "LocalInteractive");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], ALLOWED_ORIGIN);
    assert_eq!(headers[header::VARY], "Origin");
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));

    let mut without_origin = valid_request(Method::GET, "/api/workbench/v1/probe");
    without_origin.headers_mut().remove(header::ORIGIN);
    let (status, headers, _) = send(probe_router(state), without_origin).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
}

#[tokio::test]
async fn rejects_json_body_over_256kib_with_400() {
    let state = test_state().await;
    let large = format!(
        r#"{{"value":1,"padding":"{}"}}"#,
        "x".repeat(256 * 1024)
    );
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/api/workbench/v1/probe")
        .header(header::HOST, HOST)
        .header(header::ORIGIN, ALLOWED_ORIGIN)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(large))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo("127.0.0.1:50001".parse::<SocketAddr>().unwrap()));
    let (status, headers, body) = send(probe_router(state.clone()), request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "workbench.body_too_large");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");

    let mut ok = Request::builder()
        .method(Method::POST)
        .uri("/api/workbench/v1/probe")
        .header(header::HOST, HOST)
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Body::from(r#"{"value":7}"#))
        .unwrap();
    ok.extensions_mut()
        .insert(ConnectInfo("127.0.0.1:50001".parse::<SocketAddr>().unwrap()));
    let (status, _, body) = send(probe_router(state), ok).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["local_workbench"], true);
    assert_eq!(body["value"], 7);
}

}
