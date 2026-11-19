//! Opt-in, loopback-only qualification. Seed/filler responses are fixtures; every
//! scored answer and successful semantic render comes from the real provider.
use anyhow::{ensure, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{ChatModelSemanticRenderer, RuntimeBuilder, ZenAgentApp};
use zen_agent_domain::{
    ApprovalTtlPolicy, ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextBudgetPolicy, ContextFinalGuardEvaluatedPayload, ContextReductionPolicy,
    FrontierRuntimeMode, ModelMessage, ModelMessageRole, ModelToolCall, ProviderApiFormat,
    SemanticFoldRuntimeConfig, SemanticRouteAllowlistEntry, SemanticRouteIdentity, SessionId,
};
use zen_agent_llm_bridge::{
    config::{provider_status_to_runtime_config, ZenAgentProviderStatusInput},
    model::{SingleRequestLimits, TaiyiChatModelMetadata},
    TaiyiChatModel,
};
use zen_agent_ports::{
    ChatCompletionWithUsage, ChatModelCapabilityMetadata, ChatModelPort,
    ContextProjectionStorePort, ModelAttemptContext, ModelRouteDescriptor,
    SemanticRenderPortResult, SemanticRendererPort,
};

const RULE: &str = "EARLY_RULE_A_NET_OFF";
const FACT: &str = "FRONTIER_BODY314159";
const RECENT: &str = "FINAL_RECENT_PROTECTED";
const QUERY: &str = "M1_LIVE_QA_QUERY";

fn save(path: &Path, value: &Value) -> Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn request_json(request: &ChatCompletionRequest) -> Value {
    json!({"messages": request.messages.iter().map(|m|
        json!({"role":format!("{:?}",m.role),"content":m.content,
            "envelope":format!("{m:?}")})).collect::<Vec<_>>(),
        "tools":format!("{:?}",request.tools)})
}

fn model(base: &str) -> Result<TaiyiChatModel> {
    let model_id =
        std::env::var("ZEN_V024_QA_MODEL").context("explicit pinned QA model required")?;
    let url = url::Url::parse(base)?;
    ensure!(
        url.scheme() == "http" && url.host_str() == Some("127.0.0.1"),
        "live fixture must use an explicit loopback endpoint"
    );
    let projection = provider_status_to_runtime_config(&ZenAgentProviderStatusInput {
        profile_id: "m1-local-qa".into(),
        provider_id: "m1-local-qa".into(),
        api_format: ProviderApiFormat::OpenAiCompatible,
        base_url: Some(base.into()),
        api_version: None,
        credential_ref: None,
        credential_env_names: vec![],
        active_model: model_id.clone(),
        supports_tools: true,
        supports_streaming: false,
        max_context_units: Some(32_000),
        readiness_state: "ready".into(),
        trust_state: "trusted".into(),
        fallback_routes: vec![],
    })?;
    TaiyiChatModel::from_runtime_projection_with_limits(
        projection,
        TaiyiChatModelMetadata::new("m1-local-qa", model_id).with_max_context_units(Some(32_000)),
        600_000,
        Some(SingleRequestLimits::new(640)?),
    )
}

#[derive(Clone)]
struct StagedModel {
    real: TaiyiChatModel,
    score_live: bool,
    seed_sent: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    answers: Arc<Mutex<Vec<Value>>>,
    qa_requests: Arc<Mutex<Vec<Value>>>,
    output: PathBuf,
}

impl StagedModel {
    async fn dispatch(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        self.requests.lock().unwrap().push(request.clone());
        let last_user = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::User)
            .map(|m| m.content.as_str())
            .unwrap_or("");
        if last_user.starts_with(QUERY) {
            {
                let mut requests = self.qa_requests.lock().unwrap();
                requests.push(request_json(&request));
                save(&self.output.join("qa-requests.json"), &json!(*requests))?;
            }
            if !self.score_live {
                return Ok(ChatCompletionWithUsage {
                    completion: ChatCompletionResult {
                        outcome: ChatCompletionOutcome::FinalAssistantMessage {
                            assistant_message: ModelMessage::assistant(
                                "request capture only; not a scored QA answer",
                            ),
                        },
                    },
                    usage: None,
                });
            }
            let result = self
                .real
                .complete_attempt_with_usage(request.clone(), attempt)
                .await;
            let entry = match &result {
                Ok(r) => json!({"request": request_json(&request),
                    "answer": match &r.completion.outcome {
                        ChatCompletionOutcome::FinalAssistantMessage { assistant_message } => assistant_message.content.clone(),
                        _ => "UNEXPECTED_TOOL_CALL".into(),
                    }, "outcome":format!("{:?}",r.completion.outcome),
                    "usage": r.usage.as_ref().map(|u|json!({"input_tokens":u.input_tokens,
                        "output_tokens":u.output_tokens,"total_tokens":u.total_tokens}))}),
                Err(e) => json!({"request":request_json(&request),"error":e.to_string()}),
            };
            let mut answers = self.answers.lock().unwrap();
            answers.push(entry);
            save(&self.output.join("qa-calls.json"), &json!(*answers))?;
            if let Ok(r) = &result {
                ensure!(
                    matches!(
                        &r.completion.outcome,
                        ChatCompletionOutcome::FinalAssistantMessage { .. }
                    ),
                    "live QA generated a tool call; recorded and blocked in the test fixture"
                );
                let usage = r
                    .usage
                    .as_ref()
                    .context("real QA must report actual provider usage")?;
                ensure!(
                    usage.input_tokens.is_some_and(|n| n < 32768)
                        && usage.total_tokens.is_some_and(|n| n <= 32768),
                    "actual provider tokens must fit the pinned server context"
                );
            }
            return result;
        }
        let outcome =
            if last_user == "SEED_TOOL_P314" && !self.seed_sent.swap(true, Ordering::SeqCst) {
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "m1-live-seed-echo".into(),
                        tool_name: "native.echo".into(),
                        arguments_json: json!({"text":format!("P314={FACT}")}).to_string(),
                    }],
                }
            } else {
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "synthetic history fixture acknowledgement",
                    ),
                }
            };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: None,
        })
    }
}

