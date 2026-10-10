#![allow(dead_code)]
#[path = "../../../../crates/zen-agent-app/tests/support/v0221_runtime.rs"]
pub mod runtime;
use anyhow::Result;
pub use runtime::http;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use zen_agent_app::{RuntimeWebRetrievalDeps, ZenAgentApp};
use zen_agent_domain::*;
use zen_agent_ports::*;
use zen_agent_proto::control::{
    approval_control_server::ApprovalControlServer,
    diagnostics_control_server::DiagnosticsControlServer,
    session_control_server::SessionControlServer, task_control_server::TaskControlServer,
};

#[derive(Clone)]
pub enum Script {
    Web,
    Knowledge,
    Once {
        name: String,
        input: Value,
        visible: bool,
    },
}
pub struct ScriptState {
    pub script: Script,
    pub phase: usize,
    pub seen: Vec<Value>,
    pub schemas: Vec<ToolSpec>,
}
#[derive(Clone)]
pub struct ScriptModel(pub Arc<Mutex<ScriptState>>);
impl ScriptModel {
    pub fn new(script: Script) -> Self {
        Self(Arc::new(Mutex::new(ScriptState {
            script,
            phase: 0,
            seen: vec![],
            schemas: vec![],
        })))
    }
    pub fn reset(&self, script: Script) {
        *self.0.lock().unwrap() = ScriptState {
            script,
            phase: 0,
            seen: vec![],
            schemas: vec![],
        };
    }
}
#[async_trait::async_trait]
impl ChatModelPort for ScriptModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut s = self.0.lock().unwrap();
        let last = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool);
        let output = last
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .transpose()?;
        if let Some(value) = &output {
            s.seen.push(value.clone());
        }
        let next = if s.phase == 0 {
            s.schemas = request.tools.clone();
            let (name, input, visible) = match &s.script {
                Script::Web => (
                    "native.web.search",
                    json!({"query":"Rust 中文文档","include_domains":["docs.rs"],"max_results":2}),
                    true,
                ),
                Script::Knowledge => (
                    "knowledge.search",
                    json!({"query":"知识库","backend_ids":["docs"],"top_k":2}),
                    true,
                ),
                Script::Once {
                    name,
                    input,
                    visible,
                } => (name.as_str(), input.clone(), *visible),
            };
            let exists = request.tools.iter().any(|t| t.name == name);
            assert_eq!(
                exists,
                visible,
                "actual model visibility of {name}; available={:?}",
                request.tools.iter().map(|t| &t.name).collect::<Vec<_>>()
            );
            Some((name.to_owned(), input))
        } else {
            match &s.script {
                Script::Web => {
                    let value = output.as_ref().expect("actual tool-role JSON");
                    if s.phase == 1 {
                        let urls: Vec<_> = value["results"]
                            .as_array()
                            .expect("actual search results")
                            .iter()
                            .map(|r| r["url"].as_str().unwrap())
                            .collect();
                        Some((
                            "native.web.fetch".into(),
                            json!({"urls":urls,"max_output_bytes":4096}),
                        ))
                    } else if let Some(cursor) = value["next_cursor"].as_str() {
                        Some((
                            "native.web.fetch".into(),
                            json!({"cursor":cursor,"max_output_bytes":4096}),
                        ))
                    } else {
                        None
                    }
                }
                Script::Knowledge if s.phase == 1 => {
                    let id = output.as_ref().unwrap()["hits"][0]["reference_id"]
                        .as_str()
                        .expect("actual issued reference");
                    Some(("knowledge.fetch".into(), json!({"reference_id":id})))
                }
                _ => None,
            }
        };
        s.phase += 1;
        Ok(ChatCompletionResult {
            outcome: match next {
                Some((name, input)) => ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: uuid::Uuid::new_v4().to_string(),
                        tool_name: name,
                        arguments_json: input.to_string(),
                    }],
                },
                None => ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("真实来源验证完成"),
                },
            },
        })
    }
    fn provider_label(&self) -> String {
        "owned-script".into()
    }
    fn model_label(&self) -> String {
        "retrieval-product".into()
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}

