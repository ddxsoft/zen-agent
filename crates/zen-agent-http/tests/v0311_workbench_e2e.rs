//! v0.31.1 end-to-end acceptance suite: stateless Bearer security boundary,
//! resumable SSE + server-owned approval continuation, skill stages, real
//! large-output artifacts, and read-only ops views over a real loopback TCP
//! listener with reqwest.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use reqwest::header::HeaderMap;
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use zen_agent_adapters::{
    FilesystemSkillCatalog, InMemoryProtectedSecretBackend, ProtectedProgramSecretResolver,
    SqliteRuntimeStateStore, StubChatModel,
};
use zen_agent_app::{RuntimeBuilder, SandboxRuntimeBootstrapConfig};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::ApprovalTtlPolicy;
use zen_agent_http::workbench::{router, WorkbenchConfig, WorkbenchState};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ALLOWED_ORIGIN: &str = "http://127.0.0.1:5173";
const SHELL_SECRET: &str = "sk-live-secret-value";
const ARTIFACT_MARKER: &str = "e2e-artifact-needle-marker";

struct Fixture {
    _dir: tempfile::TempDir,
    workspace: PathBuf,
    client: Client,
    addr: SocketAddr,
    state: WorkbenchState,
    server: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Fixture {
    async fn new(max_sse_connections: usize) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let workspace = dir.path().join("workspace");
        let profile_dir = workspace.join(".zen-agent");
        std::fs::create_dir_all(workspace.join("sub"))?;
        std::fs::create_dir_all(workspace.join("skills/skill.workbench"))?;
        std::fs::create_dir_all(profile_dir.join("skills"))?;
        std::fs::create_dir_all(profile_dir.join("runtime"))?;
        std::fs::write(
            workspace.join("skills/skill.workbench/SKILL.md"),
            "---\nname: skill.workbench\ndescription: Workbench E2E fixture skill.\nversion: 1.2.3\ncategory: test\nstages:\n  - review\n  - plan\nexclusive_group: workflow\n---\nSafe instructions.\n",
        )?;
        std::fs::write(
            profile_dir.join("programs.toml"),
            demo_program_toml(compiled_demo_program())?,
        )?;
        let runtime_doc = json!({
            "schema_version": "zen.workbench.runtime/v1",
            "pid": std::process::id(),
            "listen_address": "127.0.0.1:43123",
            "base_url": "http://127.0.0.1:43123/api/workbench/v1",
            "allowed_origins": [ALLOWED_ORIGIN],
            "bootstrap_token": TOKEN,
            "started_at": "2026-12-20T11:00:00Z"
        });
        let runtime_path = profile_dir.join("runtime/workbench.json");
        std::fs::write(&runtime_path, serde_json::to_vec_pretty(&runtime_doc)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&runtime_path, std::fs::Permissions::from_mode(0o600))?;
        }

        let db_path = dir.path().join("db/runtime.sqlite3");
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(&db_path, ttl).await?;
        let db_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
        let resolver = Arc::new(ProtectedProgramSecretResolver::new(
            InMemoryProtectedSecretBackend::default(),
        ));
        let catalog =
            FilesystemSkillCatalog::new(profile_dir.join("skills"), workspace.join("skills"));
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(db_url)
            .with_sqlite_runtime_state_store(store)
            .with_workspace_root(workspace.clone())
            .with_skill_discovery_tools_enabled(false)
            .with_skill_daily_use_ui_enabled(true)
            .with_skill_proposal_creation_enabled(true)
            .with_session_skill_prompt_inheritance_enabled(true)
            .with_program_secret_resolver(resolver)
            .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
                profile_dir: profile_dir.clone(),
                sandbox: SandboxProfileConfig::default_personal_native(),
                approval: ApprovalProfileConfig::default_personal_supervised(),
            })
            .build_with_chat_model_and_extension_catalog(StubChatModel, catalog)
            .await?;

        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let addr = listener.local_addr()?;
        let state = WorkbenchState::new(
            app,
            WorkbenchConfig {
                listen_address: addr,
                allowed_origins: vec![
                    ALLOWED_ORIGIN.to_owned(),
                    "http://localhost:5173".to_owned(),
                    "tauri://localhost".to_owned(),
                ],
                static_dir: None,
                max_sse_connections,
            },
            TOKEN,
        );
        let app_router = router(state.clone())
            .into_make_service_with_connect_info::<SocketAddr>();
        let shutdown = state.shutdown_token();
        let server = tokio::spawn(async move {
            axum::serve(listener, app_router)
                .with_graceful_shutdown(async move {
                    shutdown.cancelled().await;
                })
                .await
        });
        let client = Client::builder().no_proxy().build()?;
        Ok(Self {
            _dir: dir,
            workspace,
            client,
            addr,
            state,
            server,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    async fn stop(mut self) -> Result<()> {
        self.state.shutdown_and_drain().await;
        if tokio::time::timeout(Duration::from_secs(5), &mut self.server)
            .await
            .is_err()
        {
            self.server.abort();
        }
        Ok(())
    }
}

fn compiled_demo_program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let dir = Box::leak(Box::new(
            tempfile::tempdir().expect("demo program fixture build dir"),
        ));
        let source = dir.path().join("demo_program.rs");
        std::fs::write(
            &source,
            r#"use std::{thread, time::Duration};
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--slow") {
        thread::sleep(Duration::from_millis(500));
    }
    println!("program-fixed-output-ok");
}
"#,
        )
        .expect("write demo program source");
        let name = if cfg!(windows) {
            "demo_program.exe"
        } else {
            "demo_program"
        };
        let output = dir.path().join(name);
        let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
        let status = std::process::Command::new(rustc)
            .args(["--edition", "2021", "-O"])
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .status()
            .expect("invoke rustc for demo program fixture");
        assert!(status.success(), "rustc failed compiling demo program fixture");
        output
    })
}

fn demo_program_toml(executable: &Path) -> Result<String> {
    let bytes = std::fs::read(executable)?;
    let digest = format!("sha256:{:x}", Sha256::digest(bytes));
    let exe_literal = serde_json::to_string(&executable.to_string_lossy())?;
    Ok(format!(
        r#"[programs.demo_cli]
display_name = "Demo CLI"
executable = {exe_literal}
executable_sha256 = "{digest}"
cwd_relative = "."
allowed_origins = ["local_interactive"]
timeout_secs = 30
max_output_bytes = 65536
max_stdin_bytes = 65536
max_file_size_bytes = 33554432
prepend_args = []
denied_flags = ["--endpoint", "--actor", "--context", "--config-dir", "--token", "--allow-insecure", "--insecure", "--api-key", "--password"]
pass_env_allowlist = []
network = []
read_session_grant_allowed = true
supports_idempotency_key = false
async_allowed = false
offload_large_output = false
trusted_session_eligible = false

[programs.demo_cli.subcommands]
"status" = "read"
"apply" = "write"

[programs.demo_cli.contract]
envelope_mode = "raw"

[programs.demo_cli.exit_codes]
"0" = "succeeded"
"2" = "invalid"
"#
    ))
}

#[derive(Debug)]
struct ApiResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

