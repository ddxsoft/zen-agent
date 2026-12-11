use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use zen_agent_adapters::{TavilyWebRetrieval, ValidatedWebConfig};
use zen_agent_app::RuntimeWebRetrievalDeps;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall,
};
use zen_agent_ports::ChatModelPort;

use support::product_server::OwnedProductService;
#[path = "support/v0221_retrieval.rs"]
mod support;

const MANIFEST: &str = include_str!("fixtures/v0272_research/manifest.json");
const DEV: &str = include_str!("fixtures/v0272_research/dev.json");
const HOLDOUT: &str = include_str!("fixtures/v0272_research/holdout.json");
const SKILL: &str = include_str!("../../../examples/skills/web-research/SKILL.md");

#[derive(Debug, Deserialize)]
struct Source {
    url: String,
    passage: String,
    rights: String,
}

#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    language: String,
    as_of: String,
    question: String,
    no_evidence: bool,
    scope_difference: bool,
    required_facts: Vec<String>,
    sources: Vec<Source>,
}

fn corpus() -> Result<Vec<(&'static str, Case)>> {
    let manifest: Value = serde_json::from_str(MANIFEST)?;
    let mut corpus = Vec::new();
    let mut ids = BTreeSet::new();
    let mut language_counts = BTreeMap::new();
    for (split, input) in [("dev", DEV), ("holdout", HOLDOUT)] {
        let cases: Vec<Case> = serde_json::from_str(input)?;
        anyhow::ensure!(manifest[split] == cases.len(), "corpus split count");
        anyhow::ensure!(
            cases.iter().any(|case| case.no_evidence),
            "expected gaps in {split}"
        );
        for case in cases {
            anyhow::ensure!(
                ids.insert(case.id.clone()),
                "duplicate scenario {}",
                case.id
            );
            anyhow::ensure!(case.as_of == "2026-12-11", "fixture cutoff");
            anyhow::ensure!(
                case.no_evidence == case.sources.is_empty(),
                "evidence flag mismatch"
            );
            anyhow::ensure!(
                case.no_evidence == case.required_facts.is_empty(),
                "required facts mismatch"
            );
            let mut urls = BTreeSet::new();
            for source in &case.sources {
                anyhow::ensure!(
                    source.rights == "authored paraphrase" && !source.passage.is_empty(),
                    "fixture rights"
                );
                let url = zen_agent_adapters::normalize_web_url(&source.url)?;
                anyhow::ensure!(urls.insert(url), "duplicate source");
            }
            if case.scope_difference {
                anyhow::ensure!(urls.len() >= 2, "scope comparison needs independent URLs");
            }
            *language_counts.entry(case.language.clone()).or_insert(0) += 1;
            corpus.push((split, case));
        }
    }
    anyhow::ensure!(corpus.len() == 24, "corpus must have all 24 scenarios");
    anyhow::ensure!(
        manifest["language_counts"] == json!(language_counts),
        "language split"
    );
    Ok(corpus)
}

#[derive(Clone, Default)]
struct ModelTrace {
    steps: usize,
    urls: Vec<String>,
    declared_citations: usize,
    delivered_claims: usize,
    asked_for_conflict: bool,
}

#[derive(Clone)]
struct ReplayModel {
    research: bool,
    compare_scopes: bool,
    trace: Arc<Mutex<ModelTrace>>,
}

impl ReplayModel {
    fn call(step: usize, tool: &str, arguments: Value) -> ChatCompletionOutcome {
        ChatCompletionOutcome::ToolCalls {
            tool_calls: vec![ModelToolCall {
                tool_call_id: format!("case-step-{step}"),
                tool_name: tool.into(),
                arguments_json: arguments.to_string(),
            }],
        }
    }
}