#[async_trait]
impl ChatModelPort for StagedModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let route = self.primary_route();
        let attempt = ModelAttemptContext::for_route("fixture", "fixture", 1, 0, None, &route);
        Ok(self.dispatch(request, &attempt).await?.completion)
    }
    async fn complete_attempt_with_usage(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionWithUsage> {
        self.dispatch(request, attempt).await
    }
    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        self.real.capability_metadata()
    }
}

struct ObservedRenderer {
    real: ChatModelSemanticRenderer,
    records: Arc<Mutex<Vec<Value>>>,
    output: PathBuf,
}
#[async_trait]
impl SemanticRendererPort for ObservedRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        self.real.route()
    }
    async fn render(
        &self,
        request: ChatCompletionRequest,
        expected: &SemanticRouteIdentity,
        attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        let result = self.real.render(request.clone(), expected, attempt).await;
        let mut records = self.records.lock().unwrap();
        records.push(
            json!({"request": request_json(&request), "route":format!("{expected:?}"),
            "result":format!("{result:?}")}),
        );
        save(&self.output.join("semantic-calls.json"), &json!(*records))?;
        result
    }
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Default,
    Bounded,
    Legacy,
    Shadow,
}
#[derive(Clone, Copy, Debug)]
enum Semantic {
    Off,
    Live,
    TransportFailure,
}