async fn raw_request(
    fixture: &Fixture,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    origin: Option<&str>,
    body: Option<&Value>,
    extra_headers: &[(&str, &str)],
) -> Result<ApiResponse> {
    let mut builder = fixture.client.request(method, fixture.url(path));
    if let Some(token) = bearer {
        builder = builder.bearer_auth(token);
    }
    if let Some(origin) = origin {
        builder = builder.header("origin", origin);
    }
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
    }
    if let Some(body) = body {
        builder = builder.json(body);
    }
    let response = tokio::time::timeout(Duration::from_secs(20), builder.send())
        .await
        .context("http request timeout")??;
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = tokio::time::timeout(Duration::from_secs(20), response.bytes())
        .await
        .context("http response body timeout")??;
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    Ok(ApiResponse {
        status,
        headers,
        body,
    })
}

async fn authorized(
    fixture: &Fixture,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<ApiResponse> {
    raw_request(
        fixture,
        method,
        path,
        Some(TOKEN),
        Some(ALLOWED_ORIGIN),
        body,
        &[],
    )
    .await
}

fn assert_security_headers(headers: &HeaderMap) {
    assert_eq!(
        headers
            .get("cache-control")
            .and_then(|value| value.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|value| value.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers
            .get("x-frame-options")
            .and_then(|value| value.to_str().ok()),
        Some("DENY")
    );
    assert_ne!(
        headers
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some("*")
    );
    assert!(headers.get("access-control-allow-credentials").is_none());
}

async fn create_session(fixture: &Fixture) -> Result<String> {
    let response = authorized(
        fixture,
        Method::POST,
        "/api/workbench/v1/sessions",
        Some(&json!({"title": "v0311 e2e"})),
    )
    .await?;
    assert_eq!(response.status, StatusCode::CREATED, "{:?}", response.body);
    Ok(response.body["session_id"]
        .as_str()
        .context("session_id")?
        .to_owned())
}

async fn submit_turn(
    fixture: &Fixture,
    session_id: &str,
    prompt: &str,
) -> Result<(String, Value)> {
    let response = authorized(
        fixture,
        Method::POST,
        &format!("/api/workbench/v1/sessions/{session_id}/turns"),
        Some(&json!({"prompt": prompt})),
    )
    .await?;
    assert_eq!(
        response.status,
        StatusCode::ACCEPTED,
        "submit turn: {:?}",
        response.body
    );
    let turn_id = response.body["turn_id"]
        .as_str()
        .context("turn_id")?
        .to_owned();
    Ok((turn_id, response.body))
}

async fn session_detail(fixture: &Fixture, session_id: &str) -> Result<Value> {
    let response = authorized(
        fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}"),
        None,
    )
    .await?;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    Ok(response.body)
}

async fn wait_for_session_idle(fixture: &Fixture, session_id: &str) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let detail = session_detail(fixture, session_id).await?;
        let state = detail["latest_task_lifecycle_state"]
            .as_str()
            .unwrap_or("NONE");
        if !matches!(
            state,
            "QUEUED" | "PLANNED" | "EXECUTING" | "WAITING_TOOL" | "WAITING_APPROVAL"
                | "WAITING_INTERACTION"
        ) {
            return Ok(detail);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!(
                "session {session_id} stayed busy in state {state}: {detail}"
            ));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn pending_approvals(fixture: &Fixture, session_id: &str) -> Result<Vec<Value>> {
    let response = authorized(
        fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=pending"),
        None,
    )
    .await?;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    Ok(response.body["items"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

async fn wait_for_pending_approval(fixture: &Fixture, session_id: &str) -> Result<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let items = pending_approvals(fixture, session_id).await?;
        if let Some(card) = items.last() {
            return Ok(card.clone());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!("timed out waiting for pending approval"));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

async fn wait_for_no_pending_approval(fixture: &Fixture, session_id: &str) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if pending_approvals(fixture, session_id).await?.is_empty() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!("pending approval was not cleared"));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[derive(Debug, Clone)]
struct SseFrame {
    id: Option<u64>,
    event: Option<String>,
    data: Value,
}

struct SseClient {
    response: Response,
    buffer: Vec<u8>,
}

impl SseClient {
    fn new(response: Response) -> Self {
        Self {
            response,
            buffer: Vec::new(),
        }
    }

    async fn next_frame(&mut self) -> Result<Option<SseFrame>> {
        loop {
            if let Some(position) = self.buffer.windows(2).position(|window| window == b"\n\n") {
                let block = self.buffer[..position].to_vec();
                self.buffer.drain(..position + 2);
                if let Some(frame) = parse_sse_block(&block) {
                    return Ok(Some(frame));
                }
                continue;
            }
            let chunk = tokio::time::timeout(Duration::from_secs(20), self.response.chunk())
                .await
                .context("sse read timeout")??;
            match chunk {
                Some(bytes) => self.buffer.extend_from_slice(&bytes),
                None => return Ok(None),
            }
        }
    }
}

fn parse_sse_block(block: &[u8]) -> Option<SseFrame> {
    let text = std::str::from_utf8(block).ok()?;
    let mut id = None;
    let mut event = None;
    let mut data = String::new();
    for line in text.lines() {
        if line.starts_with(':') || line.is_empty() {
            continue;
        }
        if let Some(value) = line.strip_prefix("id:") {
            id = value.trim().parse::<u64>().ok();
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

async fn sse_get(
    fixture: &Fixture,
    path: &str,
    last_event_id: Option<&str>,
) -> Result<Response> {
    let mut builder = fixture
        .client
        .get(fixture.url(path))
        .bearer_auth(TOKEN)
        .header("origin", ALLOWED_ORIGIN);
    if let Some(last_event_id) = last_event_id {
        builder = builder.header("last-event-id", last_event_id);
    }
    let response = tokio::time::timeout(Duration::from_secs(10), builder.send())
        .await
        .context("sse connect timeout")??;
    Ok(response)
}

async fn read_events_after_until(
    fixture: &Fixture,
    session_id: &str,
    after: u64,
    target: u64,
) -> Result<Vec<SseFrame>> {
    if target <= after {
        return Ok(Vec::new());
    }
    let response = sse_get(
        fixture,
        &format!(
            "/api/workbench/v1/sessions/{session_id}/events?replay_limit=512"
        ),
        Some(&after.to_string()),
    )
    .await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_security_headers(response.headers());
    let mut sse = SseClient::new(response);
    let mut frames = Vec::new();
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(20), sse.next_frame())
            .await
            .context("sse frame timeout")??
            .context("sse closed before target sequence")?;
        let Some(id) = frame.id else {
            continue;
        };
        frames.push(frame);
        if id >= target {
            break;
        }
    }
    Ok(frames)
}

async fn replay_all_events(fixture: &Fixture, session_id: &str) -> Result<Vec<SseFrame>> {
    let detail = session_detail(fixture, session_id).await?;
    let target = detail["runtime_event_count"].as_u64().unwrap_or(0);
    if target == 0 {
        return Ok(Vec::new());
    }
    read_events_after_until(fixture, session_id, 0, target).await
}

async fn wait_for_events(
    fixture: &Fixture,
    session_id: &str,
    mut predicate: impl FnMut(&[SseFrame]) -> bool,
) -> Result<Vec<SseFrame>> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let frames = replay_all_events(fixture, session_id).await?;
        if predicate(&frames) {
            return Ok(frames);
        }
        if tokio::time::Instant::now() >= deadline {
            let kinds: Vec<String> = frames
                .iter()
                .filter_map(|frame| {
                    Some(format!(
                        "{}:{}",
                        frame.id.unwrap_or(0),
                        frame.event.clone().unwrap_or_default()
                    ))
                })
                .collect();
            return Err(anyhow!(
                "timed out waiting for session events; observed {:?}",
                kinds
            ));
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

fn shell_tool_completions<'a>(frames: &'a [SseFrame], tool_name: &str) -> Vec<&'a SseFrame> {
    frames
        .iter()
        .filter(|frame| {
            frame.event.as_deref() == Some("ToolCallCompleted")
                && frame.data["payload"]["tool_name"] == tool_name
        })
        .collect()
}

async fn send_raw_approval_and_disconnect(
    fixture: &Fixture,
    approval_id: &str,
    body: &Value,
) -> Result<()> {
    let body_text = body.to_string();
    let path = format!("/api/workbench/v1/approvals/{approval_id}/respond");
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: {ALLOWED_ORIGIN}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        fixture.addr,
        body_text.len(),
        body_text
    );
    let mut stream = TcpStream::connect(fixture.addr).await?;
    stream.write_all(request.as_bytes()).await?;
    stream.flush().await?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(stream);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_stateless_bearer_security_boundary() -> Result<()> {
    let fixture = Fixture::new(1).await?;

    let missing = raw_request(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities",
        None,
        Some(ALLOWED_ORIGIN),
        None,
        &[],
    )
    .await?;
    assert_eq!(missing.status, StatusCode::UNAUTHORIZED);
    assert_eq!(missing.body["error"], "workbench.unauthenticated");
    assert_security_headers(&missing.headers);
    assert_eq!(
        missing
            .headers
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_ORIGIN)
    );

    let wrong = raw_request(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities",
        Some("wrong-token"),
        Some(ALLOWED_ORIGIN),
        None,
        &[],
    )
    .await?;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.body["error"], "workbench.unauthenticated");
    assert_security_headers(&wrong.headers);

    let query_token = raw_request(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities?token=abc",
        Some(TOKEN),
        Some(ALLOWED_ORIGIN),
        None,
        &[],
    )
    .await?;
    assert_eq!(query_token.status, StatusCode::BAD_REQUEST);
    assert_eq!(query_token.body["error"], "workbench.query_token_forbidden");
    assert_security_headers(&query_token.headers);

    let forged_host = format!("evil.example:{}", fixture.addr.port());
    let host_denied = raw_request(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities",
        Some(TOKEN),
        Some(ALLOWED_ORIGIN),
        None,
        &[("host", forged_host.as_str())],
    )
    .await?;
    assert_eq!(host_denied.status, StatusCode::FORBIDDEN);
    assert_eq!(host_denied.body["error"], "workbench.host_denied");
    assert_security_headers(&host_denied.headers);

    let origin_denied = raw_request(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities",
        Some(TOKEN),
        Some("https://evil.example"),
        None,
        &[],
    )
    .await?;
    assert_eq!(origin_denied.status, StatusCode::FORBIDDEN);
    assert_eq!(origin_denied.body["error"], "workbench.origin_denied");
    assert_security_headers(&origin_denied.headers);
    assert!(origin_denied.headers.get("access-control-allow-origin").is_none());

    let preflight = raw_request(
        &fixture,
        Method::OPTIONS,
        "/api/workbench/v1/capabilities",
        None,
        Some(ALLOWED_ORIGIN),
        None,
        &[
            ("access-control-request-method", "GET"),
            ("access-control-request-headers", "Authorization"),
        ],
    )
    .await?;
    assert_eq!(preflight.status, StatusCode::NO_CONTENT);
    assert_security_headers(&preflight.headers);
    assert_eq!(
        preflight
            .headers
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_ORIGIN)
    );
    let vary = preflight
        .headers
        .get("vary")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    assert!(vary.to_ascii_lowercase().contains("origin"), "{vary}");
    let allowed_methods = preflight
        .headers
        .get("access-control-allow-methods")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    for method in ["GET", "POST", "PUT", "DELETE", "OPTIONS"] {
        assert!(allowed_methods.contains(method), "{allowed_methods}");
    }
    let allowed_headers = preflight
        .headers
        .get("access-control-allow-headers")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    for header in ["Authorization", "Content-Type", "Last-Event-ID"] {
        assert!(allowed_headers.contains(header), "{allowed_headers}");
    }

    let allowed = authorized(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities",
        None,
    )
    .await?;
    assert_eq!(allowed.status, StatusCode::OK, "{:?}", allowed.body);
    assert_security_headers(&allowed.headers);
    assert_eq!(
        allowed
            .headers
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_ORIGIN)
    );
    assert_eq!(allowed.body["schema_version"], "zen.workbench/v1");

    let session_id = create_session(&fixture).await?;
    let events_path = format!("/api/workbench/v1/sessions/{session_id}/events");
    let first_stream = sse_get(&fixture, &events_path, None).await?;
    assert_eq!(first_stream.status(), StatusCode::OK);
    assert_security_headers(first_stream.headers());
    assert!(first_stream.headers()["content-type"]
        .to_str()?
        .starts_with("text/event-stream"));
    let second_stream = sse_get(&fixture, &events_path, None).await?;
    assert_eq!(second_stream.status(), StatusCode::TOO_MANY_REQUESTS);
    let second_headers = second_stream.headers().clone();
    assert_security_headers(&second_headers);
    let second_body: Value = serde_json::from_slice(&second_stream.bytes().await?)?;
    assert_eq!(second_body["error"], "workbench.sse_capacity_exceeded");
    drop(first_stream);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let retry = sse_get(&fixture, &events_path, None).await?;
        if retry.status() == StatusCode::OK {
            drop(retry);
            break;
        }
        assert_eq!(retry.status(), StatusCode::TOO_MANY_REQUESTS);
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow!("sse permit was not released after disconnect"));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    fixture.stop().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_session_turn_sse_resume_and_approvals_roundtrip() -> Result<()> {
    let fixture = Fixture::new(16).await?;
    let session_id = create_session(&fixture).await?;

    let initial_stream = sse_get(
        &fixture,
        &format!("/api/workbench/v1/sessions/{session_id}/events"),
        None,
    )
    .await?;
    assert_eq!(initial_stream.status(), StatusCode::OK);
    assert_security_headers(initial_stream.headers());
    assert!(initial_stream.headers()["content-type"]
        .to_str()?
        .starts_with("text/event-stream"));
    let mut sse = SseClient::new(initial_stream);

    let read_prompt = format!(
        "tool:native.shell.run {}",
        json!({"command": "pwd", "cwd_relative": "sub"})
    );
    let (turn_id, accepted) = submit_turn(&fixture, &session_id, &read_prompt).await?;
    assert_eq!(
        accepted["events_url"],
        format!("/api/workbench/v1/sessions/{session_id}/events")
    );

    let mut approval_payload = None;
    let mut last_sequence = 0u64;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while tokio::time::Instant::now() < deadline {
        let frame = tokio::time::timeout(Duration::from_secs(15), sse.next_frame())
            .await
            .context("sse approval frame timeout")??
            .context("sse closed before ApprovalRequired")?;
        let Some(id) = frame.id else {
            continue;
        };
        assert!(id > last_sequence, "SSE ids must strictly increase");
        last_sequence = id;
        if frame.event.as_deref() == Some("ApprovalRequired") {
            approval_payload = Some(frame.data["payload"].clone());
            break;
        }
    }
    let approval_payload = approval_payload.context("ApprovalRequired SSE event")?;
    let approval_id = approval_payload["approval_request_id"]
        .as_str()
        .context("approval_request_id")?
        .to_owned();
    drop(sse);

    let card = wait_for_pending_approval(&fixture, &session_id).await?;
    assert_eq!(card["approval_request_id"], approval_id.as_str());
    assert_eq!(card["session_id"], session_id.as_str());
    assert_eq!(card["turn_id"], turn_id.as_str());
    assert_eq!(card["cwd_relative"], "sub");
    assert_eq!(card["classification"], "read");
    assert_eq!(card["execpolicy_family"], "fs_inspect");
    assert!(card["execpolicy_digest"]
        .as_str()
        .is_some_and(|digest| digest.starts_with("sha256:")));
    let scopes = card["allowed_scopes"].as_array().context("allowed_scopes")?;
    assert!(scopes.iter().any(|scope| scope == "once"));
    assert!(scopes.iter().any(|scope| scope == "session"));
    assert!(!card.to_string().contains(TOKEN));

    let updated_at = card["updated_at"].as_str().context("updated_at")?;
    let approved = authorized(
        &fixture,
        Method::POST,
        &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
        Some(&json!({
            "decision": "approve",
            "approval_scope": "session",
            "expected_updated_at": updated_at,
            "note": "v0311 e2e approve"
        })),
    )
    .await?;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    assert_eq!(approved.body["approval_state"], "APPROVED");
    assert_eq!(approved.body["effective_scope"], "session");
    assert_eq!(approved.body["session_id"], session_id.as_str());
    assert_eq!(approved.body["turn_id"], turn_id.as_str());

    let detail = wait_for_session_idle(&fixture, &session_id).await?;
    let total_sequence = detail["runtime_event_count"]
        .as_u64()
        .context("runtime_event_count")?;
    assert!(total_sequence > last_sequence);
    let transcript = authorized(
        &fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/transcript?limit=200"),
        None,
    )
    .await?;
    assert_eq!(transcript.status, StatusCode::OK, "{:?}", transcript.body);
    assert!(transcript.body["runtime_event_count"]
        .as_u64()
        .is_some_and(|count| count >= total_sequence));

    let resumed = read_events_after_until(&fixture, &session_id, last_sequence, total_sequence)
        .await?;
    let resumed_ids: Vec<u64> = resumed.iter().filter_map(|frame| frame.id).collect();
    let expected: Vec<u64> = ((last_sequence + 1)..=total_sequence).collect();
    assert_eq!(
        resumed_ids, expected,
        "SSE resume must replay without gaps or duplicates"
    );
    let shell_events = shell_tool_completions(&resumed, "native.shell.run");
    assert_eq!(shell_events.len(), 1, "{resumed:?}");
    let output_json: Value = serde_json::from_str(
        shell_events[0].data["payload"]["output_json"]
            .as_str()
            .context("output_json")?,
    )?;
    assert_eq!(
        output_json["content_trust"],
        "untrusted_external_tool_output"
    );
    assert_eq!(output_json["cwd_relative"], "sub");

    // Same-family read reuses the session grant without a second prompt.
    wait_for_no_pending_approval(&fixture, &session_id).await?;
    let (_, _) = submit_turn(&fixture, &session_id, &read_prompt).await?;
    let events = wait_for_events(&fixture, &session_id, |frames| {
        shell_tool_completions(frames, "native.shell.run").len() >= 2
    })
    .await?;
    let approval_required_count = events
        .iter()
        .filter(|frame| frame.event.as_deref() == Some("ApprovalRequired"))
        .count();
    assert_eq!(
        approval_required_count, 1,
        "session-scoped read reuse must not prompt again"
    );
    let all_approvals = authorized(
        &fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=all"),
        None,
    )
    .await?;
    assert_eq!(all_approvals.status, StatusCode::OK, "{:?}", all_approvals.body);
    assert_eq!(
        all_approvals.body["items"].as_array().map(Vec::len),
        Some(1)
    );
    wait_for_session_idle(&fixture, &session_id).await?;

    // Opaque write stays Once-only even when the client asks for session scope.
    let write_prompt = format!(
        "tool:native.shell.run {}",
        json!({"command": "git commit -m e2e-write", "cwd_relative": "sub"})
    );
    let (write_turn_id, _) = submit_turn(&fixture, &session_id, &write_prompt).await?;
    let write_card = wait_for_pending_approval(&fixture, &session_id).await?;
    assert_eq!(write_card["turn_id"], write_turn_id.as_str());
    assert_ne!(write_card["classification"], "read", "{write_card}");
    assert!(write_card["execpolicy_family"].is_null(), "{write_card}");
    assert!(write_card["execpolicy_digest"].is_null(), "{write_card}");
    let write_scopes = write_card["allowed_scopes"]
        .as_array()
        .context("allowed_scopes")?;
    assert!(write_scopes.iter().any(|scope| scope == "once"));
    assert!(
        !write_scopes.iter().any(|scope| scope == "session"),
        "opaque write must not offer a reusable session scope: {write_card}"
    );
    let write_updated_at = write_card["updated_at"].as_str().context("updated_at")?;
    let write_approval = authorized(
        &fixture,
        Method::POST,
        &format!(
            "/api/workbench/v1/approvals/{}/respond",
            write_card["approval_request_id"].as_str().unwrap_or_default()
        ),
        Some(&json!({
            "decision": "approve",
            "approval_scope": "session",
            "expected_updated_at": write_updated_at,
            "note": "attempt reusable write scope"
        })),
    )
    .await?;
    match write_approval.status {
        StatusCode::OK => {
            assert_eq!(write_approval.body["effective_scope"], "once");
        }
        StatusCode::FORBIDDEN => {
            assert_eq!(write_approval.body["error"], "workbench.forbidden");
            let denied = authorized(
                &fixture,
                Method::POST,
                &format!(
                    "/api/workbench/v1/approvals/{}/respond",
                    write_card["approval_request_id"].as_str().unwrap_or_default()
                ),
                Some(&json!({"decision": "deny", "note": "e2e cleanup deny"})),
            )
            .await?;
            assert_eq!(denied.status, StatusCode::OK, "{:?}", denied.body);
        }
        other => panic!("unexpected opaque write approval status {other}: {:?}", write_approval.body),
    }
    wait_for_session_idle(&fixture, &session_id).await?;
    wait_for_no_pending_approval(&fixture, &session_id).await?;

    // FixedProgram approval responded over a connection dropped mid-request:
    // the server-owned continuation still completes and persists its events.
    let program_prompt = format!(
        "tool:native.program.run {}",
        json!({"program_id": "demo_cli", "argv": ["status", "--slow"]})
    );
    let (program_turn_id, _) = submit_turn(&fixture, &session_id, &program_prompt).await?;
    let program_card = wait_for_pending_approval(&fixture, &session_id).await?;
    assert_eq!(program_card["turn_id"], program_turn_id.as_str());
    assert!(program_card["requested_action"]
        .as_str()
        .is_some_and(|action| action.contains("native.program.run")));
    let program_approval_id = program_card["approval_request_id"]
        .as_str()
        .context("approval_request_id")?
        .to_owned();
    let program_updated_at = program_card["updated_at"].as_str().context("updated_at")?;
    send_raw_approval_and_disconnect(
        &fixture,
        &program_approval_id,
        &json!({
            "decision": "approve",
            "approval_scope": "once",
            "expected_updated_at": program_updated_at,
            "note": "disconnect approval"
        }),
    )
    .await?;
    let events = wait_for_events(&fixture, &session_id, |frames| {
        frames.iter().any(|frame| {
            frame.event.as_deref() == Some("ToolCallCompleted")
                && frame.data["payload"]["tool_name"] == "native.program.run"
                && frame.data["payload"]["output_json"]
                    .as_str()
                    .is_some_and(|output| output.contains("program-fixed-output-ok"))
        })
    })
    .await?;
    let program_events = shell_tool_completions(&events, "native.program.run");
    assert!(!program_events.is_empty());
    let transcript = authorized(
        &fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/transcript?limit=200"),
        None,
    )
    .await?;
    assert_eq!(transcript.status, StatusCode::OK, "{:?}", transcript.body);
    assert!(transcript.body["items"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| {
            item["role"] == "user"
                && item["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("native.program.run"))
        })));
    let runs = authorized(
        &fixture,
        Method::GET,
        &format!(
            "/api/workbench/v1/programs/runs?session_id={session_id}&program_id=demo_cli&limit=10"
        ),
        None,
    )
    .await?;
    assert_eq!(runs.status, StatusCode::OK, "{:?}", runs.body);
    let run_items = runs.body["items"].as_array().context("program run items")?;
    assert!(!run_items.is_empty(), "program run ledger must be populated: {:?}", runs.body);
    let run = &run_items[0];
    assert_eq!(run["program_id"], "demo_cli");
    assert_eq!(run["session_id"], session_id.as_str());
    let rendered_runs = runs.body.to_string();
    assert!(!rendered_runs.contains("argv_json"));
    assert!(!rendered_runs.contains("link_json"));
    assert!(!rendered_runs.contains("demo_program"));
    assert!(!rendered_runs.contains("programs.toml"));
    assert!(!rendered_runs.contains(TOKEN));
    wait_for_session_idle(&fixture, &session_id).await?;

    fixture.stop().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_skills_stage_output_artifacts_and_ops_views() -> Result<()> {
    let fixture = Fixture::new(16).await?;
    let session_id = create_session(&fixture).await?;

    // --- Skills stage set/clear with CAS revision protection. ----------------
    let stage_path = format!("/api/workbench/v1/sessions/{session_id}/skills/stage");
    let set = authorized(
        &fixture,
        Method::PUT,
        &stage_path,
        Some(&json!({"stage": "review", "expected_revision": 0})),
    )
    .await?;
    assert_eq!(set.status, StatusCode::OK, "{:?}", set.body);
    assert_eq!(set.body["state"]["active_stage"], "review");
    assert_eq!(set.body["state"]["revision"], 1);
    let cleared = authorized(
        &fixture,
        Method::PUT,
        &stage_path,
        Some(&json!({"stage": null, "expected_revision": 1})),
    )
    .await?;
    assert_eq!(cleared.status, StatusCode::OK, "{:?}", cleared.body);
    assert!(cleared.body["state"]["active_stage"].is_null());
    assert_eq!(cleared.body["state"]["revision"], 2);
    let conflict = authorized(
        &fixture,
        Method::PUT,
        &stage_path,
        Some(&json!({"stage": "plan", "expected_revision": 0})),
    )
    .await?;
    assert_eq!(conflict.status, StatusCode::CONFLICT, "{:?}", conflict.body);
    assert_eq!(conflict.body["error"], "workbench.conflict");

    // --- Real large shell output offloads, redacts, and pages over HTTP. -----
    let mut payload = format!("{ARTIFACT_MARKER} secret={SHELL_SECRET}\n");
    let mut line_number = 0usize;
    while payload.len() < 512_000 {
        payload.push_str(&format!(
            "bulk-line-{line_number:05}: {}\n",
            "abcdefgh".repeat(16)
        ));
        line_number += 1;
    }
    payload.push_str("tail-marker-line\n");
    std::fs::write(fixture.workspace.join("payload.txt"), &payload)?;
    let command = if cfg!(windows) {
        "type payload.txt"
    } else {
        "cat payload.txt"
    };
    let prompt = format!(
        "tool:native.shell.run {}",
        json!({"command": command, "cwd_relative": "."})
    );
    let _ = submit_turn(&fixture, &session_id, &prompt).await?;
    let card = wait_for_pending_approval(&fixture, &session_id).await?;
    let updated_at = card["updated_at"].as_str().context("updated_at")?;
    let approved = authorized(
        &fixture,
        Method::POST,
        &format!(
            "/api/workbench/v1/approvals/{}/respond",
            card["approval_request_id"].as_str().unwrap_or_default()
        ),
        Some(&json!({
            "decision": "approve",
            "approval_scope": "once",
            "expected_updated_at": updated_at,
            "note": "approve large output"
        })),
    )
    .await?;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);
    wait_for_session_idle(&fixture, &session_id).await?;
    let events = wait_for_events(&fixture, &session_id, |frames| {
        !shell_tool_completions(frames, "native.shell.run").is_empty()
    })
    .await?;
    let shell_events = shell_tool_completions(&events, "native.shell.run");
    let output_json_text = shell_events
        .last()
        .context("shell tool completion event")?
        .data["payload"]["output_json"]
        .as_str()
        .context("output_json")?;
    assert!(!output_json_text.contains(SHELL_SECRET));
    let output_json: Value = serde_json::from_str(output_json_text)?;
    assert_eq!(
        output_json["content_trust"],
        "untrusted_external_tool_output"
    );
    let artifacts = output_json
        .get("output_artifacts")
        .filter(|value| value.is_object())
        .context("large output must offload output_artifacts")?;
    let artifact_id = artifacts["artifact_id"]
        .as_str()
        .context("artifact_id")?
        .to_owned();
    assert!(artifact_id.starts_with("shell_"), "{artifact_id}");
    let stdout_bytes = artifacts["stdout_bytes"]
        .as_u64()
        .context("stdout_bytes")?;
    assert!(stdout_bytes > 32 * 1024);

    let artifact_base = format!(
        "/api/workbench/v1/sessions/{session_id}/output-artifacts/{artifact_id}"
    );
    let mut offset = 0u64;
    let mut reassembled = String::new();
    let mut pages = 0usize;
    loop {
        let page = authorized(
            &fixture,
            Method::GET,
            &format!("{artifact_base}?stream=stdout&offset_bytes={offset}&limit_bytes=4096"),
            None,
        )
        .await?;
        assert_eq!(page.status, StatusCode::OK, "{:?}", page.body);
        assert_eq!(page.body["schema_version"], "zen.workbench/v1");
        assert_eq!(page.body["artifact_id"], artifact_id.as_str());
        assert_eq!(page.body["stream"], "stdout");
        assert_eq!(page.body["content_trust"], "untrusted_external_tool_output");
        assert_eq!(page.body["offset_bytes"], offset);
        let content = page.body["content"].as_str().context("content")?;
        assert!(!content.contains(SHELL_SECRET));
        reassembled.push_str(content);
        pages += 1;
        assert!(pages < 256, "pagination did not converge");
        let next = page.body["next_offset_bytes"]
            .as_u64()
            .context("next_offset_bytes")?;
        let eof = page.body["eof"].as_bool().context("eof")?;
        if eof {
            assert_eq!(page.body["truncated"], false);
            assert_eq!(page.body["total_bytes"], stdout_bytes);
            assert_eq!(next, stdout_bytes);
            break;
        }
        assert!(next > offset, "paging cursor must advance: {offset} -> {next}");
        assert_eq!(page.body["truncated"], true);
        offset = next;
    }
    assert!(pages >= 2, "large output must require multiple pages");
    assert!(reassembled.contains(ARTIFACT_MARKER));
    assert!(reassembled.contains("[REDACTED]"));
    assert!(reassembled.contains("tail-marker-line"));
    assert!(!reassembled.contains(SHELL_SECRET));

    let grep = authorized(
        &fixture,
        Method::GET,
        &format!(
            "{artifact_base}?stream=stdout&grep_pattern={ARTIFACT_MARKER}&limit_bytes=32768"
        ),
        None,
    )
    .await?;
    assert_eq!(grep.status, StatusCode::OK, "{:?}", grep.body);
    assert_eq!(grep.body["content_trust"], "untrusted_external_tool_output");
    let grep_content = grep.body["content"].as_str().context("grep content")?;
    assert!(grep_content.contains(ARTIFACT_MARKER), "{grep_content}");
    assert!(grep_content.contains("[REDACTED]"), "{grep_content}");
    assert!(!grep_content.contains(SHELL_SECRET));

    let other_session = create_session(&fixture).await?;
    let cross = authorized(
        &fixture,
        Method::GET,
        &format!(
            "/api/workbench/v1/sessions/{other_session}/output-artifacts/{artifact_id}?stream=stdout"
        ),
        None,
    )
    .await?;
    assert_eq!(cross.status, StatusCode::NOT_FOUND, "{:?}", cross.body);
    assert_eq!(cross.body["error"], "workbench.not_found");
    let rendered_cross = cross.body.to_string();
    assert!(!rendered_cross.contains(SHELL_SECRET));
    assert!(!rendered_cross.contains(ARTIFACT_MARKER));

    // --- Ops metrics and execpolicy read views. ------------------------------
    let metrics = authorized(
        &fixture,
        Method::GET,
        "/api/workbench/v1/ops/metrics",
        None,
    )
    .await?;
    assert_eq!(metrics.status, StatusCode::OK, "{:?}", metrics.body);
    assert_eq!(metrics.body["schema_version"], "zen.ops.metrics/v1");
    assert!(metrics.body["generated_at"].is_string());
    assert!(metrics.body["filter"].is_object());
    assert!(metrics.body["llm_usage"].is_object());
    assert!(metrics.body["human_interaction"].is_object());
    assert!(metrics.body["autonomy"].is_object());
    assert!(metrics.body["managed_programs"].is_object());
    let filtered_metrics = authorized(
        &fixture,
        Method::GET,
        &format!("/api/workbench/v1/ops/metrics?session_id={session_id}"),
        None,
    )
    .await?;
    assert_eq!(
        filtered_metrics.status,
        StatusCode::OK,
        "{:?}",
        filtered_metrics.body
    );
    assert_eq!(filtered_metrics.body["filter"]["session_id"], session_id.as_str());
    let invalid_metrics = authorized(
        &fixture,
        Method::GET,
        "/api/workbench/v1/ops/metrics?since=2026-12-20T00:00:00Z&until=2026-12-19T00:00:00Z",
        None,
    )
    .await?;
    assert_eq!(
        invalid_metrics.status,
        StatusCode::BAD_REQUEST,
        "{:?}",
        invalid_metrics.body
    );

    let policy = authorized(
        &fixture,
        Method::GET,
        "/api/workbench/v1/ops/execpolicy",
        None,
    )
    .await?;
    assert_eq!(policy.status, StatusCode::OK, "{:?}", policy.body);
    assert_eq!(policy.body["schema_version"], "zen.workbench/v1");
    assert_eq!(policy.body["enabled"], true);
    assert_eq!(policy.body["argument_matching"], "exact");
    assert!(policy.body["execpolicy_digest"]
        .as_str()
        .is_some_and(|digest| digest.starts_with("sha256:")));
    assert!(policy.body["families"]
        .as_array()
        .is_some_and(|families| families
            .iter()
            .any(|family| family["family"] == "git_read")));
    assert_eq!(policy.body["diagnostics"], json!([]));

    // --- `native.fs.read` and execpolicy cannot read runtime/workbench.json. --
    let fs_prompt = format!(
        "tool:native.fs.read {}",
        json!({"path": ".zen-agent/runtime/workbench.json"})
    );
    let _ = submit_turn(&fixture, &session_id, &fs_prompt).await?;
    let fs_events = wait_for_events(&fixture, &session_id, |frames| {
        !shell_tool_completions(frames, "native.fs.read").is_empty()
    })
    .await?;
    let fs_completion = shell_tool_completions(&fs_events, "native.fs.read")
        .last()
        .cloned()
        .context("native.fs.read completion")?;
    let fs_output = fs_completion.data["payload"]["output_json"]
        .as_str()
        .context("fs output_json")?;
    assert!(
        fs_output.contains("readiness.path.sensitive_path"),
        "native.fs.read must reject runtime/workbench.json: {fs_output}"
    );
    assert!(!fs_output.contains(TOKEN), "fs.read leaked bootstrap token");
    assert!(!fs_output.contains("bootstrap_token"));
    wait_for_session_idle(&fixture, &session_id).await?;

    let shell_prompt = format!(
        "tool:native.shell.run {}",
        json!({
            "command": "pwd",
            "cwd_relative": ".zen-agent/runtime"
        })
    );
    let _ = submit_turn(&fixture, &session_id, &shell_prompt).await?;
    let secret_card = wait_for_pending_approval(&fixture, &session_id).await?;
    assert_eq!(secret_card["cwd_relative"], ".zen-agent/runtime");
    assert_ne!(
        secret_card["classification"], "read",
        "sensitive runtime cwd must not stay read-only: {secret_card}"
    );
    assert!(secret_card["execpolicy_family"].is_null(), "{secret_card}");
    assert!(secret_card["execpolicy_digest"].is_null(), "{secret_card}");
    let secret_scopes = secret_card["allowed_scopes"]
        .as_array()
        .context("allowed_scopes")?;
    assert!(secret_scopes.iter().any(|scope| scope == "once"));
    assert!(!secret_scopes.iter().any(|scope| scope == "session"));
    assert!(!secret_card.to_string().contains(TOKEN));
    let deny_updated_at = secret_card["updated_at"].as_str().context("updated_at")?;
    let denied = authorized(
        &fixture,
        Method::POST,
        &format!(
            "/api/workbench/v1/approvals/{}/respond",
            secret_card["approval_request_id"].as_str().unwrap_or_default()
        ),
        Some(&json!({
            "decision": "deny",
            "expected_updated_at": deny_updated_at,
            "note": "runtime file is protected"
        })),
    )
    .await?;
    assert_eq!(denied.status, StatusCode::OK, "{:?}", denied.body);
    assert_eq!(denied.body["approval_state"], "DENIED");
    assert!(!denied.body.to_string().contains(TOKEN));
    wait_for_session_idle(&fixture, &session_id).await?;

    // Reading .zen-agent/runtime/workbench.json via execpolicy command argument from cwd "."
    // must never be classified as ShellReadOnly or allowed session scope.
    let arg_shell_prompt = format!(
        "tool:native.shell.run {}",
        json!({
            "command": "git log -- .zen-agent/runtime/workbench.json",
            "cwd_relative": "."
        })
    );
    let _ = submit_turn(&fixture, &session_id, &arg_shell_prompt).await?;
    let arg_secret_card = wait_for_pending_approval(&fixture, &session_id).await?;
    assert_ne!(
        arg_secret_card["classification"], "read",
        "command targeting runtime/workbench.json must not be ShellReadOnly: {arg_secret_card}"
    );
    assert!(
        arg_secret_card["execpolicy_family"].is_null(),
        "{arg_secret_card}"
    );
    let deny_arg = authorized(
        &fixture,
        Method::POST,
        &format!(
            "/api/workbench/v1/approvals/{}/respond",
            arg_secret_card["approval_request_id"]
                .as_str()
                .unwrap_or_default()
        ),
        Some(&json!({
            "decision": "deny",
            "note": "runtime file argument is protected"
        })),
    )
    .await?;
    assert_eq!(deny_arg.status, StatusCode::OK, "{:?}", deny_arg.body);
    wait_for_session_idle(&fixture, &session_id).await?;

    // Verify /api/workbench/v1/programs is reachable and redacted in E2E.
    let programs = authorized(&fixture, Method::GET, "/api/workbench/v1/programs", None).await?;
    assert_eq!(programs.status, StatusCode::OK, "{:?}", programs.body);
    assert_eq!(programs.body["schema_version"], "zen.workbench/v1");
    assert!(programs.body["programs"].is_array());
    assert!(!programs.body.to_string().contains(TOKEN));

    fixture.stop().await?;
    Ok(())
}