#[async_trait]
impl ChatModelPort for ReplayModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let mut trace = self.trace.lock().unwrap();
        trace.steps += 1;
        let step = trace.steps;
        let outputs: Vec<Value> = request
            .messages
            .iter()
            .filter(|message| message.role == ModelMessageRole::Tool)
            .filter_map(|message| serde_json::from_str(&message.content).ok())
            .collect();
        let outcome = if step == 1 {
            let question = request
                .messages
                .iter()
                .rev()
                .find(|message| message.role == ModelMessageRole::User)
                .context("scenario prompt absent")?
                .content
                .clone();
            let args = if self.research {
                json!({"queries":[question, "primary publication and reporting scope"]})
            } else {
                json!({"query":question})
            };
            Self::call(step, "native.web.search", args)
        } else {
            trace.urls = delivered_urls(&outputs);
            let extracts: Vec<_> = outputs
                .iter()
                .filter(|output| output["pages"].is_array())
                .collect();
            if step == 2 && !trace.urls.is_empty() {
                let count = if self.research {
                    trace.urls.len().min(4)
                } else {
                    1
                };
                Self::call(
                    step,
                    "native.web.fetch",
                    json!({
                        "urls":&trace.urls[..count], "focus":{"query":"Extract the facts and preserve the scope."}
                    }),
                )
            } else if let Some(cursor) = extracts
                .last()
                .and_then(|output| output["next_cursor"].as_str())
            {
                Self::call(step, "native.web.fetch", json!({"cursor":cursor}))
            } else {
                let passages: Vec<_> = extracts
                    .iter()
                    .flat_map(|output| output["pages"].as_array().into_iter().flatten())
                    .filter_map(|page| {
                        Some((
                            page["evidence_id"].as_str(),
                            page["url"].as_str()?,
                            page["content"].as_str()?,
                        ))
                    })
                    .collect();
                trace.delivered_claims = passages.len();
                let content = if self.research {
                    let mut claims = Vec::new();
                    let mut citations = Vec::new();
                    for (index, (id, _, text)) in passages.iter().enumerate() {
                        let id = id.context("research extraction is missing its evidence ID")?;
                        let citation = json!({"evidence_id":id,"start_byte":0,"end_byte":text.len(),"quote":text});
                        citations.push(citation.clone());
                        claims.push(json!({"claim_id":format!("p{index}"),"text":text,"citations":[citation]}));
                    }
                    let conflicts = if self.compare_scopes && citations.len() >= 2 {
                        trace.asked_for_conflict = true;
                        vec![
                            json!({"text":format!("{} {}", passages[0].2, passages[1].2),"citations":&citations[..2]}),
                        ]
                    } else {
                        Vec::new()
                    };
                    trace.declared_citations = citations.len() + 2 * conflicts.len();
                    let gaps = if claims.is_empty() {
                        vec!["Public evidence is insufficient."]
                    } else {
                        Vec::new()
                    };
                    json!({"claims":claims,"conflicts":conflicts,"gaps":gaps}).to_string()
                } else if passages.is_empty() {
                    "Public evidence is insufficient.".to_owned()
                } else {
                    trace.declared_citations = passages.len();
                    passages
                        .iter()
                        .map(|(_, url, text)| format!("{text} <{url}>"))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(content),
                }
            }
        };
        Ok(ChatCompletionResult { outcome })
    }

    fn provider_label(&self) -> String {
        "owned-script".into()
    }

    fn model_label(&self) -> String {
        "v0272-research-replay".into()
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(131_072)
    }
}

fn delivered_urls(outputs: &[Value]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    outputs
        .iter()
        .flat_map(|output| output["results"].as_array().into_iter().flatten())
        .filter_map(|source| zen_agent_adapters::normalize_web_url(source["url"].as_str()?).ok())
        .filter(|url| seen.insert(url.clone()))
        .take(10)
        .collect()
}

/// Black-box view of the research ledger: committed dispatch units and the call
/// counts that the run store increments (one search call per round, one extract
/// batch per initial fetch, one continuation per cursor fetch).
#[derive(Default)]
struct LedgerObservations {
    dispatched_units: u64,
    search_calls: usize,
    extract_batches: usize,
    continuations: usize,
}

