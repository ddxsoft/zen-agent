use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, HeaderMap, Method, Request, StatusCode},
    Router,
};
use futures::StreamExt;
use serde_json::Value;
use std::net::SocketAddr;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use zen_agent_adapters::{
    FilesystemSkillCatalog, InMemoryProtectedSecretBackend, ProtectedProgramSecretResolver,
    SqliteRuntimeStateStore, StubChatModel,
};
use zen_agent_app::{
    LocalWorkbenchTokenVerifier, RuntimeBuilder, RuntimeTestBuilder, SandboxRuntimeBootstrapConfig,
    SubmitPromptInput, TrustedIngressContext, ZenAgentApp,
};
use zen_agent_core::{ApprovalProfileConfig, SandboxProfileConfig};
use zen_agent_domain::ApprovalTtlPolicy;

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
            static_dir: None,
            max_sse_connections,
        },
        TOKEN,
    );
    let router = router(state.clone());
    (router, app, state)
}

pub(crate) async fn router_for_chat_model<M>(
    model: M,
) -> (Router, ZenAgentApp, WorkbenchState)
where
    M: zen_agent_ports::ChatModelPort + Clone + 'static,
{
    let app = RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model)
        .await
        .expect("model test app");
    let state = WorkbenchState::new(
        app.clone(),
        WorkbenchConfig {
            listen_address: HOST.parse::<SocketAddr>().unwrap(),
            allowed_origins: vec![
                ALLOWED_ORIGIN.to_owned(),
                "http://localhost:5173".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    );
    let router = router(state.clone());
    (router, app, state)
}

#[derive(Clone, Default)]
pub(crate) struct BlockingModel {
    pub entered: Arc<tokio::sync::Notify>,
    pub release: Arc<tokio::sync::Notify>,
    pub calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl zen_agent_ports::ChatModelPort for BlockingModel {
    async fn complete(
        &self,
        _request: zen_agent_domain::ChatCompletionRequest,
    ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(zen_agent_domain::ChatCompletionResult {
            outcome: zen_agent_domain::ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: zen_agent_domain::ModelMessage::assistant("released"),
            },
        })
    }

    fn cancellation_safety(&self) -> zen_agent_ports::ExecutionCancellationSafety {
        zen_agent_ports::ExecutionCancellationSafety::Cooperative
    }
}

pub(crate) fn router_for_app(app: ZenAgentApp) -> Router {
    let state = WorkbenchState::new(
        app,
        WorkbenchConfig {
            listen_address: HOST.parse::<SocketAddr>().unwrap(),
            allowed_origins: vec![
                ALLOWED_ORIGIN.to_owned(),
                "http://localhost:5173".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    );
    router(state)
}

pub(crate) async fn fixture_with_skill_catalog(
) -> (Router, ZenAgentApp, WorkbenchState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    let profile = dir.path().join("profile");
    let skills_dir = workspace.join("skills");
    let package = skills_dir.join("skill.workbench");
    std::fs::create_dir_all(&package).expect("skill package");
    std::fs::create_dir_all(profile.join("skills")).expect("profile skills");
    std::fs::write(
        package.join("SKILL.md"),
        "---\nname: skill.workbench\ndescription: Workbench fixture skill.\nversion: 1.2.3\ncategory: test\nstages:\n  - review\n  - plan\nexclusive_group: workflow\n---\nSafe instructions.\n",
    )
    .expect("skill file");
    let catalog = FilesystemSkillCatalog::new(profile.join("skills"), skills_dir);
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!(
            "sqlite://{}",
            dir.path().join("runtime.sqlite3").display()
        ))
        .with_workspace_root(workspace)
        .with_skill_daily_use_ui_enabled(true)
        .with_skill_proposal_creation_enabled(true)
        .with_session_skill_prompt_inheritance_enabled(true)
        .build_with_chat_model_and_extension_catalog(StubChatModel, catalog)
        .await
        .expect("skill runtime app");
    let state = WorkbenchState::new(
        app.clone(),
        WorkbenchConfig {
            listen_address: HOST.parse::<SocketAddr>().unwrap(),
            allowed_origins: vec![
                ALLOWED_ORIGIN.to_owned(),
                "http://localhost:5173".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    );
    let router = router(state.clone());
    (router, app, state, dir)
}

pub(crate) async fn fixture_with_shell_approval(
) -> (Router, ZenAgentApp, WorkbenchState, tempfile::TempDir) {
    fixture_with_profile_setup(|_, _| {}).await
}

pub(crate) async fn fixture_with_profile_setup(
    setup: impl FnOnce(&Path, &Path),
) -> (Router, ZenAgentApp, WorkbenchState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    let profile_dir = dir.path().join("profile");
    std::fs::create_dir_all(workspace.join("sub")).expect("workspace");
    std::fs::create_dir_all(&profile_dir).expect("profile");
    setup(&workspace, &profile_dir);
    let database = dir.path().join("db/runtime.sqlite3");
    if let Some(parent) = database.parent() {
        std::fs::create_dir_all(parent).expect("db parent");
    }
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400).expect("ttl");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(&database, ttl)
        .await
        .expect("runtime store");
    let database_url = format!(
        "sqlite://{}",
        database.to_string_lossy().replace('\\', "/")
    );
    let resolver = Arc::new(ProtectedProgramSecretResolver::new(
        InMemoryProtectedSecretBackend::default(),
    ));
    let app = RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(workspace)
        .with_skill_discovery_tools_enabled(false)
        .with_program_secret_resolver(resolver)
        .with_sandbox_runtime_bootstrap(SandboxRuntimeBootstrapConfig {
            profile_dir,
            sandbox: SandboxProfileConfig::default_personal_native(),
            approval: ApprovalProfileConfig::default_personal_supervised(),
        })
        .build_with_chat_model(StubChatModel)
        .await
        .expect("runtime app");
    let state = WorkbenchState::new(
        app.clone(),
        WorkbenchConfig {
            listen_address: HOST.parse::<SocketAddr>().unwrap(),
            allowed_origins: vec![
                ALLOWED_ORIGIN.to_owned(),
                "http://localhost:5173".to_owned(),
                "tauri://localhost".to_owned(),
            ],
            static_dir: None,
            max_sse_connections: 8,
        },
        TOKEN,
    );
    let router = router(state.clone());
    (router, app, state, dir)
}

pub(crate) fn test_workbench_ingress() -> TrustedIngressContext {
    let verifier = LocalWorkbenchTokenVerifier::new(TOKEN).expect("test token verifier");
    let proof = verifier.verify_bearer(TOKEN).expect("test proof");
    TrustedIngressContext::local_workbench(
        HOST.parse::<SocketAddr>().unwrap(),
        "127.0.0.1:50001".parse::<SocketAddr>().unwrap(),
        proof,
    )
    .expect("local workbench ingress")
}

pub(crate) async fn request_shell_approval(
    app: &ZenAgentApp,
    session_id: &str,
    command: &str,
    cwd_relative: &str,
) -> String {
    let ingress = test_workbench_ingress();
    let payload = serde_json::json!({
        "command": command,
        "cwd_relative": cwd_relative,
    });
    let result = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session_id.to_owned(),
                turn_id: None,
                prompt_text: format!("tool:native.shell.run {payload}"),
                skill_names: Vec::new(),
            },
            ingress,
        )
        .await
        .expect("tool prompt submission");
    result
        .approval_request_id
        .expect("pending shell approval request id")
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
