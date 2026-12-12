#![cfg(all(feature = "edition-personal", feature = "edition-team"))]

use anyhow::{ensure, Context, Result};
use axum::{extract::State, http::StatusCode, routing::post, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Connection, SqliteConnection};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    future::IntoFuture,
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::{SqliteRuntimeStateStore, TavilyWebRetrieval, ValidatedWebConfig};
use zen_agent_app::{
    RuntimeBuilder, RuntimeWebRetrievalDeps, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_core::SubagentProfileConfig;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, DelegatedTaskPlanDecision,
    DelegatedTaskPlanId, FrontierRuntimeMode, ModelMessage, ModelMessageRole, ModelToolCall,
    SubagentState,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelPort, ClaimChild, ClaimResearchResume, ModelAttemptContext,
    ReviewDelegatedPlan, SubagentRunStorePort,
};

#[path = "../../../crates/zen-agent-app/tests/support/v0221_runtime.rs"]
mod fixture;

const CORPUS: [(&str, &str); 3] = [
    ("dev", include_str!("fixtures/v0272_research/dev.json")),
    (
        "holdout",
        include_str!("fixtures/v0272_research/holdout.json"),
    ),
    (
        "parallel",
        include_str!("fixtures/v0274_research/themes.json"),
    ),
];
const BASELINE_MANIFEST: &str = include_str!("fixtures/v0272_research/manifest.json");
const MODEL: &str = "v0274-bounded-replay";
const MIN_P95_IMPROVEMENT: f64 = 15.0;
const REPEATS: usize = 2;
const REQUEST_DELAY_MS: u64 = 650;

#[derive(Clone, Deserialize, Serialize)]
struct Source {
    url: String,
    passage: String,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    question: String,
    required_facts: Vec<String>,
    scope_difference: bool,
    sources: Vec<Source>,
}

fn corpus() -> Result<Vec<(&'static str, Arc<Case>)>> {
    let manifest: Value = serde_json::from_str(BASELINE_MANIFEST)?;
    let mut cases = Vec::new();
    let mut ids = BTreeSet::new();
    for (split, input) in CORPUS {
        let batch: Vec<Case> = serde_json::from_str(input)?;
        let expected = if split == "parallel" {
            2
        } else {
            manifest[split].as_u64().context("missing split")? as usize
        };
        ensure!(batch.len() == expected, "wrong split size for {split}");
        for case in batch {
            ensure!(ids.insert(case.id.clone()), "duplicate case {}", case.id);
            ensure!(case.sources.len() <= 4, "too many matched sources");
            let mut urls = BTreeSet::new();
            for source in &case.sources {
                ensure!(
                    urls.insert(zen_agent_adapters::normalize_web_url(&source.url)?)
                        && !source.passage.is_empty()
                        && source.passage.len() <= 512,
                    "invalid source in {}",
                    case.id
                );
            }
            cases.push((split, Arc::new(case)));
        }
    }
    Ok(cases)
}

impl Case {
    fn queries(&self) -> [String; 2] {
        [
            format!("Primary material for {}", self.question),
            format!("Independent context for {}", self.question),
        ]
    }

    fn domains(&self) -> Result<BTreeSet<String>> {
        let domains = self
            .sources
            .iter()
            .map(|source| {
                Ok(reqwest::Url::parse(&source.url)?
                    .host_str()
                    .context("missing fixture domain")?
                    .to_owned())
            })
            .collect::<Result<BTreeSet<_>>>()?;
        Ok(if domains.is_empty() {
            BTreeSet::from(["example.org".into()])
        } else {
            domains
        })
    }

    fn fingerprint(&self) -> Result<String> {
        digest(&(
            &self.question,
            self.queries(),
            self.domains()?,
            &self.sources,
            self.scope_difference,
        ))
    }
}

#[derive(Default)]
struct HttpTrace {
    active: usize,
    peak: usize,
    requests: usize,
}