pub struct RetrievalProductFixture {
    pub app: ZenAgentApp,
    pub endpoint: String,
    pub http: http::TavilyFixture,
    pub pool: Arc<runtime::RuntimePool>,
    pub temp: tempfile::TempDir,
    pub database_url: String,
    pub store: zen_agent_adapters::SqliteRuntimeStateStore,
    pub model: ScriptModel,
    pub session: String,
    pub workspace: String,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    server: Option<tokio::task::JoinHandle<Result<(), tonic::transport::Error>>>,
}
impl RetrievalProductFixture {
    pub async fn start(
        script: Script,
        responses: Vec<http::FixtureResponse>,
        web: bool,
        credits: u32,
        timeout: u64,
    ) -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
        std::fs::create_dir_all(layout.profile_dir.join("knowledge"))?;
        std::fs::create_dir_all(temp.path().join("docs"))?;
        std::fs::write(
            temp.path().join("docs/guide.md"),
            "# Guide\n知识库的真实中文来源，引用和读取必须来自当前会话。\n",
        )?;
        std::fs::write(layout.profile_dir.join("knowledge/docs.toml"), "backend_id = \"docs\"\ndisplay_name = \"Docs\"\nadapter_kind = \"filesystem\"\nroot = \"docs\"\nprompt_retrieval = \"automatic\"\n")?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        config.bind_address = listener.local_addr()?;
        config.workspace_root = temp.path().to_path_buf();
        config.database_url = format!(
            "sqlite://{}",
            temp.path()
                .join("runtime.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        );
        config.sandbox = None;
        config.approval = None;
        config.web_retrieval = None;
        config.max_model_tool_turns = 12;
        let http = http::TavilyFixture::start(responses)?;
        let pool = runtime::RuntimePool::ready();
        let profile = zen_agent_core::WebRetrievalProfileConfig {
            enabled: true,
            credential_ref: "tavily-main".into(),
            session_credit_limit: credits,
            request_timeout_secs: timeout,
            ..Default::default()
        };
        let validated = zen_agent_adapters::ValidatedWebConfig::try_from(&profile)?;
        let port = Arc::new(zen_agent_adapters::TavilyWebRetrieval::new_for_fixture(
            validated.clone(),
            pool.clone(),
            &http.endpoint(),
        )?);
        let model = ScriptModel::new(script);
        let grpc = zen_agent_service::grpc::ControlPlaneGrpc::new_with_retrieval_for_test(
            &config,
            web.then(|| RuntimeWebRetrievalDeps::new(validated, port, pool.clone())),
            Arc::new(model.clone()),
        )
        .await?;
        let app = grpc.retrieval_app_for_test();
        let store =
            zen_agent_adapters::SqliteRuntimeStateStore::connect(&config.database_url).await?;
        let endpoint = format!("http://{}", config.bind_address);
        let (shutdown, stop) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(
            tonic::transport::Server::builder()
                .add_service(SessionControlServer::new(grpc.clone()))
                .add_service(ApprovalControlServer::new(grpc.clone()))
                .add_service(TaskControlServer::new(grpc.clone()))
                .add_service(DiagnosticsControlServer::new(grpc))
                .serve_with_incoming_shutdown(
                    tokio_stream::wrappers::TcpListenerStream::new(listener),
                    async {
                        let _ = stop.await;
                    },
                ),
        );
        let started = zen_agent_client::start_session(endpoint.clone()).await?;
        let session = started.session_id;
        Ok(Self {
            app,
            endpoint,
            http,
            pool,
            temp,
            database_url: config.database_url,
            store,
            model,
            session,
            workspace: started.workspace_id,
            shutdown: Some(shutdown),
            server: Some(server),
        })
    }
    pub async fn submit(&self) -> Result<zen_agent_client::SubmitPromptSnapshot> {
        Ok(zen_agent_client::submit_prompt(
            self.endpoint.clone(),
            self.session.clone(),
            "查找真实来源".into(),
        )
        .await?)
    }
    pub async fn diagnostics(
        &self,
        task: &str,
    ) -> Result<zen_agent_client::TaskDiagnosticsSnapshot> {
        Ok(
            zen_agent_client::get_task_diagnostics(self.endpoint.clone(), task.into(), 0, 100)
                .await?,
        )
    }
    pub async fn approve(&self, id: &str) -> Result<zen_agent_client::ApprovalResponseSnapshot> {
        Ok(zen_agent_client::respond_approval(
            self.endpoint.clone(),
            id.into(),
            "approve".into(),
            "批准本次准确请求".into(),
            true,
        )
        .await?)
    }
    pub async fn approve_all(&self, task: &str) -> Result<usize> {
        let mut approvals = 0;
        for _ in 0..12 {
            let d = self.diagnostics(task).await?;
            if d.task.lifecycle_state == "COMPLETED" {
                return Ok(approvals);
            }
            let a = d.latest_approval.expect("original pending approval");
            assert_eq!(a.approval_state, "PENDING");
            self.approve(&a.approval_request_id).await?;
            approvals += 1;
        }
        anyhow::bail!("model loop did not finish")
    }
    pub fn assert_usage(&self, charged: u32) {
        let (usage, slots) = zen_agent_app::retrieval_test_support::runtime_web_usage(
            &self.app,
            &self.workspace,
            &self.session,
        );
        assert_eq!(usage.session_used, charged);
        assert_eq!(slots, (8, 0), "all request slots released");
    }
    pub async fn shutdown(mut self) -> Result<()> {
        self.shutdown.take().unwrap().send(()).ok();
        self.server.take().unwrap().await??;
        Ok(())
    }
}
impl Drop for RetrievalProductFixture {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(server) = self.server.take() {
            server.abort();
        }
    }
}
pub fn search() -> http::FixtureResponse {
    http::FixtureResponse::json(
        json!({"results":[{"url":"https://docs.rs/guide","title":"Docs","content":"真实中文来源"},{"url":"https://docs.rs/missing","title":"Missing","content":"逐 URL 失败来源"}],"usage":{"credits":1},"request_id":"product-search"}),
    )
}
pub fn extract() -> http::FixtureResponse {
    http::FixtureResponse::json(
        json!({"results":[{"url":"https://docs.rs/guide","title":"Docs","raw_content":"真实中文正文。".repeat(320)}],"failed_results":[{"url":"https://docs.rs/missing","error":"not found"}],"usage":{"credits":1},"request_id":"product-extract"}),
    )
}
pub fn extract_single() -> http::FixtureResponse {
    http::FixtureResponse::json(
        json!({"results":[{"url":"https://docs.rs/guide","title":"Docs","raw_content":"真实中文正文。".repeat(320)}],"failed_results":[],"usage":{"credits":1},"request_id":"product-extract"}),
    )
}
