#![cfg(all(feature = "edition-personal", feature = "edition-team"))]

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{TavilyWebRetrieval, ValidatedWebConfig};
use zen_agent_app::RuntimeWebRetrievalDeps;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::{ChatCompletionWithUsage, ChatModelPort, ModelAttemptContext};
use zen_agent_proto::control::{
    session_control_client::SessionControlClient, session_control_server::SessionControlServer,
    task_control_client::TaskControlClient, task_control_server::TaskControlServer,
    ReviewDelegatedTaskPlanRequest, StartSessionRequest, SubmitPromptRequest,
    WatchSessionEventsRequest,
};
use zen_agent_service::{config::resolve_service_config, grpc::ControlPlaneGrpc};

#[path = "../../../crates/zen-agent-app/tests/support/v0221_runtime.rs"]
mod fixture;
#[path = "support/v0274_team_parallel_research.rs"]
mod team;

const URL: &str = "https://docs.rs/example";
const QUOTE: &str = "Public evidence from the product fixture.";
const WAITING: &str = "Waiting for approved research tasks to finish.";

#[derive(Clone)]
struct ParallelResearchModel {
    before_search: Arc<Barrier>,
    before_extract: Arc<Barrier>,
}

impl ParallelResearchModel {
    fn new() -> Self {
        Self {
            before_search: Arc::new(Barrier::new(2)),
            before_extract: Arc::new(Barrier::new(2)),
        }
    }
}

fn tool(id: &str, name: &str, input: Value) -> ModelToolCall {
    ModelToolCall {
        tool_call_id: id.into(),
        tool_name: name.into(),
        arguments_json: input.to_string(),
    }
}

fn calls(tool_calls: Vec<ModelToolCall>) -> ChatCompletionOutcome {
    ChatCompletionOutcome::ToolCalls { tool_calls }
}

fn report(page: Option<&Value>, gap: &str) -> ChatCompletionOutcome {
    let claims = page.map(|page| json!([{
        "claim_id":"finding", "text":"Both research tasks reviewed the public source.",
        "citations":[{"evidence_id":page["evidence_id"],"start_byte":0,"end_byte":QUOTE.len(),"quote":QUOTE}]
    }])).unwrap_or_else(|| json!([]));
    let gaps = if page.is_some() {
        json!([])
    } else {
        json!([gap])
    };
    ChatCompletionOutcome::FinalAssistantMessage {
        assistant_message: ModelMessage::assistant(
            json!({"claims":claims,"conflicts":[],"gaps":gaps}).to_string(),
        ),
    }
}

#[async_trait::async_trait]
impl ChatModelPort for ParallelResearchModel {
    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(131_072)
    }

    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("unbounded model call in parallel research fixture")
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        let system = &request.messages[0].content;
        let outputs: Vec<Value> = request
            .messages
            .iter()
            .filter(|message| message.role == ModelMessageRole::Tool)
            .map(|message| serde_json::from_str(&message.content))
            .collect::<serde_json::Result<_>>()?;
        let mut tools: Vec<_> = request
            .tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect();
        tools.sort_unstable();
        let outcome = if system.starts_with("Parallel research:") {
            ensure!(
                tools.contains(&"native.agent.spawn"),
                "parent spawn tool unavailable"
            );
            if outputs.is_empty() {
                calls(["first", "second"].into_iter().map(|id| tool(id, "native.agent.spawn", json!({
                    "title": id, "task": format!("Public research {id}"),
                    "context":"", "preset":"web_research", "include_domains":["docs.rs"]
                }))).collect())
            } else {
                ensure!(
                    outputs.len() == 2
                        && outputs.iter().all(|output| output["child_id"].is_string()),
                    "missing approved children"
                );
                report(None, "The children are working.")
            }
        } else if system.starts_with("Resume parallel research:") {
            ensure!(
                tools == ["native.agent.list", "native.agent.result"],
                "unexpected resume tools"
            );
            match outputs.as_slice() {
                [] => calls(vec![tool("list", "native.agent.list", json!({}))]),
                [list] => {
                    let children = list["children"]
                        .as_array()
                        .context("missing child listing")?;
                    ensure!(
                        children.len() == 2
                            && children.iter().all(|child| child["state"] == "COMPLETED"),
                        "barrier opened early"
                    );
                    calls(vec![tool(
                        "result",
                        "native.agent.result",
                        json!({"child_id":children[0]["child_id"]}),
                    )])
                }
                [_, result] => {
                    let page = &result["pages"][0];
                    ensure!(
                        page["content"]
                            .as_str()
                            .is_some_and(|text| text.starts_with(QUOTE)),
                        "missing child evidence"
                    );
                    report(Some(page), "")
                }
                _ => anyhow::bail!("unexpected resume tool responses"),
            }
        } else {
            ensure!(
                system.contains("Bounded web research child")
                    && tools == ["native.web.fetch", "native.web.search"],
                "unexpected child tools"
            );
            match outputs.as_slice() {
                [] => {
                    self.before_search.wait().await;
                    calls(vec![tool(
                        "search",
                        "native.web.search",
                        json!({"query":request.messages[1].content}),
                    )])
                }
                [search] => {
                    ensure!(
                        search["results"][0]["url"] == URL,
                        "missing Tavily search result"
                    );
                    self.before_extract.wait().await;
                    calls(vec![tool(
                        "extract",
                        "native.web.fetch",
                        json!({"urls":[URL],"max_output_bytes":4096}),
                    )])
                }
                [_, result] => {
                    let page = &result["pages"][0];
                    ensure!(
                        page["content"]
                            .as_str()
                            .is_some_and(|text| text.starts_with(QUOTE)),
                        "missing extracted text"
                    );
                    report(Some(page), "")
                }
                _ => anyhow::bail!("unexpected child tool responses"),
            }
        };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: None,
        })
    }
}