#[derive(Clone)]
struct Provider {
    case: Arc<Case>,
    trace: Arc<Mutex<HttpTrace>>,
}

async fn search(
    State(provider): State<Provider>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let queries = provider.case.queries();
    let branch = queries
        .iter()
        .position(|query| body["query"] == query.as_str())
        .ok_or(StatusCode::BAD_REQUEST)?;
    let results: Vec<_> = provider.case.sources.iter().skip(branch).step_by(2).map(|source| {
        json!({"url":source.url,"title":"Archived public source","content":"Fixture result","score":0.9})
    }).collect();
    provider.record_request().await;
    Ok(Json(json!({"results":results,"usage":{"credits":1}})))
}

async fn extract(
    State(provider): State<Provider>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let urls = body["urls"].as_array().ok_or(StatusCode::BAD_REQUEST)?;
    let results = urls
        .iter()
        .map(|url| {
            provider
                .case
                .sources
                .iter()
                .find(|source| {
                    zen_agent_adapters::normalize_web_url(&source.url)
                        .is_ok_and(|normalized| url == normalized.as_str())
                })
                .map(|source| json!({"url":url,"raw_content":source.passage}))
                .ok_or(StatusCode::BAD_REQUEST)
        })
        .collect::<Result<Vec<_>, _>>()?;
    provider.record_request().await;
    Ok(Json(
        json!({"results":results,"failed_results":[],"usage":{"credits":1}}),
    ))
}

impl Provider {
    async fn record_request(&self) {
        {
            let mut trace = self.trace.lock().unwrap();
            trace.active += 1;
            trace.peak = trace.peak.max(trace.active);
            trace.requests += 1;
        }
        tokio::time::sleep(Duration::from_millis(REQUEST_DELAY_MS)).await;
        self.trace.lock().unwrap().active -= 1;
    }
}

#[derive(Clone)]
struct ReplayModel(Arc<Case>);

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

fn report(outputs: &[Value], compare_scopes: bool) -> Result<ChatCompletionOutcome> {
    let mut claims = Vec::new();
    let mut first_citations = Vec::new();
    for output in outputs {
        for (index, page) in output["pages"].as_array().into_iter().flatten().enumerate() {
            let text = page["content"].as_str().context("missing evidence bytes")?;
            ensure!(page["evidence_id"].is_string(), "missing evidence ID");
            let citation = json!({"evidence_id":page["evidence_id"],"start_byte":0,
                "end_byte":text.len(),"quote":text});
            claims.push(
                json!({"claim_id":format!("p{}", claims.len()),"text":text,"citations":[citation]}),
            );
            if index == 0 {
                first_citations.push(citation);
            }
        }
    }
    let conflicts = if compare_scopes {
        ensure!(
            first_citations.len() == 2,
            "scope comparison requires independent sources"
        );
        json!([{"text":"The sources describe different reporting scopes.","citations":first_citations}])
    } else {
        json!([])
    };
    let gaps = if claims.is_empty() {
        json!(["Public evidence is insufficient."])
    } else {
        json!([])
    };
    Ok(ChatCompletionOutcome::FinalAssistantMessage {
        assistant_message: ModelMessage::assistant(
            json!({"claims":claims,"conflicts":conflicts,"gaps":gaps}).to_string(),
        ),
    })
}