// --- v0.31.2 workbench shell async SSE + shell-runs + cancel --------------

struct WorkbenchBackgroundShell {
    handle_id: String,
    _progress: SseFrame,
    _completion: SseFrame,
}

async fn sse_frames_until(
    sse: &mut SseClient,
    timeout: Duration,
    mut done: impl FnMut(&[SseFrame]) -> bool,
) -> Result<Vec<SseFrame>> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut frames = Vec::new();
    loop {
        if done(&frames) {
            return Ok(frames);
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            let kinds: Vec<String> = frames
                .iter()
                .map(|frame| format!("{}:{}", frame.id.unwrap_or(0), frame.event.clone().unwrap_or_default()))
                .collect();
            return Err(anyhow!(
                "timed out waiting for SSE frames; observed {kinds:?}"
            ));
        }
        let frame = tokio::time::timeout(remaining, sse.next_frame())
            .await
            .context("sse frame timeout")??
            .context("sse closed before expected frame")?;
        if frame.id.is_some() {
            frames.push(frame);
        }
    }
}

async fn start_workbench_background_shell(
    fixture: &Fixture,
    session_id: &str,
    sse: &mut SseClient,
    command: &str,
    progress_marker: &str,
) -> Result<WorkbenchBackgroundShell> {
    let prompt = format!(
        "tool:native.shell.run {}",
        json!({ "command": command, "wait_secs": 0 })
    );
    let _ = submit_turn(fixture, session_id, &prompt).await?;
    let card = wait_for_pending_approval(fixture, session_id).await?;
    let updated_at = card["updated_at"].as_str().context("updated_at")?.to_owned();
    let approved = authorized(
        fixture,
        Method::POST,
        &format!(
            "/api/workbench/v1/approvals/{}/respond",
            card["approval_request_id"].as_str().unwrap_or_default()
        ),
        Some(&json!({
            "decision": "approve",
            "approval_scope": "once",
            "expected_updated_at": updated_at,
            "note": "v0312 workbench background shell approve"
        })),
    )
    .await?;
    assert_eq!(approved.status, StatusCode::OK, "{:?}", approved.body);

    let frames = sse_frames_until(sse, Duration::from_secs(20), |frames| {
        frames.iter().any(|frame| {
            frame.event.as_deref() == Some("shell.run.progress")
                && frame.data["payload"]["line"]
                    .as_str()
                    .is_some_and(|line| line.contains(progress_marker))
        }) && frames.iter().any(|frame| {
            frame.event.as_deref() == Some("ToolCallCompleted")
                && frame.data["payload"]["tool_name"] == "native.shell.run"
        })
    })
    .await?;

    let progress = frames
        .iter()
        .find(|frame| {
            frame.event.as_deref() == Some("shell.run.progress")
                && frame.data["payload"]["line"]
                    .as_str()
                    .is_some_and(|line| line.contains(progress_marker))
        })
        .cloned()
        .context("shell.run.progress SSE frame")?;
    let completion = frames
        .iter()
        .rev()
        .find(|frame| {
            frame.event.as_deref() == Some("ToolCallCompleted")
                && frame.data["payload"]["tool_name"] == "native.shell.run"
        })
        .cloned()
        .context("native.shell.run ToolCallCompleted SSE frame")?;

    let output_json: Value = serde_json::from_str(
        completion.data["payload"]["output_json"]
            .as_str()
            .context("output_json")?,
    )?;
    assert_eq!(
        output_json["contract_kind"], "shell_async_handle/v1",
        "{output_json}"
    );
    assert_eq!(output_json["status"], "running", "{output_json}");
    let handle_id = output_json["handle_id"]
        .as_str()
        .context("promoted handle_id")?
        .to_owned();
    assert!(handle_id.starts_with("sh_"), "{handle_id}");

    assert_eq!(
        progress.data["event_type"], "shell.run.progress",
        "{:?}", progress.data
    );
    assert_eq!(progress.data["session_id"], session_id, "{:?}", progress.data);
    assert_eq!(progress.data["payload"]["stream"], "stdout", "{:?}", progress.data);
    assert_eq!(
        progress.data["payload"]["handle_id"], handle_id.as_str(),
        "{:?}", progress.data
    );
    let progress_line = progress.data["payload"]["line"]
        .as_str()
        .unwrap_or_default();
    assert!(
        progress_line.contains(progress_marker),
        "progress frame must carry the streamed line: {progress_line}"
    );
    assert!(
        progress_line.contains("[REDACTED]"),
        "progress line must be redacted: {progress_line}"
    );
    assert!(
        !progress_line.contains(SHELL_SECRET),
        "progress line leaked secret: {progress_line}"
    );
    assert!(
        !frames.iter().any(|frame| frame.event.as_deref() == Some("shell.run.finished")),
        "background shell must still be running when progress streams: {frames:?}"
    );
    Ok(WorkbenchBackgroundShell {
        handle_id,
        _progress: progress,
        _completion: completion,
    })
}

