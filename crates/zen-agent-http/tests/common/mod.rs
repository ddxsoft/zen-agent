#![allow(dead_code)]
use anyhow::Result;
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
};
use tempfile::TempDir;
use time::{Duration, OffsetDateTime};
use tokio::sync::Semaphore;
use tower::ServiceExt;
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
use zen_agent_http::{router, HttpState};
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
    async fn execute_tool(&self, r: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        assert_eq!(r.tool_name, "mcp.fixture.echo");
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        self.0.started.add_permits(1);
        if self.0.blocked.load(Ordering::SeqCst) {
            self.0.release.acquire().await?.forget();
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
#[async_trait]
impl ChatModelPort for Model {
    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.0.models.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected model call")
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
        Self::with_mode("http", false, None, false).await
    }
    pub async fn with_transport(transport: &str) -> Result<Self> {
        Self::with_mode(transport, false, None, false).await
    }
    pub async fn with_flat_payload() -> Result<Self> {
        Self::with_mode("http", true, None, false).await
    }
    pub async fn with_boolean_output_schema(value: bool) -> Result<Self> {
        Self::with_mode("http", false, Some(value), false).await
    }
    pub async fn with_daily_skill_use() -> Result<Self> {
        Self::with_mode("http", false, None, true).await
    }
    async fn with_mode(
        transport: &str,
        flat: bool,
        boolean_output: Option<bool>,
        daily_skill_use: bool,
    ) -> Result<Self> {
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
        let app = if daily_skill_use {
            zen_agent_app::RuntimeBuilder::sqlite_defaults()
                .with_database_url(format!(
                    "sqlite://{}",
                    dir.path().join("runtime.sqlite3").display()
                ))
                .with_workspace_root(dir.path().to_owned())
                .with_skill_daily_use_ui_enabled(true)
                .with_result_admission(registry.clone(), admission.clone())
                .build()
                .await?
        } else {
            RuntimeTestBuilder::sqlite()
                .with_workspace_root(dir.path().to_owned())
                .with_result_admission(registry.clone(), admission.clone())
                .build_app_with_tooling_for_test(
                    StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![source]),
                    Executor(control.clone()),
                    Model(control.clone()),
                )
                .await?
        };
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
    pub fn router(&self) -> Router {
        router(HttpState::new(self.service.clone()))
    }
    pub fn db_path(&self) -> PathBuf {
        self.dir.path().join("access.sqlite3")
    }
    pub async fn receipt_count(&self) -> Result<i64> {
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(self.db_path()),
        )
        .await?;
        Ok(sqlx::query_scalar("SELECT count(*) FROM receipts")
            .fetch_one(&pool)
            .await?)
    }
    pub async fn request(&self, method: &str, path: &str, value: Value) -> (StatusCode, Value) {
        request(self.router(), method, path, "fixture-a", value).await
    }
}
pub fn command(id: &str) -> Value {
    json!({"tool_binding_id":"echo","request_id":id,"arguments":{}})
}
pub fn req(method: &str, path: &str, token: &str, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "mobile.fixture")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(body)
        .unwrap()
}
pub async fn response(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
pub async fn request(
    app: Router,
    method: &str,
    path: &str,
    token: &str,
    value: Value,
) -> (StatusCode, Value) {
    response(
        app.oneshot(req(method, path, token, Body::from(value.to_string())))
            .await
            .unwrap(),
    )
    .await
}
pub struct EmptyBindings;
impl BindingRegistryPort for EmptyBindings {
    fn get(&self, _: &str) -> AccessResult<Option<ToolBinding>> {
        Ok(None)
    }
    fn list(&self) -> AccessResult<Vec<ToolBinding>> {
        Ok(vec![])
    }
    fn schemas(&self, _: &str) -> AccessResult<(Value, Value)> {
        Err(AccessError::not_found())
    }
}
