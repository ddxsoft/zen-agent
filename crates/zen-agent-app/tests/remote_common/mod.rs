#![allow(dead_code)]
use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use tokio::sync::Semaphore;
use zen_agent_adapters::{
    mobile_access::{
        admission::McpResultAdmission,
        bindings::{load_bindings, TrustedBindingRegistry},
        sqlite::SqliteAccessStore,
    },
    normalize_mcp_catalog, McpCatalogInput, StaticToolRegistry,
};
use zen_agent_app::{
    mobile_access::{
        identity::AccessIdentity,
        service::{MobileAccessConfig, MobileAccessService},
    },
    RuntimeTestBuilder, ZenAgentApp,
};
use zen_agent_domain::mobile_access::*;
use zen_agent_domain::{ChatCompletionRequest, ChatCompletionResult};
use zen_agent_ports::{mobile_access::*, *};
pub struct Control {
    pub calls: AtomicUsize,
    pub models: AtomicUsize,
    pub blocked: AtomicBool,
    pub invalid: AtomicBool,
    pub flat: AtomicBool,
    pub enabled: AtomicBool,
    pub started: Semaphore,
    pub release: Semaphore,
    pub finished: AtomicUsize,
    pub requests: Mutex<Vec<ChatCompletionRequest>>,
    pub model_blocked: AtomicBool,
    pub model_started: Semaphore,
    pub model_stopped: Semaphore,
    pub model_release: Semaphore,
    pub requested_tool: Mutex<Option<String>>,
    pub model_panics: AtomicBool,
    pub model_uncancellable: AtomicBool,
    pub stream_deltas: Mutex<Vec<String>>,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            models: AtomicUsize::new(0),
            blocked: AtomicBool::new(false),
            invalid: AtomicBool::new(false),
            flat: AtomicBool::new(false),
            enabled: AtomicBool::new(true),
            started: Semaphore::new(0),
            release: Semaphore::new(0),
            finished: AtomicUsize::new(0),
            requests: Mutex::new(Vec::new()),
            model_blocked: AtomicBool::new(false),
            model_started: Semaphore::new(0),
            model_stopped: Semaphore::new(0),
            model_release: Semaphore::new(0),
            requested_tool: Mutex::new(None),
            model_panics: AtomicBool::new(false),
            model_uncancellable: AtomicBool::new(false),
            stream_deltas: Mutex::new(Vec::new()),
        }
    }
}
pub fn owner(name: &str) -> OwnerKey {
    OwnerKey::new("https://issuer.fixture", name, format!("instance-{name}")).unwrap()
}
struct Verifier;
#[async_trait]
impl IdentityVerifierPort for Verifier {
    async fn verify_bearer(&self, t: &str) -> AccessResult<AuthenticatedPrincipal> {
        match t {
            "fixture-a" => Ok(AuthenticatedPrincipal {
                owner: owner("a"),
                valid_until: OffsetDateTime::now_utc() + Duration::hours(1),
            }),
            "fixture-b" => Ok(AuthenticatedPrincipal {
                owner: owner("b"),
                valid_until: OffsetDateTime::now_utc() + Duration::hours(1),
            }),
            "expired" => Ok(AuthenticatedPrincipal {
                owner: owner("a"),
                valid_until: OffsetDateTime::now_utc() - Duration::seconds(1),
            }),
            _ => Err(AccessError::new("invalid_token", 401, false)),
        }
    }
}
#[async_trait]
impl OwnerStatusPort for Control {
    async fn is_enabled(&self, _: &OwnerKey) -> AccessResult<bool> {
        Ok(self.enabled.load(Ordering::SeqCst))
    }
}
#[derive(Clone)]
struct Executor(Arc<Control>);
#[async_trait]
impl ToolExecutorPort for Executor {
    fn cancellation_safety(&self, _: &ToolExecutionRequest) -> ExecutionCancellationSafety {
        ExecutionCancellationSafety::BoundedOnly {
            max_wait: std::time::Duration::from_secs(60),
        }
    }
    async fn execute_tool(&self, r: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        assert_eq!(r.tool_name, "mcp.fixture.echo");
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        self.0.started.add_permits(1);
        if self.0.blocked.load(Ordering::SeqCst) {
            tokio::time::timeout(std::time::Duration::from_secs(60), self.0.release.acquire())
                .await??
                .forget();
        }
        let args: Value = serde_json::from_str(&r.input_json)?;
        let payload = json!({"schema_version":"fixture-v1","request_id":args["request_id"],"kind":"echo","data":{"value":0.9741978540146911},"provenance":{"release":if self.0.invalid.load(Ordering::SeqCst){"wrong"}else{"v1"}},"warnings":["fixture warning"]});
        let payload = if self.0.flat.load(Ordering::SeqCst) {
            json!({"request_id":args["request_id"],"value":0.9741978540146911,"provenance":{"release":"v1"}})
        } else {
            payload
        };
        let mcp=json!({"isError":false,"structuredContent":payload,"content":[{"type":"text","text":payload.to_string()}]}).to_string();
        self.0.finished.fetch_add(1, Ordering::SeqCst);
        Ok(ToolExecutionResult::succeeded(json!({"contract_kind":"mcp_tool_output","backend":"mcp","transport":"http","server_id":"fixture","normalized_tool_name":"mcp.fixture.echo","raw_tool_name":"echo","input_bytes":r.input_json.len(),"mcp_preview":null,"original_bytes":mcp.len(),"returned_bytes":mcp.len(),"truncated":false,"output_json":mcp}).to_string()))
    }
}
#[derive(Clone)]
struct Model(Arc<Control>);
struct ModelOperation(Arc<Control>);
impl Drop for ModelOperation {
    fn drop(&mut self) {
        self.0.model_stopped.add_permits(1);
    }
}

