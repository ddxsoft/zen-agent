#![allow(dead_code)]
#[path = "../../../zen-agent-adapters/tests/support/zenkb_http.rs"]
pub mod http;
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use zen_agent_adapters::{KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry};
use zen_agent_app::retrieval_test_support::KnowledgeToolHarness;
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision, KnowledgeTrustTier,
    KnowledgeUseTracker, RuntimeBuilder, RuntimeKnowledgeDeps, ZenAgentApp,
};
use zen_agent_domain::*;
use zen_agent_ports::*;
pub const QUERY: &str = "QUERY_PRIVATE_ZK2048";
struct Allow;
impl KnowledgeHitPolicy for Allow {
    fn evaluate(
        &self,
        d: &KnowledgeBackendDescriptor,
        h: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        self.authorize_reference(d, &h.citation.reference)
    }
    fn authorize_reference(
        &self,
        d: &KnowledgeBackendDescriptor,
        r: &KnowledgeReference,
    ) -> KnowledgeHitPolicyDecision {
        if d.backend_id == r.backend_id
            && matches!(d.adapter_kind.as_str(), "zenkb_http" | "filesystem")
        {
            KnowledgeHitPolicyDecision::Allow {
                trust_tier: if d.adapter_kind.as_str() == "filesystem" {
                    KnowledgeTrustTier::Reviewed
                } else {
                    KnowledgeTrustTier::Unverified
                },
            }
        } else {
            KnowledgeHitPolicyDecision::Block {
                reason_code: KnowledgeReasonCode::BackendTrustBlocked,
            }
        }
    }
}
#[derive(Clone, Default)]
pub struct Script(pub Arc<Mutex<(usize, String, Vec<ChatCompletionRequest>)>>);
#[async_trait::async_trait]
impl ChatModelPort for Script {
    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::Cooperative
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "m4-script".into(),
            model: "evidence-chain".into(),
            streaming_state: "unsupported".into(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(131072),
        }
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut state = self.0.lock().unwrap();
        let last = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::Tool)
            .map(|m| serde_json::from_str::<Value>(&m.content))
            .transpose()?;
        state.2.push(request);
        let outcome = match state.0 {
            0 => ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "m4-search".into(),
                    tool_name: "knowledge.search".into(),
                    arguments_json: json!({"query":QUERY,"backend_ids":[],"top_k":1}).to_string(),
                }],
            },
            1 => {
                let payload = last.unwrap();
                state.1 = payload["hits"][0]["reference_id"]
                    .as_str()
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "search did not issue a handle: state={} reason={} hits={}",
                            payload["state"],
                            payload["reason_code"],
                            payload["hits"].as_array().map_or(0, Vec::len)
                        )
                    })?
                    .into();
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "m4-fetch".into(),
                        tool_name: "knowledge.fetch".into(),
                        arguments_json: json!({"reference_id":state.1}).to_string(),
                    }],
                }
            }
            _ => ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(if state.1.is_empty() {
                    "自动上下文已检查。".into()
                } else {
                    format!("依据已读取旧版 [source: {}]。", state.1)
                }),
            },
        };
        state.0 += 1;
        Ok(ChatCompletionResult { outcome })
    }
}
pub struct Fixture {
    pub http: http::HttpCase,
    pub app: ZenAgentApp,
    pub harness: Arc<KnowledgeToolHarness>,
    pub model: Script,
    pub a: ToolExecutionContext,
    pub b: ToolExecutionContext,
    pub registry: Arc<MutableRegistry>,
    pub registrations: Vec<KnowledgeBackendRegistration>,
}
impl Fixture {
    pub async fn start() -> Result<Self> {
        Self::start_options("disabled", false, true, None).await
    }
    pub async fn start_options(
        mode: &str,
        required: bool,
        tools: bool,
        guard: Option<Arc<dyn PromptGuardPort>>,
    ) -> Result<Self> {
        Self::start_config(mode, required, tools, guard, false, None).await
    }
    pub async fn start_mixed(required: bool, tools: bool) -> Result<Self> {
        Self::start_config("disabled", required, tools, None, true, None).await
    }
    pub async fn start_identity(id: &str, instance: &str) -> Result<Self> {
        Self::start_config("disabled", false, false, None, false, Some((id, instance))).await
    }
    async fn start_config(
        mode: &str,
        required: bool,
        tools: bool,
        guard: Option<Arc<dyn PromptGuardPort>>,
        mixed: bool,
        identity: Option<(&str, &str)>,
    ) -> Result<Self> {
        let http = http::HttpCase::start().await?;
        let p = http.profile_path().join("knowledge/kb.toml");
        let text = std::fs::read_to_string(&p)?.replace(
            "prompt_retrieval = \"automatic\"",
            &format!("prompt_retrieval = \"{mode}\""),
        );
        let text = text.replace("required = false", &format!("required = {required}"));
        let text = if let Some((id, instance)) = identity {
            text.replace("zenkb-local", id)
                .replace(http::INSTANCE, instance)
                .replace(
                    "33333333-3333-4333-8333-333333333333",
                    "99999999-9999-4999-8999-999999999999",
                )
        } else {
            text
        };
        std::fs::write(p, text)?;
        let root = http.scope().authorization_root().to_path_buf();
        if mixed {
            std::fs::create_dir_all(root.join(".zen-agent/knowledge"))?;
            std::fs::create_dir_all(root.join("docs"))?;
            std::fs::write(
                root.join("docs/evidence.md"),
                format!("# Local evidence\n{QUERY} FS_PRIVATE_CONTENT_2048"),
            )?;
            std::fs::write(
                root.join(".zen-agent/knowledge/fs.toml"),
                r#"backend_id = "fs-docs"
display_name = "File docs"
adapter_kind = "filesystem"
root = "docs"
enabled = true
required = false
prompt_retrieval = "disabled"
credential_refs = []
allow_network = false
allow_local_process = false
max_query_bytes = 4096
max_top_k = 8
max_result_count = 8
max_result_bytes = 65536
"#,
            )?;
        }
        for config in zen_agent_adapters::parse_zenkb_configs(&http.profile_path(), &root)?
            .effective
            .into_values()
        {
            http.trust
                .upsert_trust_policy(http::trusted_policy(&config)?)
                .await?;
        }
        let report = zen_agent_adapters::load_knowledge_backend_configs_with_dependencies(
            &http.profile_path(),
            &root,
            http.credentials.clone(),
            http.trust.clone(),
        )?;
        let registrations = report.registrations.clone();
        let registry = Arc::new(MutableRegistry(Mutex::new(Arc::new(
            StaticKnowledgeBackendRegistry::new(report.registrations, report.validation_errors),
        ))));
        let coordinator = Arc::new(KnowledgeCoordinator::new(registry.clone(), Arc::new(Allow)));
        let deps =
            RuntimeKnowledgeDeps::new(registry.clone(), coordinator, report.allowed_backend_ids)?;
        let tracker = Arc::new(KnowledgeUseTracker::new(http.trust.clone()));
        tracker.set_enabled(true).await;
        let model = Script::default();
        if !tools {
            model.0.lock().unwrap().0 = 3;
        }
        let builder = RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!(
                "sqlite://{}?mode=rwc",
                http.profile_path()
                    .parent()
                    .unwrap()
                    .join("trust.sqlite")
                    .display()
            ))
            .with_workspace_root(root)
            .with_sqlite_runtime_state_store((*http.trust).clone())
            .with_credential_pool(http.credentials.clone())
            .with_knowledge_deps(deps)
            .with_knowledge_use_tracker(tracker);
        let builder = if let Some(guard) = guard {
            builder.with_prompt_guard(guard)
        } else {
            builder
        };
        let app = builder.build_with_chat_model(model.clone()).await?;
        let mut contexts = Vec::new();
        for _ in 0..2 {
            let s = app.session().start_session().await?;
            contexts.push(ToolExecutionContext {
                workspace_id: s.workspace_id,
                session_id: s.session_id,
                task_id: uuid::Uuid::new_v4().to_string(),
                authorization_root: s.authorization_root,
                working_directory: s.working_directory,
                sandbox_profile: SandboxProfile::knowledge_configured(),
            });
        }
        let harness = Arc::new(KnowledgeToolHarness::new(&app));
        Ok(Self {
            http,
            app,
            harness,
            model,
            a: contexts.remove(0),
            b: contexts.remove(0),
            registry,
            registrations,
        })
    }
    pub async fn search(&self) -> Result<Value> {
        let now = time::OffsetDateTime::now_utc();
        Ok(self
            .harness
            .search_projected(
                &self.a,
                &json!({"query":QUERY}).to_string(),
                self.http.deadline(),
                &tokio_util::sync::CancellationToken::new(),
                now,
            )
            .await?)
    }
    pub async fn close(self) -> Result<()> {
        self.http.close().await
    }
}

pub struct MutableRegistry(pub Mutex<Arc<StaticKnowledgeBackendRegistry>>);
#[async_trait::async_trait]
impl KnowledgeBackendRegistryPort for MutableRegistry {
    async fn list_descriptors(
        &self,
        s: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let r = self.0.lock().unwrap().clone();
        r.list_descriptors(s).await
    }
    async fn inspect_descriptor(
        &self,
        s: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        let r = self.0.lock().unwrap().clone();
        r.inspect_descriptor(s, id).await
    }
    async fn resolve_workspace_descriptors(
        &self,
        s: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let r = self.0.lock().unwrap().clone();
        r.resolve_workspace_descriptors(s).await
    }
    async fn resolve_retriever(
        &self,
        s: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        let r = self.0.lock().unwrap().clone();
        r.resolve_retriever(s, id).await
    }
    async fn static_validation_errors(
        &self,
        s: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        let r = self.0.lock().unwrap().clone();
        r.static_validation_errors(s).await
    }
}

impl MutableRegistry {
    pub fn replace(&self, registrations: Vec<KnowledgeBackendRegistration>) {
        *self.0.lock().unwrap() =
            Arc::new(StaticKnowledgeBackendRegistry::new(registrations, vec![]));
    }
}