#[async_trait::async_trait]
impl ChatModelPort for ReplayModel {
    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(131_072)
    }

    fn model_label(&self) -> String {
        MODEL.into()
    }

    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("replay must use bounded attempts")
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        let outputs = request
            .messages
            .iter()
            .filter(|message| message.role == ModelMessageRole::Tool)
            .map(|message| serde_json::from_str::<Value>(&message.content))
            .collect::<serde_json::Result<Vec<_>>>()?;
        let system = &request.messages[0].content;
        let outcome =
            if system.starts_with("Parallel research:") {
                if outputs.is_empty() {
                    let domains = self.0.domains()?;
                    calls(self.0.queries().into_iter().enumerate().map(|(index, query)| {
                    tool(&format!("plan-{index}"), "native.agent.spawn", json!({
                        "title":format!("Evidence branch {index}"),"task":query,
                        "context":"","preset":"web_research","include_domains":domains
                    }))
                }).collect())
                } else {
                    ensure!(
                        outputs.len() == 2
                            && outputs.iter().all(|output| output["child_id"].is_string()),
                        "missing approved children"
                    );
                    report(&[], false)?
                }
            } else if system.starts_with("Resume parallel research:") {
                match outputs.as_slice() {
                    [] => calls(vec![tool("list", "native.agent.list", json!({}))]),
                    [listing] => {
                        let children =
                            listing["children"].as_array().context("missing children")?;
                        ensure!(
                            children.len() == 2
                                && children.iter().all(|child| child["state"] == "COMPLETED"),
                            "resume before successful child completion"
                        );
                        calls(
                            children
                                .iter()
                                .enumerate()
                                .map(|(index, child)| {
                                    tool(
                                        &format!("result-{index}"),
                                        "native.agent.result",
                                        json!({"child_id":child["child_id"],"evidence_limit":2}),
                                    )
                                })
                                .collect(),
                        )
                    }
                    [_, first, second] => {
                        report(&[first.clone(), second.clone()], self.0.scope_difference)?
                    }
                    _ => anyhow::bail!("unexpected resume model step"),
                }
            } else {
                ensure!(
                    system.contains("Bounded web research child"),
                    "unexpected model route"
                );
                match outputs.as_slice() {
                    [] => {
                        let prompt = &request.messages[1].content;
                        let queries = self.0.queries();
                        let query = queries
                            .iter()
                            .find(|query| prompt.contains(query.as_str()))
                            .context("child question drifted")?;
                        calls(vec![tool(
                            "search",
                            "native.web.search",
                            json!({"query":query}),
                        )])
                    }
                    [search] => {
                        let results = search["results"]
                            .as_array()
                            .context("missing search results")?;
                        let urls: Vec<_> = results.iter().map(|result| &result["url"]).collect();
                        if urls.is_empty() {
                            report(&[], false)?
                        } else {
                            calls(vec![tool(
                                "extract",
                                "native.web.fetch",
                                json!({"urls":urls,"max_output_bytes":4096}),
                            )])
                        }
                    }
                    [_, results @ ..] => {
                        if let Some(cursor) = results
                            .last()
                            .and_then(|result| result["next_cursor"].as_str())
                        {
                            calls(vec![tool(
                                &format!("extract-page-{}", results.len()),
                                "native.web.fetch",
                                json!({"cursor":cursor}),
                            )])
                        } else {
                            report(results, false)?
                        }
                    }
                }
            };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: None,
        })
    }
}

#[derive(Debug, Serialize)]
struct Arm {
    concurrency: u32,
    elapsed_ms: u128,
    approval_ms: u128,
    peak_http: usize,
    requests: usize,
    dispatched_web_units: i64,
    reserved: BTreeMap<String, i64>,
    consumed: BTreeMap<String, i64>,
    covered_facts: usize,
    verified_sources: usize,
    final_deliveries: i64,
    resume_attempts: i64,
    config_digest: String,
}

fn digest(value: &impl Serialize) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(value)?)))
}

fn unescape_markdown(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' || !chars.peek().is_some_and(char::is_ascii_punctuation) {
            output.push(ch);
        } else if let Some(literal) = chars.next() {
            output.push(literal);
        }
    }
    output
}

async fn claim(
    store: &SqliteRuntimeStateStore,
    config: &SubagentProfileConfig,
    concurrency: u32,
) -> Result<Option<zen_agent_ports::ChildLease>> {
    store
        .claim_child(ClaimChild {
            worker: uuid::Uuid::new_v4(),
            now: time::OffsetDateTime::now_utc(),
            max_running: concurrency,
            lease_secs: config.lease_secs.try_into()?,
        })
        .await
}