#[async_trait]
impl ChatModelPort for Model {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let _operation = ModelOperation(self.0.clone());
        let call = self.0.models.fetch_add(1, Ordering::SeqCst);
        self.0.requests.lock().unwrap().push(request);
        self.0.model_started.add_permits(1);
        if self.0.model_blocked.load(Ordering::SeqCst) {
            self.0.model_release.acquire().await?.forget();
        }
        assert!(
            !self.0.model_panics.load(Ordering::SeqCst),
            "fixture model panic"
        );
        if call == 0 {
            if let Some(name) = self.0.requested_tool.lock().unwrap().clone() {
                return Ok(ChatCompletionResult {
                    outcome: zen_agent_domain::ChatCompletionOutcome::ToolCalls {
                        tool_calls: vec![zen_agent_domain::ModelToolCall {
                            tool_call_id: "fixture-call".into(),
                            tool_name: name,
                            arguments_json: r#"{"request_id":"model-one"}"#.into(),
                        }],
                    },
                });
            }
        }
        Ok(ChatCompletionResult {
            outcome: zen_agent_domain::ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: zen_agent_domain::ModelMessage::assistant(
                    "fixture final answer",
                ),
            },
        })
    }
    fn cancellation_safety(&self) -> ExecutionCancellationSafety {
        if self.0.model_uncancellable.load(Ordering::SeqCst) {
            ExecutionCancellationSafety::Unbounded
        } else {
            ExecutionCancellationSafety::Cooperative
        }
    }
    async fn stream(&self, request: ChatCompletionRequest) -> Result<ChatModelStream> {
        self.0.models.fetch_add(1, Ordering::SeqCst);
        self.0.requests.lock().unwrap().push(request);
        self.0.model_started.add_permits(1);
        let mut events = vec![Ok(zen_agent_domain::ChatModelStreamEvent::MessageStarted)];
        for delta in self.0.stream_deltas.lock().unwrap().iter() {
            events.push(Ok(
                zen_agent_domain::ChatModelStreamEvent::AssistantTextDelta {
                    delta: delta.clone(),
                },
            ));
        }
        events.push(Ok(zen_agent_domain::ChatModelStreamEvent::MessageEnded {
            finish_reason: Some("stop".into()),
        }));
        Ok(Box::pin(futures::stream::iter(events)))
    }
    fn supports_streaming(&self) -> bool {
        !self.0.stream_deltas.lock().unwrap().is_empty()
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        let streaming = self.supports_streaming();
        ChatModelCapabilityMetadata {
            provider: "fixture".into(),
            model: "fixture".into(),
            streaming_state: if streaming {
                "supported"
            } else {
                "unsupported"
            }
            .into(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
            max_context_units: None,
        }
    }
    fn supports_tools(&self) -> bool {
        true
    }
}

