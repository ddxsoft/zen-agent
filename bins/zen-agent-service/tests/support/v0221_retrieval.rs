#![allow(dead_code)]
#[path = "v0221_product_server.rs"]
pub mod product_server;
#[path = "../../../../crates/zen-agent-app/tests/support/v0221_runtime.rs"]
pub mod runtime;
use anyhow::Result;
pub use runtime::http;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use zen_agent_app::{RuntimeWebRetrievalDeps, ZenAgentApp};
use zen_agent_domain::*;
use zen_agent_ports::*;

// Used by both the loopback product regression and the paid product gate.
pub fn verify_single_web_snapshot(seen: &[Value]) -> Result<usize> {
    use sha2::{Digest, Sha256};
    let pages: Vec<_> = seen
        .iter()
        .filter(|v| v["snapshot_id"].is_string())
        .collect();
    let first = pages
        .first()
        .ok_or_else(|| anyhow::anyhow!("live_body_missing"))?;
    let identity = &first["pages"][0];
    let mut body = String::new();
    for value in &pages {
        anyhow::ensure!(
            value.to_string().len() <= 65536 && value["snapshot_id"] == first["snapshot_id"],
            "live_snapshot_identity_or_json_limit"
        );
        let parts = value["pages"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("live_page_missing"))?;
        anyhow::ensure!(parts.len() == 1, "live_single_source_required");
        let part = &parts[0];
        let text = part["content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("live_body_missing"))?;
        anyhow::ensure!(
            part["url"] == identity["url"]
                && part["citation"] == identity["citation"]
                && part["content_digest"] == identity["content_digest"]
                && part["offset_bytes"].as_u64() == Some(body.len() as u64)
                && part["returned_bytes"].as_u64() == Some(text.len() as u64),
            "live_page_identity_or_offset"
        );
        body.push_str(text);
        anyhow::ensure!(
            part["next_offset_bytes"].as_u64() == Some(body.len() as u64),
            "live_page_next_offset"
        );
    }
    anyhow::ensure!(
        !body.is_empty() && pages.last().unwrap()["next_cursor"].is_null(),
        "live_body_incomplete"
    );
    let digest = format!("sha256:{:x}", Sha256::digest(body.as_bytes()));
    anyhow::ensure!(
        identity["content_digest"].as_str() == Some(digest.as_str())
            && identity["citation"].is_object(),
        "live_body_digest"
    );
    Ok(body.len())
}

#[derive(Clone)]
pub enum Script {
    Web,
    TavilyLive,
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
                Script::TavilyLive => (
                    "native.web.search",
                    json!({"query":"Tavily search API documentation","include_domains":["docs.tavily.com"],"max_results":2,"search_depth":"basic"}),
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
                Script::Web | Script::TavilyLive => {
                    let value = output.as_ref().expect("actual tool-role JSON");
                    let live = matches!(s.script, Script::TavilyLive);
                    if live {
                        anyhow::ensure!(
                            matches!(value["state"].as_str(), Some("ready" | "partial")),
                            "live_source_failed"
                        );
                    }
                    if s.phase == 1 {
                        let mut urls: Vec<_> = value["results"]
                            .as_array()
                            .expect("actual search results")
                            .iter()
                            .map(|r| r["url"].as_str().unwrap())
                            .collect();
                        if live {
                            urls.retain(|url| url.starts_with("https://docs.tavily.com/"));
                            urls.truncate(1);
                            anyhow::ensure!(urls.len() == 1, "live_search_has_no_official_url");
                        }
                        Some((
                            "native.web.fetch".into(),
                            if live {
                                json!({"urls":urls,"max_output_bytes":4096,"extract_depth":"basic","format":"markdown"})
                            } else {
                                json!({"urls":urls,"max_output_bytes":4096})
                            },
                        ))
                    } else if let Some(cursor) = value["next_cursor"].as_str() {
                        Some((
                            "native.web.fetch".into(),
                            json!({"cursor":cursor,"max_output_bytes":if live {65536} else {4096}}),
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
    database_path: std::path::PathBuf,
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
        Self::start_with_cache(script, responses, web, credits, timeout, false).await
    }

    pub async fn start_with_cache(
        script: Script,
        responses: Vec<http::FixtureResponse>,
        web: bool,
        credits: u32,
        timeout: u64,
        cache: bool,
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
        let configured_path = temp.path().join("runtime.sqlite3");
        config.database_url = format!(
            "sqlite://{}",
            configured_path.to_string_lossy().replace('\\', "/")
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
        let mut deps = RuntimeWebRetrievalDeps::new(validated, port, pool.clone());
        if cache {
            deps = deps
                .with_web_result_cache_database(&temp.path().join("web-cache.sqlite3"))
                .await;
        }
        let mut service = product_server::OwnedProductService::start(
            &config,
            listener,
            web.then_some(deps),
            Arc::new(model.clone()),
        )
        .await?;
        Ok(Self {
            app: service.app.clone(),
            endpoint: service.endpoint.clone(),
            http,
            pool,
            temp,
            database_path: configured_path.join("runtime-v0200.sqlite3"),
            store: service.store.clone(),
            model,
            session: service.session.clone(),
            workspace: service.workspace.clone(),
            shutdown: service.shutdown.take(),
            server: service.server.take(),
        })
    }
    pub async fn runtime_database(&self) -> Result<sqlx::SqlitePool> {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&self.database_path)
            .busy_timeout(std::time::Duration::from_secs(5));
        Ok(sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?)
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