async fn run_arm(case: Arc<Case>, concurrency: u32) -> Result<Arm> {
    let tmp = tempfile::tempdir()?;
    let database =
        format!("sqlite://{}", tmp.path().join("eval.sqlite").display()).replace('\\', "/");
    let store = SqliteRuntimeStateStore::connect(&database).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let stop = CancellationToken::new();
    let guard = stop.clone().drop_guard();
    let provider = Provider {
        case: case.clone(),
        trace: Arc::default(),
    };
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/search", post(search))
                .route("/extract", post(extract))
                .with_state(provider.clone()),
        )
        .with_graceful_shutdown(stop.cancelled_owned())
        .into_future(),
    );
    let mut profile = fixture::http::config(2_097_152).profile().clone();
    profile.research_workflow_enabled = true;
    let web = ValidatedWebConfig::try_from(&profile)?;
    let pool = fixture::RuntimePool::ready();
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        web.clone(),
        pool.clone(),
        &format!("http://{address}"),
    )?);
    let config = SubagentProfileConfig {
        enabled: true,
        research_enabled: true,
        ..Default::default()
    };
    let config_digest = digest(&(
        &profile,
        &config,
        MODEL,
        REQUEST_DELAY_MS,
        "W2-explicit-approve",
    ))?;
    let (builder, _) = RuntimeBuilder::sqlite_defaults()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .with_database_url(database.clone())
        .with_workspace_root(tmp.path().into())
        .with_sqlite_runtime_state_store(store.clone())
        .with_credential_pool(pool.clone())
        .with_web_retrieval_deps(
            RuntimeWebRetrievalDeps::new(web, port, pool).with_immutable_research_fixture(),
        )
        .with_subagents(config.clone())
        .with_in_memory_policy_approval_for_test()
        .await?;
    let app = builder
        .build_with_chat_model(ReplayModel(case.clone()))
        .await?;
    let api = app.session();
    let session_id = api.start_session().await?.session_id;
    let ingress = TrustedIngressContext::local_loopback_control_plane(address, Some(address))?
        .with_web_research_subagents()?;
    let mut db = SqliteConnection::connect(&database).await?;
    let started = Instant::now();
    let approvals =
        async {
            let mut delay = Duration::ZERO;
            for _ in 0..2 {
                let plan_id: String =
                    loop {
                        if let Some(id) = sqlx::query_scalar(
                    "SELECT plan_id FROM delegated_task_plans WHERE state='drafted' LIMIT 1",
                ).fetch_optional(&mut db).await? {
                    break id;
                }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    };
                ensure!(
                    provider.trace.lock().unwrap().requests == 0,
                    "web request before approval"
                );
                let presented = Instant::now();
                app.review_subagent_plan(ReviewDelegatedPlan {
                    plan_id: DelegatedTaskPlanId(uuid::Uuid::parse_str(&plan_id)?),
                    session_id: zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_id)?),
                    owner_id: uuid::Uuid::nil(),
                    decision: DelegatedTaskPlanDecision::Approve,
                    review_reason: "Matched offline W2 approval".into(),
                    now: time::OffsetDateTime::now_utc(),
                })
                .await?;
                delay += presented.elapsed();
            }
            Ok::<_, anyhow::Error>(delay)
        };
    let (parent, approval_delay) = tokio::time::timeout(Duration::from_secs(12), async {
        tokio::try_join!(
            Box::pin(api.submit_prompt_from_ingress(
                SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id: None,
                    prompt_text: case.question.clone(),
                    skill_names: vec![],
                },
                ingress
            )),
            approvals
        )
    })
    .await
    .context("parent approval timed out")??;
    ensure!(
        parent.assistant_text == "Waiting for approved research tasks to finish.",
        "parent skipped the terminal barrier"
    );
    let first = claim(&store, &config, concurrency)
        .await?
        .context("missing first child")?;
    let second = claim(&store, &config, concurrency).await?;
    let stop = CancellationToken::new();
    let states = if let Some(second) = second {
        ensure!(
            concurrency == 2,
            "serial worker claimed two simultaneous children"
        );
        tokio::try_join!(
            Box::pin(app.execute_delegated_child(&store, first, &config, stop.clone())),
            Box::pin(app.execute_delegated_child(&store, second, &config, stop)),
        )?
    } else {
        ensure!(
            concurrency == 1,
            "parallel worker could not claim both children"
        );
        let first =
            Box::pin(app.execute_delegated_child(&store, first, &config, stop.clone())).await?;
        let second = claim(&store, &config, concurrency)
            .await?
            .context("missing serial child")?;
        let second = Box::pin(app.execute_delegated_child(&store, second, &config, stop)).await?;
        (first, second)
    };
    ensure!(
        states == (SubagentState::Completed, SubagentState::Completed),
        "child failures {states:?}"
    );
    let now = time::OffsetDateTime::now_utc();
    store.reconcile_children(now, true, true, false).await?;
    let resume = store
        .claim_research_resume(ClaimResearchResume {
            worker: uuid::Uuid::new_v4(),
            now,
            lease_secs: config.lease_secs.try_into()?,
        })
        .await?
        .context("missing resume")?;
    let final_report =
        Box::pin(app.execute_research_resume(resume, CancellationToken::new())).await?;
    let elapsed = started.elapsed();
    let latest = unescape_markdown(&final_report.assistant_text);
    let findings = latest
        .split_once("\n## ")
        .map_or(latest.as_str(), |(findings, _)| findings);
    let sources = latest
        .split_once("## Sources\n")
        .map_or("", |(_, sources)| sources);
    let expected_sources = case.sources.len();
    let verified_sources = case
        .sources
        .iter()
        .filter(|source| sources.contains(&format!("“{}”", source.passage)))
        .count();
    ensure!(
        verified_sources == expected_sources
            && sources.matches(" · SHA-256 `").count()
                == expected_sources + 2 * usize::from(case.scope_difference)
            && latest.contains("## Sources") == (expected_sources > 0)
            && latest.contains("## Evidence gaps") == (expected_sources == 0)
            && latest.contains("## Conflicting evidence") == case.scope_difference,
        "unexpected verified report {latest}"
    );
    let covered_facts = case
        .required_facts
        .iter()
        .filter(|fact| findings.contains(fact.as_str()))
        .count();
    let final_deliveries: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM runtime_events
        WHERE session_id=? AND event_kind='AssistantTurnCompleted' AND json_extract(payload_json,'$.task_id')=?")
        .bind(&session_id).bind(&final_report.task_id).fetch_one(&mut db).await?;
    let resume_attempts: i64 = sqlx::query_scalar(
        "SELECT attempts FROM subagent_resume_requests
        WHERE root_task_id=? AND state='COMPLETED'",
    )
    .bind(&parent.task_id)
    .fetch_one(&mut db)
    .await?;
    let dispatched_web_units: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(dispatched_units),0)
        FROM research_runs WHERE root_task_id=?",
    )
    .bind(&parent.task_id)
    .fetch_one(&mut db)
    .await?;
    let reservations: Vec<(String, i64, i64)> = sqlx::query_as("SELECT dimension, SUM(reserved), SUM(consumed)
        FROM subagent_budget_reservations WHERE root_task_id=? GROUP BY dimension ORDER BY dimension")
        .bind(&parent.task_id).fetch_all(&mut db).await?;
    let reserved = reservations
        .iter()
        .map(|(dimension, cap, _)| (dimension.clone(), *cap))
        .collect();
    let consumed = reservations
        .into_iter()
        .map(|(dimension, _, used)| (dimension, used))
        .collect();
    let (requests, peak_http) = {
        let trace = provider.trace.lock().unwrap();
        (trace.requests, trace.peak)
    };
    ensure!(
        final_deliveries == 1 && resume_attempts == 1,
        "duplicate or incomplete delivery"
    );
    ensure!(
        requests == 2 + expected_sources.min(2),
        "unexpected provider request count"
    );
    ensure!(
        peak_http == concurrency as usize,
        "unexpected HTTP concurrency {peak_http}"
    );
    drop(guard);
    server.await??;
    Ok(Arm {
        concurrency,
        elapsed_ms: elapsed.as_millis(),
        approval_ms: approval_delay.as_millis(),
        peak_http,
        requests,
        dispatched_web_units,
        reserved,
        consumed,
        covered_facts,
        verified_sources,
        final_deliveries,
        resume_attempts,
        config_digest,
    })
}

