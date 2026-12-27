//! v0.33.0 end-to-end acceptance suite: controlled same-origin static asset
//! hosting, strict CSP/security headers, deterministic SPA fallback, traversal
//! & query-token rejection, and same-origin API `Origin` handling without CORS.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Result;
use axum::extract::ConnectInfo;
use axum::http::Request as AxumRequest;
use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;
use zen_agent_adapters::{SqliteRuntimeStateStore, StubChatModel};
use zen_agent_app::RuntimeBuilder;
use zen_agent_domain::ApprovalTtlPolicy;
use zen_agent_http::workbench::{router, WorkbenchConfig, WorkbenchState};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const EXPECTED_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; font-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

struct StaticFixture {
    _dir: tempfile::TempDir,
    #[allow(dead_code)]
    static_root: PathBuf,
    client: Client,
    addr: SocketAddr,
    state: WorkbenchState,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl StaticFixture {
    async fn new(allowed_origins: Vec<String>) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        let static_root = dir.path().join("workbench-web");
        std::fs::create_dir_all(&workspace)?;
        std::fs::create_dir_all(static_root.join("assets"))?;
        std::fs::write(
            static_root.join("index.html"),
            "<!doctype html><html><body>zen-workbench-root</body></html>",
        )?;
        std::fs::write(
            static_root.join("assets/app-abc123.js"),
            "console.log('zen-workbench-asset');",
        )?;
        std::fs::write(static_root.join(".hidden"), "secret-hidden")?;
        std::fs::write(dir.path().join("secret"), "outside-secret")?;

        let db_path = dir.path().join("db/runtime.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap())?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(db_url)
            .with_sqlite_runtime_state_store(store)
            .with_workspace_root(workspace)
            .build_with_chat_model(StubChatModel)
            .await?;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let canonical_static = std::fs::canonicalize(&static_root)?;
        let state = WorkbenchState::new(
            app,
            WorkbenchConfig {
                listen_address: addr,
                allowed_origins,
                static_dir: Some(canonical_static),
                max_sse_connections: 8,
            },
            TOKEN,
        );
        let service = router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let stop = state.shutdown_token();
        let server = tokio::spawn(async move {
            axum::serve(listener, service)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
        });
        let client = Client::builder().no_proxy().build()?;
        Ok(Self {
            _dir: dir,
            static_root,
            client,
            addr,
            state,
            server,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    async fn shutdown(self) {
        self.state.shutdown_and_drain().await;
        let _ = self.server.await;
    }
}

async fn send_raw_http(addr: SocketAddr, request: &str) -> Result<String> {
    let mut stream = TcpStream::connect(addr).await?;
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn assert_security_headers(headers: &reqwest::header::HeaderMap) {
    assert_eq!(
        headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some(EXPECTED_CSP)
    );
    assert_eq!(
        headers.get("x-frame-options").and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers.get("referrer-policy").and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
}

#[tokio::test]
async fn static_hosting_serves_spa_assets_and_enforces_security_boundaries() -> Result<()> {
    let fx = StaticFixture::new(vec![]).await?;

    // 1. GET / and extensionless SPA route /sessions/abc return index.html with CSP & no-store
    for path in ["/", "/sessions/abc", "/embed"] {
        let resp = fx.client.get(fx.url(path)).send().await?;
        assert_eq!(resp.status(), StatusCode::OK, "path {path}");
        assert_eq!(
            resp.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            resp.headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_security_headers(resp.headers());
        let body = resp.text().await?;
        assert!(body.contains("zen-workbench-root"), "body for {path}: {body}");
    }

    // 2. Hashed asset returns immutable cache; missing asset with extension returns 404 (NOT index.html)
    let asset = fx.client.get(fx.url("/assets/app-abc123.js")).send().await?;
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(
        asset
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(
        asset
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=31536000, immutable")
    );
    assert_security_headers(asset.headers());
    assert!(asset.text().await?.contains("zen-workbench-asset"));

    let missing_asset = fx.client.get(fx.url("/assets/missing.js")).send().await?;
    assert_eq!(missing_asset.status(), StatusCode::NOT_FOUND);
    let missing_body = missing_asset.text().await?;
    assert!(!missing_body.contains("zen-workbench-root"));

    // 3. Unknown /api, /api/, /api/workbench/v1/*, and //api/* return JSON 404 (never SPA fallback); POST / returns 405
    for api_path in [
        "/api/workbench/v1/unknown",
        "/api",
        "/api/",
        "//api/workbench/v1/unknown",
    ] {
        let unknown_api = fx
            .client
            .get(fx.url(api_path))
            .header("Authorization", format!("Bearer {TOKEN}"))
            .send()
            .await?;
        assert_eq!(unknown_api.status(), StatusCode::NOT_FOUND, "path {api_path}");
        let unknown_json: Value = unknown_api.json().await?;
        assert_eq!(unknown_json["schema_version"], "zen.workbench.error/v1");
        assert_eq!(unknown_json["error"], "workbench.not_found");
    }

    let head_root = fx.client.head(fx.url("/")).send().await?;
    assert_eq!(head_root.status(), StatusCode::OK);
    assert_security_headers(head_root.headers());
    assert!(head_root.text().await?.is_empty());

    let post_root = fx.client.post(fx.url("/")).send().await?;
    assert_eq!(post_root.status(), StatusCode::METHOD_NOT_ALLOWED);

    // 4. Traversal, hidden file, ADS, bad Host, and query token are rejected
    for bad_path in ["/%2e%2e/secret", "/.hidden", "/index.html:ads", "/foo\\bar"] {
        let raw = send_raw_http(
            fx.addr,
            &format!("GET {bad_path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n", fx.addr),
        )
        .await?;
        let status_line = raw.lines().next().unwrap_or("");
        assert!(
            status_line.contains(" 400 ")
                || status_line.contains(" 403 ")
                || status_line.contains(" 404 "),
            "expected rejection for {bad_path}, got: {status_line}"
        );
        assert!(!raw.contains("outside-secret"));
        assert!(!raw.contains("secret-hidden"));
    }

    let bad_host = send_raw_http(
        fx.addr,
        "GET / HTTP/1.1\r\nHost: evil.example:1234\r\nConnection: close\r\n\r\n",
    )
    .await?;
    assert!(
        bad_host.lines().next().unwrap_or("").contains(" 403 "),
        "bad host response: {bad_host}"
    );

    let query_tok = fx.client.get(fx.url("/?token=abc")).send().await?;
    assert_eq!(query_tok.status(), StatusCode::BAD_REQUEST);

    // Non-loopback peer on static route is rejected with 403
    let mut non_loopback_req = AxumRequest::builder()
        .method("GET")
        .uri("/")
        .header("host", fx.addr.to_string())
        .body(axum::body::Body::empty())?;
    non_loopback_req
        .extensions_mut()
        .insert(ConnectInfo("192.168.1.50:44444".parse::<SocketAddr>()?));
    let non_loopback_resp = router(fx.state.clone()).oneshot(non_loopback_req).await?;
    assert_eq!(non_loopback_resp.status(), StatusCode::FORBIDDEN);

    // Optional symlink file inside static_dir (Unix or privileged Windows)
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            fx._dir.path().join("secret"),
            fx.static_root.join("leak.txt"),
        )?;
        let sym = fx.client.get(fx.url("/leak.txt")).send().await?;
        assert!(
            matches!(sym.status(), StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "symlink status: {}",
            sym.status()
        );
    }

    // 5. Same-origin mutating API check with allowed_origins = []
    let same_origin = format!("http://{}", fx.addr);
    let created = fx
        .client
        .post(fx.url("/api/workbench/v1/sessions"))
        .header("Origin", &same_origin)
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({ "title": "same-origin-test" }))
        .send()
        .await?;
    assert_eq!(created.status(), StatusCode::CREATED);
    assert!(
        created.headers().get("access-control-allow-origin").is_none(),
        "same-origin response must NOT emit Access-Control-Allow-Origin"
    );

    let evil_post = fx
        .client
        .post(fx.url("/api/workbench/v1/sessions"))
        .header("Origin", "http://evil.example")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .json(&json!({ "title": "evil" }))
        .send()
        .await?;
    assert_eq!(evil_post.status(), StatusCode::FORBIDDEN);
    let evil_json: Value = evil_post.json().await?;
    assert_eq!(evil_json["error"], "workbench.origin_denied");

    for preflight_origin in [same_origin.as_str(), "http://evil.example"] {
        let preflight = fx
            .client
            .request(Method::OPTIONS, fx.url("/api/workbench/v1/sessions"))
            .header("Origin", preflight_origin)
            .send()
            .await?;
        assert_eq!(
            preflight.status(),
            StatusCode::FORBIDDEN,
            "OPTIONS preflight for {preflight_origin} must be denied when not in allowed_origins"
        );
    }

    fx.shutdown().await;
    Ok(())
}
