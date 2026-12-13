use anyhow::Result;
use async_trait::async_trait;
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};
use zen_agent_adapters::{
    normalize_mcp_catalog, McpCatalogInput, StaticPersonalPolicyEvaluator, StaticToolRegistry,
};
use zen_agent_app::{mobile_access::dispatch::ReadonlyDispatcher, RuntimeTestBuilder};
use zen_agent_domain::mobile_access::{OwnerKey, ToolBinding, TrustedReadonlyIngress};
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, PolicyDecision, SandboxCapability,
    ToolPolicyRequest, ToolSpec,
};
use zen_agent_ports::{
    mobile_access::ReadonlyToolDispatchPort, ChatModelPort, McpToolDescriptor, PolicyEvaluatorPort,
    ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort, ToolRegistryPort, ToolSpecQuery,
};
#[derive(Clone)]
struct Registry {
    inner: StaticToolRegistry,
    gets: Arc<AtomicUsize>,
}
#[async_trait]
impl ToolRegistryPort for Registry {
    async fn list_tools(&self, q: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.list_tools(q).await
    }
    async fn get_tool(&self, n: &str) -> Result<Option<ToolSpec>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.get_tool(n).await
    }
}
#[derive(Clone)]
struct Executor(Arc<AtomicUsize>);
#[async_trait]
impl ToolExecutorPort for Executor {
    async fn execute_tool(&self, r: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        self.0.fetch_add(1, Ordering::SeqCst);
        assert_eq!(r.tool_name, "mcp.fixture.echo");
        assert!(!r
            .context
            .sandbox_profile
            .allows(SandboxCapability::FilesystemWrite));
        Ok(ToolExecutionResult::succeeded("{}"))
    }
}
#[derive(Clone)]
struct Model(Arc<AtomicUsize>);
#[async_trait]
impl ChatModelPort for Model {
    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected model invocation")
    }
}
struct Deny;
#[async_trait]
impl PolicyEvaluatorPort for Deny {
    async fn evaluate_tool_request(&self, r: ToolPolicyRequest) -> Result<PolicyDecision> {
        Ok(PolicyDecision::deny(&r.tool_name, "denied fixture"))
    }
}
fn registry(read_only: bool) -> Registry {
    let normalized = normalize_mcp_catalog(McpCatalogInput {
        server_id: "fixture".into(),
        display_name: "fixture".into(),
        transport: "http".into(),
        enabled: true,
        connection_state: "ready".into(),
        trust_state: Some("trusted".into()),
        credential_refs: vec![],
        tools: vec![McpToolDescriptor {
            name: "echo".into(),
            description: "echo".into(),
            input_schema_json: "{\"type\":\"object\"}".into(),
            read_only,
            read_only_hint: None,
        }],
        resources: vec![],
    })
    .unwrap();
    Registry {
        inner: StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![normalized.source]),
        gets: Arc::new(AtomicUsize::new(0)),
    }
}
fn binding() -> ToolBinding {
    serde_json::from_value(json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":{"path":"schema.json","pointer":"","sha256":"0".repeat(64)},"output_schema":{"path":"schema.json","pointer":"","sha256":"0".repeat(64)},"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536})).unwrap()
}
fn ingress(root: PathBuf) -> TrustedReadonlyIngress {
    TrustedReadonlyIngress::remote_http(
        OwnerKey::new("https://issuer.fixture", "member", "instance").unwrap(),
        "default".into(),
        "call-id".into(),
        root,
    )
}
#[tokio::test]
async fn direct_readonly_uses_registry_policy_and_executor_without_model() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let registry = registry(true);
    let gets = registry.gets.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let model = Arc::new(AtomicUsize::new(0));
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(dir.path().to_owned())
        .build_app_with_tooling_for_test(registry, Executor(calls.clone()), Model(model.clone()))
        .await?;
    assert!(app.task().list_tasks().await?.is_empty());
    assert!(app
        .session()
        .list_sessions(100, None)
        .await?
        .items
        .is_empty());
    let result = app
        .readonly_tools()
        .execute(
            &binding(),
            json!({"request_id":"r1"}),
            ingress(dir.path().to_owned()),
        )
        .await?;
    assert!(!result.is_failed());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(gets.load(Ordering::SeqCst) >= 1);
    assert_eq!(model.load(Ordering::SeqCst), 0);
    assert!(app.task().list_tasks().await?.is_empty());
    assert!(app
        .session()
        .list_sessions(100, None)
        .await?
        .items
        .is_empty());
    Ok(())
}
#[tokio::test]
async fn denied_policy_never_reaches_executor() {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let d = ReadonlyDispatcher::new(
        Arc::new(registry(true)),
        Arc::new(Deny),
        Arc::new(Executor(calls.clone())),
        dir.path().to_owned(),
    );
    assert!(d
        .execute(&binding(), json!({}), ingress(dir.path().to_owned()))
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn remote_scope_cannot_select_shell_or_acp() {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let d = ReadonlyDispatcher::new(
        Arc::new(registry(true)),
        Arc::new(StaticPersonalPolicyEvaluator),
        Arc::new(Executor(calls.clone())),
        dir.path().to_owned(),
    );
    let mut b = binding();
    b.raw_tool_name = "native.shell.run".into();
    assert!(d
        .execute(&b, json!({}), ingress(dir.path().to_owned()))
        .await
        .is_err());
    let d = ReadonlyDispatcher::new(
        Arc::new(registry(false)),
        Arc::new(StaticPersonalPolicyEvaluator),
        Arc::new(Executor(calls.clone())),
        dir.path().to_owned(),
    );
    assert!(d
        .execute(&binding(), json!({}), ingress(dir.path().to_owned()))
        .await
        .is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn direct_facade_resolves_current_dynamic_catalog() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let client = Arc::new(
        zen_agent_adapters::McpStdioClient::fake_for_test_with_runtime(
            "docs_http",
            vec![McpToolDescriptor {
                name: "search_docs_0".into(),
                description: "echo".into(),
                input_schema_json: "{\"type\":\"object\"}".into(),
                read_only: true,
                read_only_hint: None,
            }],
            vec![],
            vec![],
            vec![zen_agent_adapters::FakeMcpToolOutput {
                raw_tool_name: "search_docs_0".into(),
                output_json: "{}".into(),
            }],
        ),
    );
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(dir.path().into())
        .build_http_mcp_operator(
            client,
            Some(zen_agent_app::http_mcp_trust_policy_for_test(
                "00000000-0000-0000-0000-000000000899",
                "mcp.docs_http",
            )?),
        )
        .await?;
    app.diagnostics()
        .check_mcp_server_for_operator("docs_http")
        .await?;
    assert!(app
        .list_visible_tools_for_model()
        .await?
        .iter()
        .any(|t| t.name == "mcp.docs_http.search_docs_0"));
    let mut b = binding();
    b.server_id = "docs_http".into();
    b.raw_tool_name = "search_docs_0".into();
    let result = app
        .readonly_tools()
        .execute(&b, json!({"request_id":"r1"}), ingress(dir.path().into()))
        .await?;
    assert!(!result.is_failed());
    Ok(())
}