#[derive(Serialize)]
struct Pair<'a> {
    case_id: String,
    split: &'a str,
    repeat: usize,
    case_digest: String,
    required_facts: usize,
    serial: Arm,
    parallel: Arm,
}

async fn run_pair(case: Arc<Case>, split: &str, repeat: usize) -> Result<Pair<'_>> {
    let run = |workers| {
        let case = case.clone();
        async move {
            run_arm(case.clone(), workers)
                .await
                .with_context(|| format!("{} with {workers} workers", case.id))
        }
    };
    let (serial, parallel) = if repeat % 2 == 0 {
        let parallel = run(2).await?;
        (run(1).await?, parallel)
    } else {
        (run(1).await?, run(2).await?)
    };
    ensure!(
        serial.config_digest == parallel.config_digest
            && serial.reserved == parallel.reserved
            && serial.consumed == parallel.consumed
            && serial.requests == parallel.requests
            && serial.dispatched_web_units == parallel.dispatched_web_units
            && serial.covered_facts == parallel.covered_facts
            && serial.verified_sources == parallel.verified_sources,
        "unmatched costs or quality in {}: {serial:?} {parallel:?}",
        case.id
    );
    Ok(Pair {
        case_id: case.id.clone(),
        split,
        repeat,
        case_digest: case.fingerprint()?,
        required_facts: case.required_facts.len(),
        serial,
        parallel,
    })
}