async fn drive(
    svc: &OwnedProductService,
    case: &Case,
    research: bool,
) -> Result<(String, String, usize, u128, Option<u64>, LedgerObservations)> {
    let mut approvals = 0;
    let mut wait_ms = 0;
    let skills = if research {
        vec!["web-research".to_owned()]
    } else {
        Vec::new()
    };
    let start = zen_agent_client::submit_prompt_with_skills(
        svc.endpoint.clone(),
        svc.session.clone(),
        case.question.clone(),
        skills,
    )
    .await?;
    for _ in 0..12 {
        let waiting = Instant::now();
        let status = zen_agent_client::get_task_diagnostics(
            svc.endpoint.clone(),
            start.task_id.clone(),
            0,
            100,
        )
        .await?;
        match status.task.lifecycle_state.as_str() {
            "WAITING_APPROVAL" => {
                let approval = status.latest_approval.context("fixture approval missing")?;
                anyhow::ensure!(
                    approval.approval_state == "PENDING",
                    "fixture approval not pending"
                );
                wait_ms += waiting.elapsed().as_millis();
                zen_agent_client::respond_approval(
                    svc.endpoint.clone(),
                    approval.approval_request_id,
                    "approve".into(),
                    "local replay fixture".into(),
                    true,
                )
                .await?;
                approvals += 1;
            }
            "COMPLETED" | "FAILED" | "CANCELED" => {
                let transcript = zen_agent_client::fetch_session_transcript(
                    svc.endpoint.clone(),
                    svc.session.clone(),
                )
                .await?;
                let report = transcript
                    .items
                    .into_iter()
                    .rev()
                    .find(|item| item.source_event_type == "AssistantTurnCompleted")
                    .map(|item| item.text)
                    .unwrap_or_default();
                if case.id == "ZH01" && research && !report.is_empty() {
                    let mut events = zen_agent_client::watch_session_events_stream(
                        svc.endpoint.clone(),
                        svc.session.clone(),
                        0,
                        100,
                    )
                    .await?;
                    let streamed_report =
                        tokio::time::timeout(std::time::Duration::from_secs(5), async {
                            while let Some(event) = events.next_event().await? {
                                if event.event_type == "AssistantTurnCompleted" {
                                    let payload: Value = serde_json::from_str(&event.payload_json)?;
                                    return Ok::<_, anyhow::Error>(
                                        payload["task_id"] == start.task_id
                                            && payload["assistant_text"] == report,
                                    );
                                }
                            }
                            Ok(false)
                        })
                        .await??;
                    anyhow::ensure!(
                        streamed_report,
                        "verified report differs between Personal transcript and event stream"
                    );
                }
                let reported = status
                    .tool_calls
                    .iter()
                    .filter_map(|call| serde_json::from_str::<Value>(&call.output_json).ok())
                    .filter(|output| {
                        output["usage"]["budget_charged_credits"]
                            .as_u64()
                            .unwrap_or(0)
                            > 0
                    })
                    .map(|output| output["usage"]["provider_reported_credits"].as_u64())
                    .sum();
                let mut ledger = LedgerObservations::default();
                for call in &status.tool_calls {
                    if let Ok(output) = serde_json::from_str::<Value>(&call.output_json) {
                        ledger.dispatched_units += output["usage"]["budget_charged_credits"]
                            .as_u64()
                            .unwrap_or(0);
                    }
                    match call.tool_name.as_str() {
                        "native.web.search" => ledger.search_calls += 1,
                        "native.web.fetch" => {
                            // Initial extracts project `dispatched: true`; cursor reads project false.
                            let dispatched = serde_json::from_str::<Value>(&call.output_json)
                                .ok()
                                .and_then(|output| output["dispatched"].as_bool())
                                .unwrap_or(false);
                            if dispatched {
                                ledger.extract_batches += 1;
                            } else {
                                ledger.continuations += 1;
                            }
                        }
                        _ => {}
                    }
                }
                return Ok((
                    status.task.lifecycle_state,
                    report,
                    approvals,
                    wait_ms,
                    reported,
                    ledger,
                ));
            }
            state => anyhow::bail!("unexpected scenario task state {state}"),
        }
    }
    anyhow::bail!("scenario exceeded approval limit")
}