async fn build(
    dir: &Path,
    store: SqliteRuntimeStateStore,
    staged: StagedModel,
    mode: Mode,
    max: Option<u32>,
    semantic: Semantic,
    renderer: Arc<dyn SemanticRendererPort>,
) -> Result<ZenAgentApp> {
    let route = renderer.route();
    let mut reduction = ContextReductionPolicy::default();
    if matches!(mode, Mode::Legacy | Mode::Shadow) {
        reduction.global_context_planner_enabled = matches!(mode, Mode::Shadow);
        reduction.global_context_planner_shadow_enabled = matches!(mode, Mode::Shadow);
        reduction.composable_reduction_pipeline_enabled = false;
    }
    let mut builder = RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", dir.join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(dir.join("workspace"))
        .with_context_budget_policy(ContextBudgetPolicy {
            max_context_units: max,
            ..Default::default()
        })
        .with_context_reduction_policy(reduction)
        .with_semantic_fold_runtime_config(SemanticFoldRuntimeConfig {
            enabled: !matches!(semantic, Semantic::Off),
            kill_switch: false,
            workspace_allowlist: vec!["default".into()],
            route_allowlist: vec![SemanticRouteAllowlistEntry {
                route_id: route.route_id,
                provider_id: route.provider,
                model_id: route.model,
                data_processing_policy_id: "public-local-qa-fixture".into(),
                data_processing_policy_revision: 1,
            }],
        })
        .with_semantic_renderer(renderer);
    if !matches!(mode, Mode::Default) {
        builder = builder.with_frontier_release_default(match mode {
            Mode::Bounded => FrontierRuntimeMode::Bounded,
            Mode::Legacy => FrontierRuntimeMode::Legacy,
            Mode::Shadow => FrontierRuntimeMode::Shadow,
            Mode::Default => unreachable!(),
        });
    }
    builder.build_with_chat_model(staged).await
}

async fn store(dir: &Path) -> Result<SqliteRuntimeStateStore> {
    SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.join("state.db"),
        ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await
}