pub struct Fixture {
    pub dir: TempDir,
    pub store: Arc<SqliteAccessStore>,
    pub app: ZenAgentApp,
    pub registry: Arc<TrustedBindingRegistry>,
    pub admission: Arc<McpResultAdmission>,
    pub identity: Arc<AccessIdentity>,
    pub service: Arc<MobileAccessService>,
    pub control: Arc<Control>,
}
impl Fixture {
    pub async fn new() -> Result<Self> {
        Self::with_mode("http", false, None).await
    }
    pub async fn with_transport(transport: &str) -> Result<Self> {
        Self::with_mode(transport, false, None).await
    }
    pub async fn with_flat_payload() -> Result<Self> {
        Self::with_mode("http", true, None).await
    }
    pub async fn with_boolean_output_schema(value: bool) -> Result<Self> {
        Self::with_mode("http", false, Some(value)).await
    }
    async fn with_mode(transport: &str, flat: bool, boolean_output: Option<bool>) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let control = Arc::new(Control::default());
        control.flat.store(flat, Ordering::SeqCst);
        let input = json!({"type":"object","required":["request_id"],"properties":{"request_id":{"type":"string"},"text":{"type":"string"}},"additionalProperties":false});
        let output = json!({"type":"object","required":["schema_version","request_id","kind","data","provenance","warnings"],"properties":{"schema_version":{"const":"fixture-v1"},"request_id":{"type":"string"},"kind":{"const":"echo"},"data":{"type":"object"},"provenance":{"type":"object"},"warnings":{"type":"array","items":{"type":"string"}}},"additionalProperties":false});
        let output = if flat {
            json!({"type":"object","required":["request_id","value","provenance"],"properties":{"request_id":{"type":"string"},"value":{"type":"number"},"provenance":{"type":"object"}},"additionalProperties":false})
        } else {
            output
        };
        let output = boolean_output.map(Value::Bool).unwrap_or(output);
        let schema = serde_json::to_vec(&json!({"input":input,"output":output}))?;
        std::fs::write(dir.path().join("schema.json"), &schema)?;
        let digest = format!("{:x}", Sha256::digest(&schema));
        let doc = |p: &str| json!({"path":"schema.json","pointer":p,"sha256":digest});
        let binding = json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":doc("/input"),"output_schema":doc("/output"),"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[{"output_pointer":"/provenance/release","expected":{"kind":"literal","value":"v1"}}],"max_mcp_result_bytes":24576,"max_executor_bytes":65536});
        std::fs::write(
            dir.path().join("bindings.json"),
            serde_json::to_vec(&vec![binding])?,
        )?;
        let registry = Arc::new(load_bindings(
            &dir.path().join("bindings.json"),
            dir.path(),
        )?);
        let admission = Arc::new(McpResultAdmission::new(registry.clone()));
        let source = normalize_mcp_catalog(McpCatalogInput {
            server_id: "fixture".into(),
            display_name: "Fixture private endpoint".into(),
            transport: transport.into(),
            enabled: true,
            connection_state: "ready".into(),
            trust_state: Some("trusted".into()),
            credential_refs: vec!["fixture-private-credential".into()],
            tools: vec![McpToolDescriptor {
                name: "echo".into(),
                description: "echo".into(),
                input_schema_json: input.to_string(),
                read_only: true,
                read_only_hint: None,
            }],
            resources: vec![],
        })?
        .source;
        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(&format!(
                "sqlite://{}",
                dir.path().join("runtime.sqlite3").display()
            ))
            .with_workspace_root(dir.path().to_owned())
            .with_result_admission(registry.clone(), admission.clone())
            .build_app_with_tooling_for_test(
                StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![source]),
                Executor(control.clone()),
                Model(control.clone()),
            )
            .await?;
        let store = Arc::new(SqliteAccessStore::connect(&dir.path().join("access.sqlite3")).await?);
        let identity = Arc::new(AccessIdentity::new(Arc::new(Verifier), control.clone()));
        let service = Arc::new(MobileAccessService::new(
            MobileAccessConfig {
                workspace_id: "default".into(),
                workspace_root: dir.path().to_owned(),
                public_base_url: "https://mobile.fixture".into(),
            },
            identity.clone(),
            registry.clone(),
            admission.clone(),
            store.clone(),
            app.clone(),
        )?);
        Ok(Self {
            dir,
            store,
            app,
            registry,
            admission,
            identity,
            service,
            control,
        })
    }
    pub fn db_path(&self) -> PathBuf {
        self.dir.path().join("access.sqlite3")
    }
    pub fn principal(&self) -> AuthenticatedPrincipal {
        AuthenticatedPrincipal {
            owner: owner("a"),
            valid_until: OffsetDateTime::now_utc() + Duration::hours(1),
        }
    }
    pub async fn session(&self) -> Result<OwnedSession> {
        Ok(self
            .service
            .remote_sessions()
            .create_session(
                &self.principal(),
                &CreateSessionCommand {
                    title: Some("remote".into()),
                },
            )
            .await?)
    }
    pub async fn terminal(&self, session: &str, turn: &str) -> Result<MessageAdmission> {
        Ok(
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                loop {
                    let r = self
                        .store
                        .get_admission(&owner("a"), session, turn)
                        .await
                        .unwrap()
                        .unwrap();
                    if !r.status.is_active() {
                        return r;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await?,
        )
    }
    pub async fn access_sql(&self, sql: &str) -> Result<()> {
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(self.db_path()),
        )
        .await?;
        sqlx::query(sql).execute(&pool).await?;
        pool.close().await;
        Ok(())
    }
}
pub fn message(id: &str) -> MessageCommand {
    MessageCommand {
        client_message_id: id.into(),
        text: "hello remote".into(),
        context_refs: vec![],
    }
}