fn tavily_fixture() -> Result<(fixture::http::TavilyFixture, RuntimeWebRetrievalDeps)> {
    let search = || {
        let mut response = fixture::http::FixtureResponse::json(json!({
            "results":[{"url":URL,"title":"Public fixture","content":"Search snippet.","score":0.9}],
            "usage":{"credits":1}
        }));
        response.delay_millis = 1_500;
        response
    };
    let extract = || {
        fixture::http::FixtureResponse::json(json!({
            "results":[{"url":URL,"raw_content":QUOTE}],
            "failed_results":[], "usage":{"credits":1}
        }))
    };
    let http = fixture::http::TavilyFixture::start(vec![search(), search(), extract(), extract()])?;
    let mut profile = fixture::http::config(2_097_152).profile().clone();
    profile.research_workflow_enabled = true;
    let config = ValidatedWebConfig::try_from(&profile)?;
    let pool = fixture::RuntimePool::ready();
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    Ok((
        http,
        RuntimeWebRetrievalDeps::new(config, port, pool).with_immutable_research_fixture(),
    ))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn personal_supervisor_delivers_verified_parallel_research_on_the_original_stream(
) -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let profile = zen_agent_core::initialize_workspace_local_profile(temporary.path())?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let database =
        format!("sqlite://{}", temporary.path().join("state.db").display()).replace('\\', "/");
    let mut config =
        resolve_service_config(Some(address), Some(database), Some(profile.profile_dir))?;
    config.workspace_root = temporary.path().into();
    config.approval = None;
    config.sandbox = None;
    config.subagents.enabled = true;
    config.subagents.research_enabled = true;
    let (http, web) = tavily_fixture()?;
    let grpc = ControlPlaneGrpc::new_with_retrieval_for_test(
        &config,
        Some(web),
        Arc::new(ParallelResearchModel::new()),
    )
    .await?;
    let stop = CancellationToken::new();
    let guard = stop.clone().drop_guard();
    let worker = grpc
        .start_subagent_supervisor(stop.clone())
        .await?
        .context("missing supervisor")?;
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(SessionControlServer::new(grpc.clone()))
            .add_service(TaskControlServer::new(grpc))
            .serve_with_incoming_shutdown(
                tokio_stream::wrappers::TcpListenerStream::new(listener),
                stop.cancelled_owned(),
            ),
    );
    let endpoint = format!("http://{address}");
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint).await?;
    let session_id = sessions
        .start_session(StartSessionRequest::default())
        .await?
        .into_inner()
        .session_id;
    let mut events = sessions
        .watch_session_events(WatchSessionEventsRequest {
            session_id: session_id.clone(),
            after_sequence_no: 0,
            replay_limit: 128,
        })
        .await?
        .into_inner();
    let submission = tokio::spawn(async move {
        sessions
            .submit_prompt(SubmitPromptRequest {
                session_id,
                prompt_text: "Research a public question.".into(),
                subagent_preset: Some("web_research".into()),
                ..Default::default()
            })
            .await
    });
    for _ in 0..2 {
        let plan_id = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(event) = events.message().await? {
                if event.event_type == "subagent.spawn.requested" {
                    let payload: Value = serde_json::from_str(&event.payload_json)?;
                    return Ok::<_, anyhow::Error>(
                        payload["plan_id"]
                            .as_str()
                            .context("missing plan ID")?
                            .to_owned(),
                    );
                }
            }
            anyhow::bail!("no delegation plan")
        })
        .await??;
        tasks
            .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
                plan_id,
                decision: "approve".into(),
                operator_reason: "Offline fixture approval".into(),
            })
            .await?;
    }
    let reply = tokio::time::timeout(Duration::from_secs(10), submission)
        .await???
        .into_inner();
    assert_eq!(reply.assistant_text, WAITING);
    let active = http.active_counter();
    tokio::time::timeout(Duration::from_secs(10), async {
        while active.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .context("Tavily search requests did not overlap")?;
    let final_report = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = events.message().await? {
            if event.event_type == "AssistantTurnCompleted" {
                let payload: Value = serde_json::from_str(&event.payload_json)?;
                if payload["task_id"] != reply.task_id {
                    return Ok::<_, anyhow::Error>(payload);
                }
            }
        }
        anyhow::bail!("no resumed report on the parent stream")
    })
    .await??;
    assert!(final_report["assistant_text"]
        .as_str()
        .context("missing report")?
        .contains(QUOTE));
    assert_eq!(http.request_count(), 4);
    drop(events);
    drop(guard);
    worker.await?;
    server.await??;
    Ok(())
}