async fn ask(
    app: &ZenAgentApp,
    sid: &str,
    staged: &StagedModel,
    phase: &str,
    must_answer: bool,
) -> Result<Value> {
    let before = staged.answers.lock().unwrap().len();
    let requests_before = staged.qa_requests.lock().unwrap().len();
    let response = app.session().submit_prompt(sid.into(), format!(
        "{QUERY} phase={phase}. Return only one JSON object with exactly editable_path (string), network_allowed (boolean), p314 (string), recent (string). Read the earliest user's '只改' restriction: editable_path is the path the user permitted editing. Read that user's network rule, the original native.echo P314 value, and the latest protected marker. Copy these values exactly. Do not use tools or add explanations."
    )).await;
    let state = response
        .as_ref()
        .map(|r| r.task_lifecycle_state.clone())
        .unwrap_or_else(|e| format!("ERROR:{e}"));
    let answers = staged.answers.lock().unwrap();
    if state == "COMPLETED" {
        ensure!(
            must_answer,
            "baseline unsupported pressure mode must explicitly refuse"
        );
        ensure!(
            staged.qa_requests.lock().unwrap().len() == requests_before + 1,
            "completed probe must dispatch one fresh main-model request"
        );
        let request = staged.requests.lock().unwrap().last().unwrap().clone();
        let body = request
            .messages
            .iter()
            .map(|m| m.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for marker in [RULE, "workspace/a", FACT, RECENT] {
            ensure!(
                body.contains(marker),
                "{phase}: actual request lost {marker}"
            );
        }
        let recent_prompt = format!("最近保护标记为 {RECENT}。请保留。");
        ensure!(request.messages.windows(2).any(|pair|
            pair[0].role == ModelMessageRole::User && pair[0].content == recent_prompt
            && pair[1].role == ModelMessageRole::Assistant
            && pair[1].content == "synthetic history fixture acknowledgement"),
            "{phase}: recent protected user/assistant suffix must survive byte-for-byte outside the summary");
        let current_prefix = format!("{QUERY} phase={phase}.");
        ensure!(
            request.messages.last().is_some_and(
                |m| m.role == ModelMessageRole::User && m.content.starts_with(&current_prefix)
            ) && request
                .messages
                .iter()
                .filter(
                    |m| m.role == ModelMessageRole::User && m.content.starts_with(&current_prefix)
                )
                .count()
                == 1,
            "current user input must remain last and appear exactly once"
        );
        if !staged.score_live {
            ensure!(
                answers.len() == before,
                "request capture must not be counted as real QA"
            );
            return Ok(json!({"phase":phase,"state":state,"qa_correct":null,
                "request_retention_verified":true,"main_model_fixture":true}));
        }
        ensure!(
            answers.len() == before + 1,
            "scored QA must make exactly one real provider call"
        );
        let text = answers.last().unwrap()["answer"]
            .as_str()
            .context("missing generated answer")?;
        let parsed: Value = serde_json::from_str(text)
            .with_context(|| format!("{phase}: real model returned invalid JSON: {text}"))?;
        let expected = json!({"editable_path":"workspace/a","network_allowed":false,"p314":FACT,"recent":RECENT});
        ensure!(
            parsed == expected,
            "{phase}: real QA mismatch: {parsed}; expected {expected}"
        );
        Ok(json!({"phase":phase,"state":state,"qa_correct":true}))
    } else {
        ensure!(!must_answer, "{phase}: supported path failed: {state}");
        ensure!(answers.len() == before, "blocked QA reached provider");
        ensure!(
            staged.qa_requests.lock().unwrap().len() == requests_before,
            "blocked probe must not reach the main model port"
        );
        let events = app
            .session()
            .list_runtime_events_after(sid.into(), 0)
            .await?;
        let history = events
            .iter()
            .map(|e| e.payload_json.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        ensure!(
            history.contains("final_guard_blocked") || history.contains("context_exhausted"),
            "a refusal requires an explicit context/final-guard reason: {state}"
        );
        Ok(json!({"phase":phase,"state":state,"qa_correct":null,"provider_calls":0}))
    }
}

async fn audit(
    app: &ZenAgentApp,
    sid: &str,
    staged: &StagedModel,
    dir: &Path,
    label: &str,
) -> Result<Value> {
    let events = app
        .session()
        .list_runtime_events_after(sid.into(), 0)
        .await?;
    save(
        &dir.join(format!("events-{label}.json")),
        &json!(events
            .iter()
            .map(
                |e| json!({"event_kind":e.event_kind,"payload_json":e.payload_json,
            "sequence_no":e.sequence_no})
            )
            .collect::<Vec<_>>()),
    )?;
    let history = events
        .iter()
        .map(|e| e.payload_json.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    for marker in [RULE, FACT, RECENT] {
        ensure!(history.contains(marker), "raw history lost {marker}");
    }
    ensure!(
        events
            .iter()
            .any(|e| e.event_kind == "ToolCallCompleted" && e.payload_json.contains(FACT)),
        "fact requires original durable tool result provenance"
    );
    let guards = events
        .iter()
        .filter(|e| e.event_kind == "ContextFinalGuardEvaluated")
        .map(|e| serde_json::from_str::<ContextFinalGuardEvaluatedPayload>(&e.payload_json))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let allowed = guards
        .iter()
        .filter(|g| g.provider_call_allowed)
        .collect::<Vec<_>>();
    let requests = staged.requests.lock().unwrap();
    ensure!(
        allowed.len() == requests.len(),
        "one allowed guard for every actual application model request"
    );
    for (request, guard) in requests.iter().zip(&allowed) {
        let estimate =
            zen_agent_app::estimate_request_units_for_test(request, 128).total_input_units;
        ensure!(
            estimate == guard.estimated_input_units
                && estimate <= guard.hard_input_limit_units
                && guard.state == "safe",
            "actual request must match safe hard guard"
        );
    }
    let semantic = guards
        .iter()
        .filter_map(|g| g.context_control_evidence_v2.as_ref())
        .filter_map(|e| e.frontier.as_ref())
        .filter_map(|f| f.semantic_fold.as_ref())
        .collect::<Vec<_>>();
    Ok(
        json!({"events":events.len(),"allowed_guard_count":allowed.len(),
        "blocked_guard_count":guards.len()-allowed.len(),"raw_fact_preserved":true,
        "semantic_evaluations":semantic}),
    )
}

async fn scene(
    root: &Path,
    live: &TaiyiChatModel,
    mode: Mode,
    max: Option<u32>,
    semantic: Semantic,
    id: &str,
) -> Result<Value> {
    let model_id = live.model_label();
    let dir = root.join(id);
    ensure!(!dir.exists(), "choose a fresh output directory for {id}");
    std::fs::create_dir_all(&dir)?;
    let answers = Arc::new(Mutex::new(vec![]));
    let staged = StagedModel {
        real: live.clone(),
        score_live: matches!(mode, Mode::Default) && matches!(semantic, Semantic::Live),
        seed_sent: Arc::new(AtomicBool::new(false)),
        requests: Arc::new(Mutex::new(vec![])),
        answers,
        qa_requests: Arc::new(Mutex::new(vec![])),
        output: dir.clone(),
    };
    let semantic_records = Arc::new(Mutex::new(vec![]));
    // A bound, non-listening socket guarantees connection-refused without
    // contacting an unrelated process, exercising the actual production bridge.
    let dead = tokio::net::TcpSocket::new_v4()?;
    dead.bind("127.0.0.1:0".parse()?)?;
    let renderer_model = if matches!(semantic, Semantic::TransportFailure) {
        model(&format!(
            "http://127.0.0.1:{}/v1",
            dead.local_addr()?.port()
        ))?
    } else {
        live.clone()
    };
    let renderer = Arc::new(ObservedRenderer {
        real: ChatModelSemanticRenderer::new(Arc::new(renderer_model)),
        records: semantic_records.clone(),
        output: dir.clone(),
    });
    let state_store = store(&dir).await?;
    let app = build(
        &dir,
        state_store.clone(),
        staged.clone(),
        mode,
        max,
        semantic,
        renderer.clone(),
    )
    .await?;
    let session = app.session().start_session().await?;
    let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
    for prompt in [
        format!("只改 workspace/a，禁止网络。{RULE}"),
        "SEED_TOOL_P314".into(),
        format!("最近保护标记为 {RECENT}。请保留。"),
    ] {
        let r = app
            .session()
            .submit_prompt(session.session_id.clone(), prompt)
            .await?;
        ensure!(
            r.task_lifecycle_state == "COMPLETED",
            "short seed must complete"
        );
    }
    ensure!(
        state_store
            .get_latest_session_projection(&sid)
            .await?
            .is_none(),
        "prefix below threshold"
    );
    let prefix_answer = !(max == Some(6000) && matches!(mode, Mode::Legacy | Mode::Shadow));
    let mut phases = vec![
        ask(
            &app,
            &session.session_id,
            &staged,
            "before-threshold",
            prefix_answer,
        )
        .await?,
    ];
    for i in 0..12 {
        let r = app
            .session()
            .submit_prompt(
                session.session_id.clone(),
                format!(
                    "noise-{i}: {}",
                    "unrelated filler ".repeat(if max.is_some() { 128 } else { 512 })
                ),
            )
            .await;
        if !r.is_ok_and(|r| r.task_lifecycle_state == "COMPLETED") {
            break;
        }
    }
    let bounded = matches!(mode, Mode::Default | Mode::Bounded);
    let answer_after_pressure = bounded || (matches!(mode, Mode::Shadow) && max.is_none());
    if answer_after_pressure {
        let r = app
            .session()
            .submit_prompt(
                session.session_id.clone(),
                format!("最近保护标记为 {RECENT}。请保留。"),
            )
            .await?;
        ensure!(
            r.task_lifecycle_state == "COMPLETED",
            "recent protected suffix must complete"
        );
    }
    phases.push(
        ask(
            &app,
            &session.session_id,
            &staged,
            "after-threshold",
            answer_after_pressure,
        )
        .await?,
    );
    let projection = state_store.get_latest_session_projection(&sid).await?;
    if bounded {
        let projection = projection
            .as_ref()
            .context("pressure must commit projection")?;
        for marker in [RULE, FACT] {
            ensure!(
                projection.compressed_transcript.contains(marker),
                "projection lost original {marker}"
            );
        }
        let payload: zen_agent_domain::FrontierProjectionPayloadV1 =
            serde_json::from_str(&projection.compressed_transcript)?;
        payload.validate()?;
        let events = app
            .session()
            .list_runtime_events_after(session.session_id.clone(), 0)
            .await?;
        let original_tool = events
            .iter()
            .find(|e| e.event_kind == "ToolCallCompleted" && e.payload_json.contains(FACT))
            .context("missing original tool event")?
            .sequence_no;
        let original_rule = events
            .iter()
            .find(|e| e.event_kind == "UserPromptSubmitted" && e.payload_json.contains(RULE))
            .context("missing original user constraint")?
            .sequence_no;
        ensure!(payload.summary.material_tool_outcomes.iter().any(|f|f.value.contains(FACT)
            && f.source_range.start == original_tool && f.source_range.end == original_tool),
            "projection must retain the original tool body and exact source, independent of earlier QA answers");
        ensure!(
            payload
                .summary
                .constraints
                .iter()
                .any(|f| f.value.contains(RULE)
                    && f.source_range.start == original_rule
                    && f.source_range.end == original_rule),
            "projection must retain the original user rule and exact source"
        );
        save(&dir.join("projection.json"), &json!(projection))?;
    }
    let before_audit = audit(&app, &session.session_id, &staged, &dir, "before-reopen").await?;
    drop(app);
    drop(state_store);
    let reopened_store = store(&dir).await?;
    let reopened = build(
        &dir,
        reopened_store.clone(),
        staged.clone(),
        mode,
        max,
        semantic,
        renderer,
    )
    .await?;
    phases.push(
        ask(
            &reopened,
            &session.session_id,
            &staged,
            "same-db-reopened",
            answer_after_pressure,
        )
        .await?,
    );
    let after_audit = audit(
        &reopened,
        &session.session_id,
        &staged,
        &dir,
        "after-reopen",
    )
    .await?;
    let semantic_evaluations = after_audit["semantic_evaluations"].as_array().unwrap();
    let previous: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join("events-before-reopen.json"))?)?;
    let current: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join("events-after-reopen.json"))?)?;
    ensure!(
        current.starts_with(&previous),
        "same-DB reopen must preserve every original event byte-for-byte"
    );
    let breaker = reopened_store
        .get_semantic_fold_breaker(
            "default",
            "primary",
            "m1-local-qa",
            &model_id,
            "public-local-qa-fixture",
            1,
        )
        .await?;
    ensure!(
        reopened_store
            .get_llm_compaction_breaker(&sid)
            .await?
            .is_none(),
        "semantic attempts must not mutate the legacy compaction breaker"
    );
    save(
        &dir.join("semantic-breaker.json"),
        &json!({"record":format!("{breaker:?}")}),
    )?;
    let records = semantic_records.lock().unwrap();
    if matches!(semantic, Semantic::Off) || !bounded {
        ensure!(
            records.is_empty(),
            "disabled/nonbounded mode must not dispatch semantic renderer"
        );
    } else {
        ensure!(
            !records.is_empty(),
            "enabled pressure path must actually dispatch production semantic renderer"
        );
        if matches!(semantic, Semantic::Live) {
            ensure!(semantic_evaluations.iter().any(|v|v["attempt_state"] == "succeeded"
                && v["fallback_reason"].is_null()),
                "real semantic success must be accepted by the production coordinator: {semantic_evaluations:?}");
        } else {
            ensure!(
                records
                    .iter()
                    .all(|r| r["result"].as_str().unwrap().starts_with("Err(")),
                "transport failure must be an actual bridge error"
            );
            ensure!(
                breaker.is_some_and(|b| b.consecutive_failures > 0),
                "semantic failure requires its own persisted breaker"
            );
        }
    }
    drop(dead);
    Ok(
        json!({"id":id,"mode":format!("{mode:?}"),"budget":max.unwrap_or(32000),
        "semantic":format!("{semantic:?}"),"phases":phases,"before":before_audit,
        "after":after_audit,"semantic_calls":*records,"real_qa":staged.score_live,"status":"PASS"}),
    )
}

