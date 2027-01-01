#![allow(dead_code)]
#[path = "../../../zen-agent-adapters/tests/support/v0221_tavily.rs"]
pub mod http;
use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use zen_agent_adapters::{SqliteRuntimeStateStore, TavilyWebRetrieval};
use zen_agent_app::{RuntimeBuilder, RuntimeWebRetrievalDeps, ZenAgentApp};
use zen_agent_domain::*;
use zen_agent_ports::*;

pub struct RuntimePool {
    pub configured: AtomicBool,
    pub provider_scope: AtomicBool,
    pub fail_secret: AtomicBool,
    pub secrets: AtomicUsize,
}
impl RuntimePool {
    pub fn ready() -> Arc<Self> {
        Arc::new(Self {
            configured: AtomicBool::new(true),
            provider_scope: AtomicBool::new(true),
            fail_secret: AtomicBool::new(false),
            secrets: AtomicUsize::new(0),
        })
    }
    fn metadata(&self) -> CredentialMetadataSnapshot {
        CredentialMetadataSnapshot {
            credential_ref: CredentialReference::new("tavily-main").unwrap(),
            kind: CredentialKind::ApiKey,
            scope: if self.provider_scope.load(Ordering::SeqCst) {
                CredentialScope::Provider
            } else {
                CredentialScope::Mcp
            },
            source: CredentialSource::TestStub,
            state: if self.configured.load(Ordering::SeqCst) {
                CredentialState::Configured
            } else {
                CredentialState::Missing
            },
            redaction_marker: "[redacted]".into(),
            missing_env_key: None,
            last_checked_at: None,
            rotation_hint: None,
            reason_code: None,
        }
    }
}
#[async_trait]
impl CredentialPoolPort for RuntimePool {
    async fn resolve_secret(&self, _: CredentialLookupRequest) -> Result<ResolvedCredentialSecret> {
        self.secrets.fetch_add(1, Ordering::SeqCst);
        if self.fail_secret.load(Ordering::SeqCst) {
            anyhow::bail!("{} raw secret failure", http::SECRET);
        }
        Ok(ResolvedCredentialSecret::new(http::SECRET.into()))
    }
    async fn get_metadata(
        &self,
        _: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        Ok(Some(self.metadata()))
    }
    async fn list_metadata(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        Ok(vec![self.metadata()])
    }
    async fn readiness_snapshot(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        Ok(Default::default())
    }
}
pub struct RuntimeFixture {
    pub app: ZenAgentApp,
    pub http: http::TavilyFixture,
    pub pool: Arc<RuntimePool>,
    pub web: Arc<zen_agent_app::ReloadableWebRetrievalRuntime>,
    pub store: SqliteRuntimeStateStore,
    pub policy_authority: Arc<zen_agent_adapters::SqliteApprovalAuthorityStore>,
    pub temp: tempfile::TempDir,
    pub session: String,
}
impl RuntimeFixture {
    pub async fn start(responses: Vec<http::FixtureResponse>) -> Result<Self> {
        Self::start_with_config(responses, http::config(2097152)).await
    }

    pub async fn start_with_config(
        responses: Vec<http::FixtureResponse>,
        config: zen_agent_adapters::ValidatedWebConfig,
    ) -> Result<Self> {
        Self::build(responses, config, None, std::future::ready).await
    }

    pub async fn build<F>(
        responses: Vec<http::FixtureResponse>,
        config: zen_agent_adapters::ValidatedWebConfig,
        guard: Option<Arc<dyn PromptGuardPort>>,
        configure: impl FnOnce(RuntimeWebRetrievalDeps) -> F,
    ) -> Result<Self>
    where
        F: std::future::Future<Output = RuntimeWebRetrievalDeps>,
    {
        let http = http::TavilyFixture::start(responses)?;
        let pool = RuntimePool::ready();
        let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
            config.clone(),
            pool.clone(),
            &http.endpoint(),
        )?);
        let temp = tempfile::TempDir::new()?;
        let store = SqliteRuntimeStateStore::connect(&format!(
            "sqlite://{}",
            temp.path()
                .join("runtime.sqlite3")
                .to_string_lossy()
                .replace('\\', "/")
        ))
        .await?;
        let web = configure(RuntimeWebRetrievalDeps::new(config, port, pool.clone())).await;
        let web = Arc::new(zen_agent_app::ReloadableWebRetrievalRuntime::new(Some(web)));
        let builder = RuntimeBuilder::sqlite_defaults()
            .with_workspace_root(temp.path().to_path_buf())
            .with_sqlite_runtime_state_store(store.clone())
            .with_credential_pool(pool.clone())
            .with_reloadable_web_retrieval_runtime(web.clone());
        let builder = match guard {
            Some(guard) => builder.with_prompt_guard(guard),
            None => builder,
        };
        let (builder, policy_authority) = builder.with_in_memory_policy_approval_for_test().await?;
        let app = builder.build().await?;
        let session = app.session().start_session().await?.session_id;
        Ok(Self {
            app,
            http,
            pool,
            web,
            store,
            policy_authority,
            temp,
            session,
        })
    }
    pub async fn search(&self, input: &str) -> Result<zen_agent_app::SubmitPromptResult> {
        self.app
            .session()
            .submit_prompt(
                self.session.clone(),
                format!("tool:native.web.search {input}"),
            )
            .await
    }
}
pub fn search_response() -> http::FixtureResponse {
    http::FixtureResponse::json(
        serde_json::json!({"results":[{"url":"https://docs.rs/guide","title":"Rust 中文文档","content":"真实来源的中文内容","score":0.8}],"usage":{"credits":1},"request_id":"owned-runtime-fixture"}),
    )
}