async fn run_case(split: &str, case: &Case, research: bool) -> Result<Value> {
    use support::http::{FixtureResponse, TavilyFixture};
    let root = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(root.path())?;
    let package = layout.skills_dir().join("web-research");
    fs::create_dir_all(&package)?;
    fs::write(package.join("SKILL.md"), SKILL)?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.bind_address = listener.local_addr()?;
    config.workspace_root = root.path().to_path_buf();
    config.database_url =
        format!("sqlite://{}", root.path().join("runtime.sqlite3").display()).replace('\\', "/");
    config.sandbox = None;
    config.approval = None;
    config.web_retrieval = None;
    config.max_model_tool_turns = 10;
    let search = json!({
        "results":case.sources.iter().map(|source| json!({"url":source.url,"title":"Source","content":"Source metadata"}))
            .collect::<Vec<_>>(), "usage":{"credits":1}
    });
    let extract = json!({
        "results":case.sources.iter().take(if research { 4 } else { 1 })
            .map(|source| json!({"url":source.url,"title":"Source","raw_content":source.passage}))
            .collect::<Vec<_>>(),
        "failed_results":[], "usage":{"credits":1}
    });
    let mut responses = vec![FixtureResponse::json(search.clone())];
    if research {
        responses.push(FixtureResponse::json(search));
    }
    if !case.no_evidence {
        responses.push(FixtureResponse::json(extract));
    }
    let http = TavilyFixture::start(responses)?;
    let pool = support::runtime::RuntimePool::ready();
    let mut profile = support::http::config(2097152).profile().clone();
    profile.research_workflow_enabled = true;
    let web_config = ValidatedWebConfig::try_from(&profile)?;
    let port = Arc::new(TavilyWebRetrieval::new_for_fixture(
        web_config.clone(),
        pool.clone(),
        &http.endpoint(),
    )?);
    let trace = Arc::new(Mutex::new(ModelTrace::default()));
    let model = Arc::new(ReplayModel {
        research,
        compare_scopes: case.scope_difference,
        trace: trace.clone(),
    });
    let svc = OwnedProductService::start(
        &config,
        listener,
        Some(RuntimeWebRetrievalDeps::new(web_config, port, pool)),
        model,
    )
    .await?;
    let started = Instant::now();
    let driven = drive(&svc, case, research).await;
    let elapsed_ms = started.elapsed().as_millis();
    let request_count = http.request_count();
    let (usage, _) = zen_agent_app::retrieval_test_support::runtime_web_usage(
        &svc.app,
        &svc.workspace,
        &svc.session,
    );
    // The research ledger row is not readable here: the service owns the WAL file and a
// second connection gets SQLITE_CANTOPEN on Windows. The observations below are the
    // same units and call counts the run store increments, read from the delivered tool
    // calls; store-level reservation accounting is covered by T1.
    svc.stop().await?;
    let (status, report, approvals, wait_ms, reported, ledger, error) = match driven {
        Ok((status, report, approvals, wait_ms, reported, ledger)) => {
            (status, report, approvals, wait_ms, reported, ledger, None)
        }
        Err(error) => (
            "FAILED".into(),
            String::new(),
            0,
            0,
            None,
            LedgerObservations::default(),
            Some(format!("{error:#}")),
        ),
    };
    let trace = trace.lock().unwrap().clone();
    let relevant: BTreeSet<_> = case
        .sources
        .iter()
        .map(|source| zen_agent_adapters::normalize_web_url(&source.url))
        .collect::<Result<_, _>>()?;
    let recalled = trace
        .urls
        .iter()
        .filter(|url| relevant.contains(*url))
        .count();
    let claims_covered = case
        .required_facts
        .iter()
        .filter(|fact| report.contains(fact.as_str()))
        .count();
    let (published_citations, off_scope_citations) = published_sources(&report, &relevant);
    let published_conflict = report.contains("## Conflicting evidence");
    Ok(json!({
        "case_id":case.id, "language":case.language, "split":split, "entry":"personal_grpc",
        "route":"tavily_fixture", "variant":if research {"research"} else {"baseline"},
        "status":status, "failure":error, "recall_at_10":ratio(recalled, relevant.len()),
        "required_facts_covered":claims_covered, "required_facts":case.required_facts.len(),
        "required_fact_coverage":ratio(claims_covered, case.required_facts.len()),
        "claimed_citations":trace.declared_citations, "published_verified_citations":if research {Some(published_citations)} else {None},
        "off_scope_citations":off_scope_citations,
        "citation_provenance_rate":if research {ratio(published_citations, trace.declared_citations)} else {None},
        "claim_support_review":null, "expected_scope_comparison":case.scope_difference,
        "published_scope_comparison":published_conflict, "conflict_draft":trace.asked_for_conflict,
        "no_evidence":case.no_evidence, "no_evidence_false_positive":case.no_evidence && trace.delivered_claims > 0,
        "report_delivered":!report.is_empty(),
        "tavily_conservative_credits":usage.session_used, "provider_reported_credits":reported,
        "session_credit_units":usage.session_used, "provider_requests":{"tavily":request_count},
        "research_dispatched_units":if research {Some(ledger.dispatched_units)} else {None},
        "research_rounds":if research {Some(ledger.search_calls)} else {None},
        "research_extract_batches":if research {Some(ledger.extract_batches)} else {None},
        "research_continuations":if research {Some(ledger.continuations)} else {None},
        "model_steps":trace.steps, "approvals":approvals, "wall_ms":elapsed_ms,
        "approval_wait_ms":wait_ms, "service_ms":elapsed_ms.saturating_sub(wait_ms),
    }))
}

