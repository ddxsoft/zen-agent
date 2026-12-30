#![cfg(feature = "web-test-fixture")]
use anyhow::{Context, Result};
use sqlx::{Connection, SqliteConnection};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use zen_agent_adapters::{SqliteRuntimeStateStore, TavilyWebRetrieval, ValidatedWebConfig};
use zen_agent_app::{
    RuntimeBuilder, RuntimeWebRetrievalDeps, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, FrontierRuntimeMode,
    LlmCompactionMode, LlmCompactionPolicy, ModelMessage,
};
use zen_agent_ports::{ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext};
#[path = "support/v0221_runtime.rs"]
mod fixture;

#[derive(Clone)]
struct Parent {
    calls: Arc<AtomicUsize>,
    unbounded: Arc<AtomicUsize>,
    database: String,
}
#[async_trait::async_trait]
impl ChatModelPort for Parent {
    fn supports_bounded_attempts(&self) -> bool {
        true
    }
    fn supports_tools(&self) -> bool {
        true
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.unbounded.fetch_add(1, Ordering::SeqCst);
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("Earlier conversation"),
            },
        })
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut db = SqliteConnection::connect(&self.database).await?;
        let roots: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM delegation_roots WHERE state = 'OPEN'")
                .fetch_one(&mut db)
                .await?;
        assert_eq!(roots, 1, "the root must exist before dispatch");
        let charged: i64 = sqlx::query_scalar(
            "SELECT consumed FROM subagent_budget_reservations WHERE dimension = 'model_steps' AND child_task_id IS NULL",
        ).fetch_one(&mut db).await?;
        assert_eq!(
            charged, 1,
            "dispatch must be charged before the model is called"
        );
        let mut tools: Vec<_> = request
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        tools.sort_unstable();
        assert_eq!(
            tools,
            [
                "native.agent.cancel",
                "native.agent.list",
                "native.agent.result",
                "native.agent.spawn",
                "native.agent.wait",
                "native.web.fetch",
                "native.web.search",
            ]
        );
        let wait = request
            .tools
            .iter()
            .find(|tool| tool.name == "native.agent.wait")
            .expect("parallel parent has a wait tool");
        let schema = wait.input_schema.raw_json_schema.as_ref().expect("wait schema");
        assert_eq!(
            schema["properties"]["mode"]["enum"],
            serde_json::json!(["changes", "all_terminal"])
        );
        assert_eq!(schema["required"], serde_json::json!([]));
        let spawn = request
            .tools
            .iter()
            .find(|tool| tool.name == "native.agent.spawn")
            .expect("parallel parent has a spawn tool");
        let properties = &spawn
            .input_schema
            .raw_json_schema
            .as_ref()
            .expect("spawn input JSON schema")["properties"];
        assert_eq!(
            properties["preset"]["enum"],
            serde_json::json!(["web_research"])
        );
        assert_eq!(properties["include_domains"]["type"], "array");
        assert_eq!(properties["exclude_domains"]["type"], "array");
        assert!(request
            .messages
            .iter()
            .any(|m| m.content.contains("Parallel research")));
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        r#"{"claims":[],"conflicts":[],"gaps":["No verified source was requested."]}"#,
                    ),
                },
            },
            usage: None,
        })
    }
}

#[test]
fn only_trusted_foreground_ingress_can_select_parallel_research() {
    for ingress in [
        TrustedIngressContext::scheduler(),
        TrustedIngressContext::channel(),
        TrustedIngressContext::acp_bridge(),
        TrustedIngressContext::remote_http(),
        TrustedIngressContext::remote_sse(),
    ] {
        assert!(ingress.with_web_research_subagents().is_err());
    }
}

#[tokio::test]
async fn root_exists_before_first_bounded_parent_attempt_and_disabled_pilot_refuses() -> Result<()>
{
    for enabled in [false, true] {
        let tmp = tempfile::tempdir()?;
        let database = format!(
            "sqlite://{}",
            tmp.path()
                .join("parallel.sqlite")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let store = SqliteRuntimeStateStore::connect(&database).await?;
        let http = fixture::http::TavilyFixture::start(vec![])?;
        let pool = fixture::RuntimePool::ready();
        let mut profile = fixture::http::config(2097152).profile().clone();
        profile.research_workflow_enabled = true;
        let web = ValidatedWebConfig::try_from(&profile)?;
        let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
            web.clone(),
            pool.clone(),
            &http.endpoint(),
        )?);
        let builder = RuntimeBuilder::sqlite_defaults()
            .with_frontier_release_default(FrontierRuntimeMode::Legacy)
            .with_database_url(database.clone())
            .with_workspace_root(tmp.path().to_path_buf())
            .with_sqlite_runtime_state_store(store)
            .with_credential_pool(pool.clone())
            .with_web_retrieval_deps(
                RuntimeWebRetrievalDeps::new(web, port, pool).with_immutable_research_fixture(),
            )
            .with_subagents(zen_agent_core::SubagentProfileConfig {
                enabled: true,
                research_enabled: enabled,
                ..Default::default()
            });
        let (builder, _) = builder.with_in_memory_policy_approval_for_test().await?;
        let model = Parent {
            calls: Arc::new(AtomicUsize::new(0)),
            database: database.clone(),
            unbounded: Arc::new(AtomicUsize::new(0)),
        };
        let app = builder.build_with_chat_model(model.clone()).await?;
        let session = app.session().start_session().await?.session_id;
        let addr = "127.0.0.1:12345".parse()?;
        let local = TrustedIngressContext::local_loopback_control_plane(addr, Some(addr))?;
        if enabled {
            for turn in 0..6 {
                app.session()
                    .submit_prompt_from_ingress(
                        SubmitPromptInput {
                            session_id: session.clone(),
                            turn_id: None,
                            prompt_text: format!("earlier turn {turn}"),
                            skill_names: vec![],
                        },
                        local.clone(),
                    )
                    .await?;
            }
        }
        let before = model.unbounded.load(Ordering::SeqCst);
        let app = app.with_llm_compaction_policy_for_test(LlmCompactionPolicy {
            enabled: true,
            mode: LlmCompactionMode::LlmAssisted,
            min_pressure_state: "OK".into(),
            ..Default::default()
        });
        let ingress = local.with_web_research_subagents()?;
        let result = app
            .session()
            .submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session.clone(),
                    turn_id: None,
                    prompt_text: "Research a public question.".into(),
                    skill_names: vec![],
                },
                ingress,
            )
            .await;
        let mut db = SqliteConnection::connect(&database).await?;
        let roots: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM delegation_roots")
            .fetch_one(&mut db)
            .await?;
        if enabled {
            let result = result.context("research prompt after six ordinary turns")?;
            assert!(
                result
                    .assistant_text
                    .contains("No verified source was requested."),
                "{result:?}"
            );
            assert_eq!(roots, 1);
            assert_eq!(model.calls.load(Ordering::SeqCst), 1);
            let used:i64=sqlx::query_scalar("SELECT consumed FROM subagent_budget_reservations WHERE dimension='model_steps' AND child_task_id IS NULL").fetch_one(&mut db).await?;
            assert_eq!(used, 1);
        } else {
            assert!(result.is_err());
            assert_eq!(roots, 0);
            assert_eq!(model.calls.load(Ordering::SeqCst), 0);
        }
        assert_eq!(
            model.unbounded.load(Ordering::SeqCst),
            before,
            "budgeted turn must not invoke an auxiliary model"
        );
        assert_eq!(http.request_count(), 0);
    }
    Ok(())
}