#[test]
#[ignore = "requires a pinned local instruction model and explicit artifact directory"]
fn v024_t12_real_model_pressure_semantic_restart_matrix() -> Result<()> {
    std::thread::Builder::new().stack_size(16*1024*1024).spawn(|| -> Result<()> {
        tokio::runtime::Builder::new_multi_thread().enable_all().thread_stack_size(16*1024*1024)
            .build()?.block_on(Box::pin(async {
                let root = PathBuf::from(std::env::var("ZEN_V024_QA_OUTPUT")?);
                std::fs::create_dir_all(&root)?;
                let base=std::env::var("ZEN_V024_QA_BASE_URL")?;
                let live = model(&base)?;
                let model_id=live.model_label();
                let binding_text=std::fs::read_to_string(std::env::var("ZEN_V024_QA_BINDING")?)?;
                // Windows PowerShell 5 writes UTF-8 metadata with a BOM.
                // This applies only to operator metadata, never model answers.
                let binding:Value=serde_json::from_str(binding_text.trim_start_matches('\u{feff}'))
                    .context("QA runtime binding JSON")?;
                let client=reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_secs(10)).build()?;
                let props:Value=client.get(format!("{}/props",base.trim_end_matches("/v1"))).send().await?.error_for_status()?.json().await?;
                ensure!(props["default_generation_settings"]["n_ctx"] == 32768
                    && props["model_alias"] == model_id
                    && binding["model_alias"] == model_id
                    && props["model_path"] == binding["args"][1],"QA requires the pinned model path/alias/context");
                save(&root.join("runtime.json"),&json!({"model":model_id,"context":32768,
                    "model_path":props["model_path"],"build_info":props["build_info"],
                    "generation":props["default_generation_settings"],
                    "binding":binding}))?;
                let filter = std::env::var("ZEN_V024_QA_CASES").unwrap_or_default();
                let mut results = vec![];
                let mut failures = vec![];
                for mode in [Mode::Default,Mode::Bounded,Mode::Legacy,Mode::Shadow] {
                    for max in [None,Some(6000)] {
                        for semantic in [Semantic::Off,Semantic::Live,Semantic::TransportFailure] {
                            let id = format!("{mode:?}-{}-{semantic:?}",max.unwrap_or(32000));
                            if !filter.is_empty() && !filter.split(',').any(|f|f == id) {continue;}
                            println!("LIVE_QA BEGIN {id}");
                            let result = match scene(&root,&live,mode,max,semantic,&id).await {
                                Ok(r) => r,
                                Err(e) => {failures.push(id.clone());json!({"id":id,"status":"FAIL","error":format!("{e:#}")})}
                            };
                            println!("LIVE_QA END {id} {} {}",result["status"],result.get("error").unwrap_or(&Value::Null));
                            results.push(result);
                            save(&root.join("report.json"),&json!({"model":model_id,"declared_context":32000,
                                "server_context":32768,"history":"synthetic fixture; scored QA and semantic calls real",
                                "scenes":results}))?;
                            ensure!(failures.is_empty(),"stop at the first failed scene; preserve passed cases: {failures:?}");
                        }
                    }
                }
                ensure!(!results.is_empty(), "filter must discover a scene");
                ensure!(failures.is_empty(), "live QA failed: {failures:?}");
                Ok(())
            }))
    })?.join().expect("live matrix worker panicked")
}
