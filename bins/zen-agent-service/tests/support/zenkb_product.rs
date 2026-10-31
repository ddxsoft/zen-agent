#![allow(dead_code)]
#[path = "v0221_product_server.rs"]
mod product;
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use zen_agent_app::retrieval_test_support::KnowledgeToolHarness;
use zen_agent_domain::*;
use zen_agent_ports::*;
pub const QUERY: &str = "ZK-2048 质保";
pub const BODY_MARKER: &str = "M4_BODY_ONLY_2048";
pub async fn control(action: &str, mut args: Value) -> Result<Value> {
    let endpoint = std::env::var("M4_CONTROL_ENDPOINT")
        .map_err(|_| anyhow::anyhow!("not_run_missing_M4_CONTROL_ENDPOINT"))?;
    let token = std::env::var("M4_CONTROL_TOKEN")
        .map_err(|_| anyhow::anyhow!("not_run_missing_M4_CONTROL_TOKEN"))?;
    ensure!(
        endpoint.starts_with("http://127.0.0.1:"),
        "control_loopback_required"
    );
    args["action"] = json!(action);
    let response = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(180))
        .build()?
        .post(endpoint)
        .bearer_auth(token)
        .json(&args)
        .send()
        .await?;
    ensure!(
        response.status().is_success(),
        "owned_orchestrator_action_failed"
    );
    Ok(response.json().await?)
}
pub async fn report(name: &str, checks: Value) -> Result<()> {
    control("report", json!({"name":name,"checks":checks})).await?;
    Ok(())
}
#[derive(Clone, Default)]
pub struct Script(pub Arc<Mutex<(usize, String, Vec<ChatCompletionRequest>)>>);
#[async_trait::async_trait]
impl ChatModelPort for Script {
    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "m4-script".into(),
            model: "real-kb-chain".into(),
            streaming_state: "unsupported".into(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(131072),
        }
    }
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let last = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .transpose()?;
        let mut s = self.0.lock().unwrap();
        s.2.push(request);
        let outcome = match s.0 {
            0 => ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "m4-real-search".into(),
                    tool_name: "knowledge.search".into(),
                    arguments_json: json!({"query":QUERY,"top_k":1}).to_string(),
                }],
            },
            1 => {
                s.1 =
                    handle(&last.ok_or_else(|| anyhow::anyhow!("missing_actual_search_output"))?)?;
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "m4-real-fetch".into(),
                        tool_name: "knowledge.fetch".into(),
                        arguments_json: json!({"reference_id":s.1}).to_string(),
                    }],
                }
            }
            _ => ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(if s.1.is_empty() {
                    "已检查上下文。".into()
                } else {
                    format!("依据已读取资料 [source: {}]。", s.1)
                }),
            },
        };
        s.0 += 1;
        Ok(ChatCompletionResult { outcome })
    }
}
pub fn handle(v: &Value) -> Result<String> {
    Ok(v["hits"][0]["reference_id"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing_actual_knowledge_handle"))?
        .into())
}
pub fn tool_output(request: &ChatCompletionRequest, name: &str) -> Result<Value> {
    let m = request
        .messages
        .iter()
        .rev()
        .find(|m| m.role == ModelMessageRole::Tool && m.tool_name.as_deref() == Some(name))
        .ok_or_else(|| anyhow::anyhow!("model_tool_reentry_missing"))?;
    ensure!(m.content.len() <= 65536, "tool_json_limit");
    Ok(serde_json::from_str(&m.content)?)
}
struct EnvGuard(String);
impl Drop for EnvGuard {
    fn drop(&mut self) {
        std::env::remove_var(&self.0);
    }
}
pub struct Case {
    pub info: Value,
    pub service: Option<product::OwnedProductService>,
    pub model: Script,
    config: zen_agent_service::config::ResolvedServiceConfig,
    temp: tempfile::TempDir,
    env: EnvGuard,
    text: String,
    harness: Option<KnowledgeToolHarness>,
}
impl Case {
    pub async fn start(instance: usize, mode: &str, required: bool, tools: bool) -> Result<Self> {
        let info = control("begin", json!({"instance":instance})).await?;
        let temp = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        config.scheduler.enabled = false;
        config.channel_delivery_ticker_enabled = false;
        config.workspace_root = temp.path().to_path_buf();
        config.database_url = format!(
            "sqlite://{}?mode=rwc",
            temp.path()
                .join("runtime.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        );
        config.knowledge_feedback.enabled = true;
        config.max_model_tool_turns = 12;
        let env = EnvGuard(format!(
            "M4_ZEN_KNOWLEDGE_{}",
            uuid::Uuid::new_v4().simple()
        ));
        ensure!(
            std::env::var_os(&env.0).is_none(),
            "unique_env_key_required"
        );
        std::env::set_var(
            &env.0,
            info["secret"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("client_key_missing"))?,
        );
        let text = include_str!("../../../../examples/knowledge/zenkb.toml")
            .replace(
                "http://127.0.0.1:8768/api/v1",
                &format!("{}/api/v1", info["endpoint"].as_str().unwrap()),
            )
            .replace(
                "11111111-1111-4111-8111-111111111111",
                info["instance_id"].as_str().unwrap(),
            )
            .replace(
                "22222222-2222-4222-8222-222222222222",
                info["collection_id"].as_str().unwrap(),
            )
            .replace("zenkb-local", &format!("zenkb-real-{instance}"))
            .replace("ZENKB_LOCAL_KEY", &env.0)
            .replace(
                "prompt_retrieval = \"automatic\"",
                &format!("prompt_retrieval = \"{mode}\""),
            )
            .replace("required = false", &format!("required = {required}"));
        let model = Script::default();
        if !tools {
            model.0.lock().unwrap().0 = 3;
        }
        let mut case = Self {
            info,
            service: None,
            model,
            config,
            temp,
            env,
            text,
            harness: None,
        };
        case.restore_configuration()?;
        case.start_service(true).await?;
        Ok(case)
    }
    pub fn set_secret(&self, value: &str) {
        std::env::set_var(&self.env.0, value);
    }
    pub fn restore_configuration(&self) -> Result<()> {
        let p = self.config.profile_dir.join("knowledge");
        std::fs::create_dir_all(&p)?;
        std::fs::write(p.join("kb.toml"), &self.text)?;
        Ok(())
    }
    pub fn remove_configuration(&self) -> Result<()> {
        std::fs::remove_file(self.config.profile_dir.join("knowledge/kb.toml"))?;
        Ok(())
    }
    pub async fn start_service(&mut self, trust: bool) -> Result<()> {
        ensure!(self.service.is_none(), "owned_service_already_running");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let service = product::OwnedProductService::start(
            &self.config,
            listener,
            None,
            Arc::new(self.model.clone()),
        )
        .await?;
        if trust {
            use zen_agent_proto::control::*;
            let mut client = diagnostics_control_client::DiagnosticsControlClient::connect(
                service.endpoint.clone(),
            )
            .await?;
            client
                .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
                    source_kind: "knowledge".into(),
                    source_id: format!("zenkb-real-{}", self.info["instance"].as_u64().unwrap()),
                    allowed_credential_scopes: vec!["knowledge".into()],
                    allowed_tool_permission_levels: vec!["read".into()],
                    allowed_transports: vec!["http".into()],
                    allow_network_egress: true,
                    allow_local_process: false,
                    secret_injection_mode: "env_reference_only".into(),
                    diagnostics_visibility: "redacted_summary".into(),
                    readiness_state: "trusted".into(),
                })
                .await?;
        }
        self.harness = Some(KnowledgeToolHarness::new(&service.app));
        self.service = Some(service);
        Ok(())
    }
    fn service(&self) -> &product::OwnedProductService {
        self.service.as_ref().expect("owned service running")
    }
    pub async fn submit(&self) -> Result<zen_agent_client::SubmitPromptSnapshot> {
        let s = self.service();
        let mut result =
            zen_agent_client::submit_prompt(s.endpoint.clone(), s.session.clone(), QUERY.into())
                .await?;
        for _ in 0..12 {
            if result.task_lifecycle_state != "WAITING_APPROVAL" {
                return Ok(result);
            }
            let diag = zen_agent_client::get_task_diagnostics(
                s.endpoint.clone(),
                result.task_id.clone(),
                0,
                100,
            )
            .await?;
            let approval = diag
                .latest_approval
                .ok_or_else(|| anyhow::anyhow!("missing_original_tool_approval"))?;
            zen_agent_client::respond_approval(
                s.endpoint.clone(),
                approval.approval_request_id,
                "approve".into(),
                "批准本次受限知识读取".into(),
                true,
            )
            .await?;
            let diag = zen_agent_client::get_task_diagnostics(
                s.endpoint.clone(),
                result.task_id.clone(),
                0,
                100,
            )
            .await?;
            result.task_lifecycle_state = diag.task.lifecycle_state;
        }
        anyhow::bail!("owned_model_loop_did_not_finish")
    }
    async fn context(&self) -> Result<ToolExecutionContext> {
        let s = self.service();
        // Persistent session identity comes from the real gRPC start_session.
        let session = s
            .app
            .session()
            .get_session(s.session.clone())
            .await?
            .ok_or_else(|| anyhow::anyhow!("persistent_session_missing"))?;
        Ok(ToolExecutionContext {
            workspace_id: s.workspace.clone(),
            session_id: s.session.clone(),
            task_id: uuid::Uuid::new_v4().to_string(),
            authorization_root: session.authorization_root,
            working_directory: session.working_directory,
            sandbox_profile: SandboxProfile::knowledge_configured(),
        })
    }
    pub async fn search(&self) -> Result<Value> {
        let harness = self.harness.as_ref().expect("owned harness running");
        Ok(harness
            .search_projected(
                &self.context().await?,
                &json!({"query":QUERY,"top_k":1}).to_string(),
                time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
                &tokio_util::sync::CancellationToken::new(),
                time::OffsetDateTime::now_utc(),
            )
            .await?)
    }
    pub async fn fetch(&self, id: &str) -> Result<Value> {
        Ok(self
            .harness
            .as_ref()
            .expect("owned harness running")
            .fetch(
                &self.context().await?,
                &json!({"reference_id":id}).to_string(),
                time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
                time::OffsetDateTime::now_utc(),
            )
            .await?)
    }
    async fn events(&self) -> Result<Vec<RuntimeEventRecord>> {
        Ok(self
            .service()
            .store
            .list_session_events(&SessionId(uuid::Uuid::parse_str(&self.service().session)?))
            .await?)
    }
    pub async fn automatic_event(&self) -> Result<Value> {
        let events = self.events().await?;
        let e = events
            .iter()
            .rev()
            .find(|e| e.event_kind == RuntimeEventKind::KnowledgeRetrievalCompleted)
            .ok_or_else(|| anyhow::anyhow!("automatic_audit_missing"))?;
        Ok(serde_json::from_str(&e.payload_json)?)
    }
    pub async fn usage(&self) -> Result<KnowledgeUsageReport> {
        Ok(self
            .service()
            .store
            .usage(&KnowledgeUsageQuery {
                workspace_id: self.service().workspace.clone(),
                days: 7,
            })
            .await?)
    }
    pub async fn assert_private_audit(&self) -> Result<()> {
        let events = self.events().await?;
        for e in events.iter().filter(|e| {
            matches!(
                e.event_kind,
                RuntimeEventKind::ToolCallStarted
                    | RuntimeEventKind::ToolCallCompleted
                    | RuntimeEventKind::ToolCallFailed
            )
        }) {
            ensure!(
                !e.payload_json.contains(BODY_MARKER) && !e.payload_json.contains(QUERY),
                "private_query_or_body_in_audit"
            );
            ensure!(
                !e.payload_json
                    .contains(self.info["secret"].as_str().unwrap()),
                "credential_in_audit"
            );
        }
        Ok(())
    }
    pub async fn stop_service(&mut self) -> Result<()> {
        self.harness = None;
        if let Some(s) = self.service.take() {
            s.stop().await?;
        }
        Ok(())
    }
    pub async fn stop(mut self) -> Result<()> {
        self.stop_service().await
    }
}
pub async fn generic_flow(info: &Value) -> Result<()> {
    use sha2::{Digest, Sha256};
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;
    let endpoint = info["endpoint"].as_str().unwrap();
    let key = info["secret"].as_str().unwrap();
    let search = client
        .post(format!("{endpoint}/api/v1/search"))
        .bearer_auth(key)
        .json(&json!({"query":QUERY,"collection_ids":[info["collection_id"]],"deadline_ms":30000}))
        .send()
        .await?;
    ensure!(search.status().is_success(), "generic_search_failed");
    let search: Value = search.json().await?;
    let hit = &search["hits"][0];
    ensure!(hit.is_object(), "generic_hit_missing");
    let resolved = client
        .post(format!("{endpoint}/api/v1/citations/resolve"))
        .bearer_auth(key)
        .json(&json!({"reference":hit["citation"]["reference"]}))
        .send()
        .await?;
    ensure!(resolved.status().is_success(), "generic_resolve_failed");
    let resolved: Value = resolved.json().await?;
    let text = resolved["text"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("generic_body_missing"))?;
    ensure!(
        format!("{:x}", Sha256::digest(text.as_bytes())) == hit["text_hash"].as_str().unwrap(),
        "generic_body_hash_mismatch"
    );
    ensure!(
        resolved["citation"]["reference"] == hit["citation"]["reference"],
        "generic_reference_changed"
    );
    Ok(())
}