fn published_sources(report: &str, relevant: &BTreeSet<String>) -> (usize, usize) {
    let Some((_, appendix)) = report.split_once("\n## Sources\n") else {
        return (0, 0);
    };
    let sources = appendix.lines().filter_map(|line| {
        let (index, source) = line.split_once(". <")?;
        index.parse::<usize>().ok()?;
        let (url, details) = source.split_once("> · ")?;
        let (_, digest) = details.split_once(" · SHA-256 `")?;
        let digest = digest.strip_suffix('`')?;
        (digest.len() == 64 && digest.bytes().all(|value| value.is_ascii_hexdigit())).then_some(url)
    });
    let mut total = 0;
    let mut off_scope = 0;
    for url in sources {
        total += 1;
        off_scope += usize::from(!relevant.contains(url));
    }
    (total, off_scope)
}

fn ratio(numerator: usize, denominator: usize) -> Option<f64> {
    (denominator != 0).then(|| numerator as f64 / denominator as f64)
}

fn mean(rows: &[&Value], key: &str) -> Option<f64> {
    let values: Vec<_> = rows
        .iter()
        .filter_map(|value| value[key].as_f64())
        .collect();
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn percentile(rows: &[&Value], key: &str, percentile: usize) -> Option<u64> {
    let mut values: Vec<_> = rows
        .iter()
        .filter_map(|value| value[key].as_u64())
        .collect();
    values.sort_unstable();
    let index = (values.len() * percentile).div_ceil(100).saturating_sub(1);
    values.get(index).copied()
}

fn summarize(rows: &[&Value]) -> Value {
    let count = |key: &str| rows.iter().filter(|row| row[key] == true).count();
    let scope_matches = rows
        .iter()
        .filter(|row| {
            row["expected_scope_comparison"] == true && row["published_scope_comparison"] == true
        })
        .count();
    let completed = rows
        .iter()
        .filter(|row| row["status"] == "COMPLETED")
        .count();
    json!({
        "count":rows.len(), "completed":completed, "failed":rows.len()-completed,
        "macro_recall_at_10":mean(rows,"recall_at_10"),
        "macro_required_fact_coverage":mean(rows,"required_fact_coverage"),
        "macro_citation_provenance":mean(rows,"citation_provenance_rate"),
        "credits_total":rows.iter().filter_map(|row| row["tavily_conservative_credits"].as_u64()).sum::<u64>(),
        "paid_use":false, "manual_support_rate":null,
        "scope_comparison_precision":ratio(scope_matches,count("published_scope_comparison")),
        "scope_comparison_recall":ratio(scope_matches,count("expected_scope_comparison")),
        "no_evidence":count("no_evidence"), "no_evidence_false_positives":count("no_evidence_false_positive"),
        "service_p50_ms":percentile(rows,"service_ms",50), "service_p95_ms":percentile(rows,"service_ms",95),
        "wall_p50_ms":percentile(rows,"wall_ms",50), "wall_p95_ms":percentile(rows,"wall_ms",95),
        "approval_p50_ms":percentile(rows,"approval_wait_ms",50), "approval_p95_ms":percentile(rows,"approval_wait_ms",95),
    })
}

#[test]
fn corpus_and_scoring_require_actual_denominators() -> Result<()> {
    corpus()?;
    assert_eq!(ratio(0, 0), None);
    let outputs = [
        json!({"results":[{"url":"https://example.com"},{"url":"https://example.com/"}]}),
        json!({"results":[{"url":"https://other.example.com/"}]}),
    ];
    assert_eq!(
        delivered_urls(&outputs),
        ["https://example.com/", "https://other.example.com/"]
    );
    let only_failure = json!({"status":"FAILED", "tavily_conservative_credits":2, "service_ms":5});
    let summary = summarize(&[&only_failure]);
    assert_eq!(summary["failed"], 1);
    assert_eq!(summary["credits_total"], 2);
    assert!(summary["macro_citation_provenance"].is_null());
    Ok(())
}

#[tokio::test]
#[ignore = "run through scripts/run-v0.27.2-research-eval.ps1"]
async fn replay_web_research_corpus() -> Result<()> {
    let out = PathBuf::from(
        std::env::var_os("ZEN_V0272_RESEARCH_EVAL_OUTPUT").context("missing output path")?,
    );
    let mut rows = Vec::new();
    for (split, case) in corpus()? {
        for research in [false, true] {
            match run_case(split, &case, research).await {
                Ok(result) => rows.push(result),
                Err(error) => rows.push(json!({
                    "case_id":case.id,"language":case.language,"split":split,
                    "variant":if research {"research"} else {"baseline"},
                    "status":"FAILED", "failure":format!("{error:#}"), "tavily_conservative_credits":null,
                })),
            }
        }
    }
    let mut groups = BTreeMap::new();
    for variant in ["baseline", "research"] {
        for language in ["all", "zh", "en", "cross"] {
            let matched: Vec<_> = rows
                .iter()
                .filter(|row| {
                    row["variant"] == variant && (language == "all" || row["language"] == language)
                })
                .collect();
            groups.insert(format!("{variant}/{language}"), summarize(&matched));
        }
    }
    let complete = rows.iter().all(|row| {
        row["status"] == "COMPLETED"
            && row["report_delivered"] == true
            && row["session_credit_units"]
                .as_u64()
                .is_some_and(|units| units <= 8)
            && row["model_steps"].as_u64().is_some_and(|steps| steps <= 10)
            && (row["variant"] != "research"
                || (row["research_dispatched_units"]
                    .as_u64()
                    .is_some_and(|units| units <= 8)
                    && row["research_rounds"]
                        .as_u64()
                        .is_some_and(|rounds| rounds <= 2)
                    && row["research_extract_batches"]
                        .as_u64()
                        .is_some_and(|batches| batches <= 2)
                    && row["research_continuations"]
                        .as_u64()
                        .is_some_and(|continuations| continuations <= 4)))
            && (row["variant"] != "research"
                || row["claimed_citations"] == row["published_verified_citations"])
            && row["off_scope_citations"] == 0
            && row["no_evidence_false_positive"] == false
    });
    let file = |name: &str| out.join(name);
    let digest = |data: &str| format!("{:x}", Sha256::digest(data.as_bytes()));
    fs::write(
        file("manifest.json"),
        serde_json::to_vec_pretty(&json!({
            "mode":"Replay","model":"deterministic replay script","sample_count":24,"run_count":48,
            "revision":std::env::var("ZEN_V0272_RESEARCH_EVAL_REVISION").ok(),
            "worktree_digest":std::env::var("ZEN_V0272_RESEARCH_EVAL_WORKTREE_DIGEST").ok(),
            "fixture_digests":{"manifest":digest(MANIFEST),"dev":digest(DEV),"holdout":digest(HOLDOUT)},
        "config_digest":digest("Tavily/fixture/max_units=8/model_steps=10/context_units=131072/approval=per_call"),
            "observation":"Loopback provider and scripted model. Human factual support and real costs are unmeasured."
        }))?,
    )?;
    fs::write(
        file("cases.jsonl"),
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )?;
    fs::write(
        file("summary.json"),
        serde_json::to_vec_pretty(&json!({
            "status":if complete {"PASSED"} else {"FAILED"}, "groups":groups,
            "real_quality":"BLOCKED", "holdout_use":"deterministic regression"
        }))?,
    )?;
    anyhow::ensure!(
        complete,
        "one or more fixture episodes failed; inspect cases.jsonl"
    );
    Ok(())
}