async fn workbench_first_shell_progress_listing_and_cross_session(
    fixture: &Fixture,
    session_id: &str,
    sse: &mut SseClient,
    command: &str,
) -> Result<String> {
    let shell = start_workbench_background_shell(
        fixture,
        session_id,
        sse,
        command,
        "wb-progress-marker",
    )
    .await?;
    let handle_id = shell.handle_id;

    // GET /sessions/:id/shell-runs lists the live handle with its redacted tail.
    let listed = authorized(
        fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/shell-runs"),
        None,
    )
    .await?;
    assert_eq!(listed.status, StatusCode::OK, "{:?}", listed.body);
    assert_eq!(listed.body["schema_version"], "zen.workbench/v1");
    assert_eq!(listed.body["session_id"], session_id);
    let active = listed.body["active"].as_array().context("active handles")?;
    assert_eq!(active.len(), 1, "{:?}", listed.body);
    let item = &active[0];
    assert_eq!(item["handle_id"], handle_id.as_str(), "{:?}", listed.body);
    assert_eq!(item["status"], "running", "{:?}", listed.body);
    assert_eq!(item["completed"], false, "{:?}", listed.body);
    assert_eq!(
        item["content_trust"], "untrusted_external_tool_output",
        "{:?}", listed.body
    );
    let has_redacted_tail = item["progress_tail"].as_array().is_some_and(|lines| {
        lines.iter().any(|line| {
            line["stream"] == "stdout"
                && line["line"].as_str().is_some_and(|text| {
                    text.contains("wb-progress-marker") && text.contains("[REDACTED]")
                })
        })
    });
    assert!(has_redacted_tail, "progress_tail must carry the redacted line: {:?}", listed.body);
    assert!(
        listed.body["recent_completed"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "{:?}", listed.body
    );
    let listed_text = listed.body.to_string();
    assert!(
        !listed_text.contains(SHELL_SECRET),
        "shell-runs listing leaked secret: {listed_text}"
    );

    // Cross-session listing and cancel are isolated and map to 404 not_found.
    let other_session = create_session(fixture).await?;
    let other_list = authorized(
        fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{other_session}/shell-runs"),
        None,
    )
    .await?;
    assert_eq!(other_list.status, StatusCode::OK, "{:?}", other_list.body);
    assert!(
        other_list.body["active"].as_array().is_some_and(Vec::is_empty),
        "{:?}", other_list.body
    );
    assert!(
        other_list.body["recent_completed"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "{:?}", other_list.body
    );
    let cross = authorized(
        fixture,
        Method::POST,
        &format!(
            "/api/workbench/v1/sessions/{other_session}/shell-runs/{handle_id}/cancel"
        ),
        Some(&json!({ "wait_secs": 1 })),
    )
    .await?;
    assert_eq!(cross.status, StatusCode::NOT_FOUND, "{:?}", cross.body);
    assert_eq!(cross.body["error"], "workbench.not_found");
    assert!(
        !cross.body.to_string().contains(&handle_id),
        "404 must not echo handle data: {:?}",
        cross.body
    );
    let still_active = authorized(
        fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/shell-runs"),
        None,
    )
    .await?;
    assert_eq!(
        still_active.body["active"].as_array().map(Vec::len),
        Some(1),
        "cross-session cancel must not disturb the owner handle: {:?}",
        still_active.body
    );
    Ok(handle_id)
}

async fn workbench_cancel_shell_and_expect_finished(
    fixture: &Fixture,
    session_id: &str,
    sse: &mut SseClient,
    handle_id: &str,
    body: Option<&Value>,
) -> Result<()> {
    let path = format!(
        "/api/workbench/v1/sessions/{session_id}/shell-runs/{handle_id}/cancel"
    );
    let response = authorized(fixture, Method::POST, &path, body).await?;
    assert_eq!(response.status, StatusCode::OK, "{:?}", response.body);
    assert_eq!(response.body["schema_version"], "zen.workbench/v1");
    assert_eq!(response.body["session_id"], session_id);
    assert_eq!(response.body["handle_id"], handle_id);
    assert_eq!(
        response.body["status"], "interrupted",
        "cancel must interrupt the background shell: {:?}",
        response.body
    );
    assert_eq!(
        response.body["content_trust"], "untrusted_external_tool_output",
        "{:?}", response.body
    );
    let response_text = response.body.to_string();
    assert!(
        !response_text.contains(SHELL_SECRET),
        "cancel response leaked secret: {response_text}"
    );

    // The loopback SSE stream also receives the interrupted terminal event.
    let frames = sse_frames_until(sse, Duration::from_secs(20), |frames| {
        frames.iter().any(|frame| {
            frame.event.as_deref() == Some("shell.run.finished")
                && frame.data["payload"]["handle_id"] == handle_id
        })
    })
    .await?;
    let finished = frames
        .iter()
        .rev()
        .find(|frame| {
            frame.event.as_deref() == Some("shell.run.finished")
                && frame.data["payload"]["handle_id"] == handle_id
        })
        .context("shell.run.finished SSE frame")?;
    assert_eq!(
        finished.data["payload"]["status"], "interrupted",
        "{:?}", finished.data
    );
    assert!(
        !finished.data.to_string().contains(SHELL_SECRET),
        "finished frame leaked secret: {:?}",
        finished.data
    );

    let listed = authorized(
        fixture,
        Method::GET,
        &format!("/api/workbench/v1/sessions/{session_id}/shell-runs"),
        None,
    )
    .await?;
    assert_eq!(listed.status, StatusCode::OK, "{:?}", listed.body);
    assert!(
        listed.body["active"].as_array().is_some_and(Vec::is_empty),
        "cancelled handle must leave the active list: {:?}",
        listed.body
    );
    let completed = listed.body["recent_completed"]
        .as_array()
        .context("recent_completed")?;
    let item = completed
        .iter()
        .find(|item| item["handle_id"] == handle_id)
        .with_context(|| format!("cancelled handle missing from listing: {:?}", listed.body))?;
    assert_eq!(item["status"], "interrupted", "{:?}", listed.body);
    assert_eq!(item["completed"], true, "{:?}", listed.body);
    let listed_text = listed.body.to_string();
    assert!(
        !listed_text.contains(SHELL_SECRET),
        "post-cancel listing leaked secret: {listed_text}"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn e2e_workbench_sse_streams_shell_progress_and_cancels_background_shell() -> Result<()> {
    let fixture = Fixture::new(16).await?;

    // The native personal runtime advertises background shell support.
    let capabilities = authorized(
        &fixture,
        Method::GET,
        "/api/workbench/v1/capabilities",
        None,
    )
    .await?;
    assert_eq!(capabilities.status, StatusCode::OK, "{:?}", capabilities.body);
    assert_eq!(
        capabilities.body["features"]["shell_async"], true,
        "native personal runtime must advertise shell_async: {:?}",
        capabilities.body
    );

    let session_id = create_session(&fixture).await?;
    std::fs::write(
        fixture.workspace.join("progress.txt"),
        format!("wb-progress-marker {SHELL_SECRET}\n"),
    )?;
    std::fs::write(
        fixture.workspace.join("progress2.txt"),
        format!("wb-second-marker {SHELL_SECRET}\n"),
    )?;
    let command1 = if cfg!(windows) {
        "type progress.txt & ping -n 31 127.0.0.1 >nul"
    } else {
        "cat progress.txt; sleep 30"
    };
    let command2 = if cfg!(windows) {
        "type progress2.txt & ping -n 31 127.0.0.1 >nul"
    } else {
        "cat progress2.txt; sleep 30"
    };

    let initial_stream = sse_get(
        &fixture,
        &format!("/api/workbench/v1/sessions/{session_id}/events"),
        None,
    )
    .await?;
    assert_eq!(initial_stream.status(), StatusCode::OK);
    assert_security_headers(initial_stream.headers());
    let mut sse = SseClient::new(initial_stream);

    let handle1 = Box::pin(workbench_first_shell_progress_listing_and_cross_session(
        &fixture,
        &session_id,
        &mut sse,
        command1,
    ))
    .await?;

    // Empty-body cancel interrupts the first background shell.
    Box::pin(workbench_cancel_shell_and_expect_finished(
        &fixture,
        &session_id,
        &mut sse,
        &handle1,
        None,
    ))
    .await?;
    wait_for_session_idle(&fixture, &session_id).await?;

    // A second background shell is cancelled with an explicit JSON body.
    let handle2 = Box::pin(start_workbench_background_shell(
        &fixture,
        &session_id,
        &mut sse,
        command2,
        "wb-second-marker",
    ))
    .await?
    .handle_id;
    assert_ne!(handle1, handle2);
    Box::pin(workbench_cancel_shell_and_expect_finished(
        &fixture,
        &session_id,
        &mut sse,
        &handle2,
        Some(&json!({ "wait_secs": 10 })),
    ))
    .await?;
    wait_for_session_idle(&fixture, &session_id).await?;

    drop(sse);
    fixture.stop().await?;
    Ok(())
}
