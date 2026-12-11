#![cfg(feature = "web-test-fixture")]

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};
use zen_agent_adapters::{
    BraveSearchFixture, BraveSearchLanguage, SqliteRuntimeStateStore, TavilyWebRetrieval,
    ValidatedWebConfig,
};
use zen_agent_app::{RuntimeBuilder, RuntimeWebRetrievalDeps, SubmitPromptResult, ZenAgentApp};
use zen_agent_core::{WebRetrievalProfileConfig, WebSearchRoutingConfig};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[path = "support/v0221_runtime.rs"]
mod support;
use support::http::{FixtureResponse, TavilyFixture};

#[derive(Default)]
struct RouteCredentials {
    tavily_ready: AtomicBool,
    brave_revision: AtomicU32,
}

#[async_trait]
impl CredentialPoolPort for RouteCredentials {
    async fn get_metadata(
        &self,
        lookup: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        let brave = lookup.credential_ref.as_str() == "brave-fixture";
        let revision = self.brave_revision.load(Ordering::SeqCst);
        let ready = if brave {
            revision > 0
        } else {
            self.tavily_ready.load(Ordering::SeqCst)
        };
        Ok(Some(CredentialMetadataSnapshot {
            credential_ref: lookup.credential_ref,
            kind: CredentialKind::ApiKey,
            scope: CredentialScope::Provider,
            source: CredentialSource::TestStub,
            state: if ready {
                CredentialState::Configured
            } else {
                CredentialState::Missing
            },
            redaction_marker: "[redacted]".into(),
            missing_env_key: None,
            last_checked_at: None,
            rotation_hint: brave.then(|| revision.to_string()),
            reason_code: None,
        }))
    }

    async fn resolve_secret(
        &self,
        lookup: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        let secret = match lookup.credential_ref.as_str() {
            "tavily-main" => "fixture-tavily",
            "brave-fixture" => "fixture-brave",
            _ => anyhow::bail!("unexpected fixture credential reference"),
        };
        Ok(ResolvedCredentialSecret::new(secret.into()))
    }

    async fn list_metadata(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        Ok(Vec::new())
    }

    async fn readiness_snapshot(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        Ok(Default::default())
    }
}

struct Fixture {
    app: ZenAgentApp,
    session: String,
    credentials: Arc<RouteCredentials>,
    tavily: TavilyFixture,
    brave: TavilyFixture,
    _directory: tempfile::TempDir,
}

impl Fixture {
    async fn start(
        routing: Option<WebSearchRoutingConfig>,
        tavily_responses: Vec<FixtureResponse>,
        brave_responses: Vec<FixtureResponse>,
    ) -> Result<Self> {
        let credentials = Arc::new(RouteCredentials::default());
        credentials.tavily_ready.store(true, Ordering::SeqCst);
        credentials.brave_revision.store(1, Ordering::SeqCst);
        let config = ValidatedWebConfig::try_from(&WebRetrievalProfileConfig {
            enabled: true,
            credential_ref: "tavily-main".into(),
            search_routing: routing,
            ..Default::default()
        })?;
        let tavily = TavilyFixture::start(tavily_responses)?;
        let brave = TavilyFixture::start(brave_responses)?;
        let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
            config.clone(),
            credentials.clone(),
            &tavily.endpoint(),
        )?);
        let candidate = Arc::new(BraveSearchFixture::new(
            config.clone(),
            credentials.clone(),
            "brave-fixture",
            &brave.endpoint(),
            BraveSearchLanguage::SimplifiedChinese,
        )?);
        let directory = tempfile::tempdir()?;
        let database = format!(
            "sqlite://{}",
            directory.path().join("runtime.sqlite3").display()
        )
        .replace('\\', "/");
        let store = SqliteRuntimeStateStore::connect(&database).await?;
        let deps = RuntimeWebRetrievalDeps::new(config, port, credentials.clone())
            .with_brave_search_fixture(candidate);
        let builder = RuntimeBuilder::sqlite_defaults()
            .with_workspace_root(directory.path().to_path_buf())
            .with_sqlite_runtime_state_store(store)
            .with_credential_pool(credentials.clone())
            .with_web_retrieval_deps(deps);
        let (builder, _) = builder.with_in_memory_policy_approval_for_test().await?;
        let app = builder.build().await?;
        let session = app.session().start_session().await?.session_id;
        Ok(Self {
            app,
            session,
            credentials,
            tavily,
            brave,
            _directory: directory,
        })
    }

    async fn submit(&self, tool: &str, input: Value) -> Result<SubmitPromptResult> {
        self.app
            .session()
            .submit_prompt(self.session.clone(), format!("tool:{tool} {input}"))
            .await
    }

    async fn approve(&self, waiting: &SubmitPromptResult) -> Result<Value> {
        let response = self.app
            .task()
            .respond_approval(
                waiting
                    .approval_request_id
                    .clone()
                    .context("approval missing")?,
                "approve".into(),
                "fixture route".into(),
            )
            .await;
        self.output(waiting).await.with_context(|| format!("approval returned {response:?}"))
    }

    async fn output(&self, task: &SubmitPromptResult) -> Result<Value> {
        let calls = self
            .app
            .task()
            .list_task_tool_calls(task.task_id.clone())
            .await?;
        Ok(serde_json::from_str(
            calls[0]
                .output_json
                .as_deref()
                .context("missing routed result")?,
        )?)
    }
}