fn percentile(values: &[u128], percent: usize) -> u128 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() * percent).div_ceil(100) - 1]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn matched_workers_change_concurrency_and_preserve_cost_and_evidence() -> Result<()> {
    let cases = corpus()?;
    for (id, source_count) in [("ZH02", 2), ("X01", 3), ("EN08", 0)] {
        let (split, case) = cases
            .iter()
            .find(|(_, case)| case.id == id)
            .context("missing smoke case")?;
        let pair = run_pair(case.clone(), split, 1).await?;
        assert_eq!(pair.parallel.covered_facts, pair.required_facts);
        assert_eq!(pair.serial.verified_sources, source_count);
    }
    assert_eq!(percentile(&[12, 3, 9, 6], 50), 6);
    assert_eq!(percentile(&[12, 3, 9, 6], 95), 12);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "run via scripts/run-v0.27.4-research-eval.ps1"]
async fn replay_matched_research_corpus() -> Result<()> {
    let output = PathBuf::from(
        std::env::var_os("ZEN_V0274_RESEARCH_EVAL_OUTPUT").context("missing output")?,
    );
    let revision = std::env::var("ZEN_V0274_RESEARCH_EVAL_REVISION")?;
    let worktree_digest = std::env::var("ZEN_V0274_RESEARCH_EVAL_WORKTREE_DIGEST")?;
    let cases = corpus()?;
    let mut rows = BufWriter::new(fs::File::create(output.join("cases.jsonl"))?);
    let (mut serial, mut parallel, mut approval) = (Vec::new(), Vec::new(), Vec::new());
    let (mut holdout_serial, mut holdout_parallel) = (Vec::new(), Vec::new());
    let (mut required_facts, mut covered_facts, mut verified_sources, mut fixture_requests) =
        (0, 0, 0, 0);
    let mut config_digest = None;
    for repeat in 1..=REPEATS {
        for (split, case) in &cases {
            let pair = run_pair(case.clone(), split, repeat).await?;
            ensure!(
                config_digest.get_or_insert_with(|| pair.serial.config_digest.clone())
                    == &pair.serial.config_digest,
                "config changed during replay"
            );
            serde_json::to_writer(&mut rows, &pair)?;
            writeln!(rows)?;
            rows.flush()?;
            serial.push(pair.serial.elapsed_ms);
            parallel.push(pair.parallel.elapsed_ms);
            if *split == "holdout" {
                holdout_serial.push(pair.serial.elapsed_ms);
                holdout_parallel.push(pair.parallel.elapsed_ms);
            }
            approval.extend([pair.serial.approval_ms, pair.parallel.approval_ms]);
            required_facts += pair.required_facts;
            covered_facts += pair.parallel.covered_facts;
            verified_sources += pair.parallel.verified_sources;
            fixture_requests += pair.serial.requests + pair.parallel.requests;
        }
    }
    let serial_p95 = percentile(&serial, 95);
    let parallel_p95 = percentile(&parallel, 95);
    let improvement = (serial_p95 as f64 - parallel_p95 as f64) * 100.0 / serial_p95 as f64;
    let holdout_serial_p95 = percentile(&holdout_serial, 95);
    let holdout_parallel_p95 = percentile(&holdout_parallel, 95);
    let holdout_improvement = (holdout_serial_p95 as f64 - holdout_parallel_p95 as f64) * 100.0
        / holdout_serial_p95 as f64;
    let passed = improvement >= MIN_P95_IMPROVEMENT && holdout_improvement >= MIN_P95_IMPROVEMENT;
    let fixture_digests = CORPUS
        .into_iter()
        .map(|(split, content)| (split, format!("{:x}", Sha256::digest(content.as_bytes()))))
        .collect::<BTreeMap<_, _>>();
    fs::write(
        output.join("manifest.json"),
        serde_json::to_vec_pretty(&json!({
            "mode":"Replay","revision":revision,"worktree_digest":worktree_digest,
            "model":MODEL,"config_digest":config_digest,"fixture_digests":fixture_digests,
            "sample_count":cases.len(),"repeats":REPEATS,"p95_threshold_percent":MIN_P95_IMPROVEMENT,
            "serial_max_running":1,"parallel_max_running":2,"request_delay_ms":REQUEST_DELAY_MS
        }))?,
    )?;
    fs::write(
        output.join("summary.json"),
        serde_json::to_vec_pretty(&json!({
            "status":if passed { "PASS" } else { "FAIL" },"measured_with":"local scripted fixture",
            "pair_count":serial.len(),"fixture_http_requests":fixture_requests,"external_provider_requests":0,
            "serial_p50_ms":percentile(&serial, 50),"serial_p95_ms":serial_p95,
            "parallel_p50_ms":percentile(&parallel, 50),"parallel_p95_ms":parallel_p95,
            "holdout_serial_p95_ms":holdout_serial_p95,"holdout_parallel_p95_ms":holdout_parallel_p95,
            "holdout_improvement_percent":holdout_improvement,
            "automated_approval_p95_ms":percentile(&approval, 95),"human_approval_samples":0,
            "improvement_percent":improvement,"covered_facts_per_arm":covered_facts,
            "required_facts_per_arm":required_facts,"verified_sources_per_arm":verified_sources,
            "completed_reports_per_arm":serial.len(),"duplicate_final_deliveries":0
        }))?,
    )?;
    ensure!(passed, "fixture p95 improvement was {improvement:.1}% overall and {holdout_improvement:.1}% on holdout");
    Ok(())
}