const SOURCE: &str = "https://docs.rs/guide";

fn bravo_source() -> FixtureResponse {
    FixtureResponse::json(json!({"type":"search","web":{"results":[
        {"url":SOURCE,"title":"Guide","description":"Candidate preview"}
    ]}}))
}

fn routing(
    primary: WebSearchProvider,
    fallback: WebSearchProvider,
) -> Option<WebSearchRoutingConfig> {
    Some(WebSearchRoutingConfig {
        primary,
        fallback: Some(fallback),
        brave_credential_ref: Some("brave-fixture".into()),
    })
}

#[tokio::test]
async fn route_admission_seals_the_fallback_and_tavily_still_extracts() -> Result<()> {
    let fixture = Fixture::start(
        routing(WebSearchProvider::Tavily, WebSearchProvider::Brave),
        vec![FixtureResponse::json(json!({"results":[{"url":SOURCE,"raw_content":"Extracted by Tavily"}],"failed_results":[],"usage":{"credits":1}}))],
        vec![bravo_source()],
    ).await?;
    fixture
        .credentials
        .tavily_ready
        .store(false, Ordering::SeqCst);
    let wait = fixture
        .submit("native.web.search", json!({"query":"中文搜索"}))
        .await?;
    assert_eq!(wait.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        fixture.brave.request_count() + fixture.tavily.request_count(),
        0
    );
    let search = fixture.approve(&wait).await.context("approve fallback search")?;
    assert_eq!(search["provider"], "brave");
    assert_eq!(search["results"][0]["url"], SOURCE);
    assert_eq!(search["usage"]["local_budget_units"], 1);
    assert_eq!(search["usage"]["provider_requests"], 1);
    assert!(search["usage"].get("budget_charged_credits").is_none());
    assert_eq!(
        fixture.brave.requests()[0].headers["x-subscription-token"],
        "fixture-brave"
    );
    assert_eq!(fixture.tavily.request_count(), 0);

    fixture
        .credentials
        .tavily_ready
        .store(true, Ordering::SeqCst);
    let wait = fixture
        .submit("native.web.fetch", json!({"urls":[SOURCE]}))
        .await?;
    assert_eq!(wait.task_lifecycle_state, "WAITING_APPROVAL");
    let extract = fixture.approve(&wait).await.context("approve separate Tavily fetch")?;
    assert_eq!(extract["provider"], "tavily");
    assert_eq!(extract["usage"]["budget_charged_credits"], 1);
    assert_eq!(
        fixture.tavily.requests()[0].headers["authorization"],
        "Bearer fixture-tavily"
    );
    Ok(())
}

#[tokio::test]
async fn partial_dispatch_stays_on_one_route_and_credential_rotation_invalidates_approval(
) -> Result<()> {
    let mut failure = FixtureResponse::bytes(Vec::new());
    failure.status = 503;
    let fixture = Fixture::start(
        routing(WebSearchProvider::Brave, WebSearchProvider::Tavily),
        Vec::new(),
        vec![bravo_source(), failure],
    )
    .await?;
    let wait = fixture
        .submit("native.web.search", json!({"queries":["first", "second"]}))
        .await?;
    let search = fixture.approve(&wait).await.context("approve partially successful batch")?;
    assert_eq!(search["provider"], "brave");
    assert_eq!(search["state"], "degraded");
    assert_eq!(search["usage"]["local_budget_units"], 2);
    assert_eq!(search["usage"]["provider_requests"], 2);
    assert_eq!(fixture.brave.request_count(), 2);
    assert_eq!(fixture.tavily.request_count(), 0);

    let wait = fixture
        .submit("native.web.search", json!({"query":"before rotation"}))
        .await?;
    assert_eq!(wait.task_lifecycle_state, "WAITING_APPROVAL");
    fixture
        .credentials
        .brave_revision
        .store(2, Ordering::SeqCst);
    let refused = fixture.approve(&wait).await?;
    assert_eq!(refused["reason_code"], "web.approval_changed");
    assert_eq!(fixture.brave.request_count(), 2);
    assert_eq!(fixture.tavily.request_count(), 0);
    Ok(())
}

#[tokio::test]
async fn default_and_explicit_unsupported_routes_never_dispatch() -> Result<()> {
    for (route, arguments, reason) in [
        (
            None,
            json!({"query":"test","search_provider":"brave"}),
            "web.provider_qualification_required",
        ),
        (
            routing(WebSearchProvider::Brave, WebSearchProvider::Tavily),
            json!({"query":"新闻","search_provider":"brave","topic":"news"}),
            "web.provider_unsupported_input",
        ),
    ] {
        let fixture = Fixture::start(route, Vec::new(), Vec::new()).await?;
        let refused = fixture.submit("native.web.search", arguments).await.unwrap_err();
        assert!(refused.to_string().contains(reason), "{refused}");
        assert_eq!(
            fixture.brave.request_count() + fixture.tavily.request_count(),
            0
        );
    }
    Ok(())
}
