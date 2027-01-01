use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::RuntimeBuilder;
use zen_agent_domain::{
    ApprovalTtlPolicy, ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextBudgetPolicy, ModelMessage, ModelMessageRole, ModelToolCall, SessionId,
};
use zen_agent_ports::{ChatModelCapabilityMetadata, ChatModelPort, ContextProjectionStorePort};

const RULE: &str = "EARLY_RULE_A_NET_OFF";
const FACT: &str = "FRONTIER_BODY314159";
const RECENT: &str = "FINAL_RECENT_PROTECTED";

#[derive(Clone, Default)]
struct CaptureModel {
    requests: Arc<Mutex<Vec<Value>>>,
    raw_requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    seed_sent: Arc<AtomicBool>,
    auxiliary: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    reply_padding: usize,
}

#[async_trait]
impl zen_agent_ports::SemanticRendererPort for CaptureModel {
    fn route(&self) -> zen_agent_ports::ModelRouteDescriptor {
        semantic_support::route()
    }

    async fn render(
        &self,
        request: ChatCompletionRequest,
        _route: &zen_agent_domain::SemanticRouteIdentity,
        _attempt: &zen_agent_ports::ModelAttemptContext,
    ) -> Result<zen_agent_ports::SemanticRenderPortResult> {
        self.auxiliary.lock().unwrap().push(request);
        Ok(zen_agent_ports::SemanticRenderPortResult {
            outcome: zen_agent_ports::SemanticRenderPortOutcome::InvalidSchema,
            usage: None,
            latency_micros: 1,
        })
    }
}

#[async_trait]
impl ChatModelPort for CaptureModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        if request.messages.first().is_some_and(|m| {
            m.content
                .starts_with("Summarize only the provided bounded context.")
        }) {
            self.auxiliary.lock().unwrap().push(request);
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("synthetic summary"),
                },
            });
        }
        self.raw_requests.lock().unwrap().push(request.clone());
        let seed = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == ModelMessageRole::User)
            .is_some_and(|m| m.content.contains("SEED_TOOL_P314"));
        self.requests.lock().unwrap().push(json!({"messages": request.messages.iter()
            .map(|m| json!({"role":format!("{:?}", m.role), "content":m.content})).collect::<Vec<_>>()}));
        let outcome = if seed && !self.seed_sent.swap(true, Ordering::SeqCst) {
            ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "m1-frontier-echo".into(),
                    tool_name: "native.echo".into(),
                    arguments_json: json!({"text":format!("P314={FACT}")}).to_string(),
                }],
            }
        } else {
            ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(format!(
                    "synthetic ack{}",
                    "x".repeat(self.reply_padding)
                )),
            }
        };
        Ok(ChatCompletionResult { outcome })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "m1-mock".into(),
            model: "frontier-observer".into(),
            max_context_units: Some(32_000),
            streaming_state: "unsupported".into(),
            streaming_unsupported_reason: Some("request capture".into()),
            tool_calls_state: "supported".into(),
            tool_calls_unsupported_reason: None,
        }
    }
}

fn in_runtime<F: std::future::Future<Output = Result<()>>>(
    body: impl FnOnce() -> F + Send + 'static,
) -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(body()))
        })?
        .join()
        .expect("matrix observer panicked")
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Default,
    Bounded,
    Legacy,
    LegacyPlanned,
    Shadow,
}

async fn build_scene(
    dir: &std::path::Path,
    store: SqliteRuntimeStateStore,
    model: CaptureModel,
    mode: Mode,
    max: Option<u32>,
) -> Result<zen_agent_app::ZenAgentApp> {
    build_scene_with_budget(
        dir,
        store,
        model,
        mode,
        ContextBudgetPolicy {
            max_context_units: max,
            ..Default::default()
        },
    )
    .await
}

async fn build_scene_with_budget(
    dir: &std::path::Path,
    store: SqliteRuntimeStateStore,
    model: CaptureModel,
    mode: Mode,
    budget: ContextBudgetPolicy,
) -> Result<zen_agent_app::ZenAgentApp> {
    use zen_agent_domain::{ContextReductionPolicy, FrontierRuntimeMode};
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
        .with_context_budget_policy(budget)
        .with_context_reduction_policy(reduction);
    if !matches!(mode, Mode::Default) {
        builder = builder.with_frontier_release_default(match mode {
            Mode::Bounded => FrontierRuntimeMode::Bounded,
            Mode::Legacy | Mode::LegacyPlanned => FrontierRuntimeMode::Legacy,
            Mode::Shadow => FrontierRuntimeMode::Shadow,
            Mode::Default => unreachable!(),
        });
    }
    builder.build_with_chat_model(model).await
}

fn assert_retention(model: &CaptureModel, before: usize, state: &str, history: &str) {
    let requests = model.requests.lock().unwrap();
    if state == "COMPLETED" {
        assert!(
            requests.len() > before,
            "success must have a fresh provider request"
        );
        let text = requests.last().unwrap().to_string();
        for marker in [RULE, "workspace/a", "禁止网络", FACT, RECENT] {
            assert!(text.contains(marker), "completed request lost {marker}");
        }
    } else {
        assert_eq!(
            requests.len(),
            before,
            "rejected input must not reach the provider"
        );
        assert!(
            history.contains("final_guard_blocked") || history.contains("context_exhausted"),
            "rejection must have an explicit final guard reason: {state}"
        );
    }
    assert!(
        history.contains(RULE) && history.contains(FACT),
        "original history survives all modes"
    );
}

impl CaptureModel {
    fn with_padding(reply_padding: usize) -> Self {
        Self {
            reply_padding,
            ..Default::default()
        }
    }

    fn last_request_contains(&self, marker: &str) -> bool {
        let requests = self.raw_requests.lock().unwrap();
        requests
            .last()
            .unwrap()
            .messages
            .iter()
            .any(|m| m.content.contains(marker))
    }

    fn auxiliary_contains(&self, marker: &str) -> bool {
        let requests = self.auxiliary.lock().unwrap();
        requests
            .iter()
            .flat_map(|r| &r.messages)
            .any(|m| m.content.contains(marker))
    }
}

async fn submit_completed(
    app: &zen_agent_app::ZenAgentApp,
    sid: &SessionId,
    text: &str,
) -> Result<()> {
    let turn = app
        .session()
        .submit_prompt(sid.0.to_string(), text.into())
        .await?;
    assert_eq!(turn.task_lifecycle_state, "COMPLETED");
    Ok(())
}

async fn constraint_store() -> Result<(tempfile::TempDir, SqliteRuntimeStateStore)> {
    let dir = tempfile::tempdir()?;
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.path().join("state.db"),
        ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    Ok((dir, store))
}

fn transcript_policy() -> zen_agent_domain::ContextReductionPolicy {
    zen_agent_domain::ContextReductionPolicy {
        new_reduction_stages_enabled: true,
        compaction_trigger_percent: 1,
        transcript_llm_autocompact_enabled: true,
        transcript_summarizer_threshold_tokens: 1,
        transcript_summarizer_max_payload_tokens: 2_048,
        ..Default::default()
    }
}

fn legacy_summary_policy() -> zen_agent_domain::LlmCompactionPolicy {
    zen_agent_domain::LlmCompactionPolicy {
        enabled: true,
        mode: zen_agent_domain::LlmCompactionMode::LlmAssisted,
        min_pressure_state: "OK".into(),
        ..Default::default()
    }
}

async fn constraint_scene(
    dir: &std::path::Path,
    store: SqliteRuntimeStateStore,
    model: CaptureModel,
    max: u32,
    reduction: zen_agent_domain::ContextReductionPolicy,
) -> Result<zen_agent_app::ZenAgentApp> {
    let mut config = semantic_support::config(false);
    config.workspace_allowlist = vec!["default".into()];
    RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", dir.join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store(store)
        .with_workspace_root(dir.join("workspace"))
        .with_context_budget_policy(ContextBudgetPolicy {
            max_context_units: Some(max),
            ..Default::default()
        })
        .with_context_reduction_policy(reduction)
        .with_frontier_release_default(zen_agent_domain::FrontierRuntimeMode::Bounded)
        .with_semantic_fold_runtime_config(config)
        .with_semantic_renderer(Arc::new(model.clone()))
        .build_with_chat_model(model)
        .await
}

#[test]
fn ordinary_constraint_survives_followup() -> Result<()> {
    in_runtime(|| async {
        for padding in [0, 12_000] {
            for (constraint, unsafe_input) in [
                ("不要在日志中输出 password", false),
                ("only change task-runner.rs", false),
                ("never log password = PRIVATE_SENTINEL", true),
            ] {
                let (dir, store) = constraint_store().await?;
                let model = CaptureModel::with_padding(padding);
                let app = constraint_scene(
                    dir.path(),
                    store.clone(),
                    model.clone(),
                    9_000,
                    Default::default(),
                )
                .await?;
                let session = app.session().start_session().await?;
                let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
                submit_completed(&app, &sid, constraint).await?;
                let before = store.get_latest_session_projection(&sid).await?;
                let followup = if padding > 0 && unsafe_input {
                    "SEED_TOOL_P314"
                } else {
                    RECENT
                };
                let second_state = app
                    .session()
                    .submit_prompt(session.session_id.clone(), followup.into())
                    .await
                    .map(|result| result.task_lifecycle_state)
                    .unwrap_or_else(|_| "ERROR".to_owned());
                assert_eq!(
                    second_state, "COMPLETED",
                    "sensitive {unsafe_input}, padding {padding}"
                );
                let after = store.get_latest_session_projection(&sid).await?;
                if padding > 0 && !unsafe_input {
                    let projection = after.expect("safe pressure case must commit");
                    assert!(projection.compressed_transcript.contains(constraint));
                } else {
                    assert_eq!(
                        after.as_ref().map(|p| p.through_sequence_no),
                        before.as_ref().map(|p| p.through_sequence_no)
                    );
                    assert!(store
                        .get_latest_compaction_checkpoint(&sid)
                        .await?
                        .is_none());
                    assert!(store.get_frontier_store_breaker(&sid).await?.is_none());
                }
                assert!(model.auxiliary.lock().unwrap().is_empty());
                let requests = model.raw_requests.lock().unwrap();
                let request = requests.last().unwrap();
                assert!(request
                    .messages
                    .iter()
                    .any(|m| m.content.contains(constraint)));
                assert!(request
                    .messages
                    .iter()
                    .any(|m| m.content.contains(followup)));
                if unsafe_input && padding > 0 {
                    assert_eq!(requests.len(), 3);
                    assert!(request.messages.iter().any(|m| m.content.contains(FACT)));
                    assert!(request.messages.iter().any(|m| m.content.len() > padding));
                }
            }
        }
        Ok(())
    })
}

#[test]
fn rejected_constraint_exhausts_a_tiny_budget_without_advancing_replay() -> Result<()> {
    in_runtime(|| async {
        let oversized = format!("only change src/alpha.rs {} end-marker", "x".repeat(14_000));
        let sensitive = "only use token = PRIVATE_SENTINEL";
        for (existing, rule, initial_limit) in [
            (false, sensitive, 9_000),
            (true, sensitive, 9_000),
            (false, oversized.as_str(), 16_000),
        ] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::with_padding(12_000);
            let app = constraint_scene(
                dir.path(),
                store.clone(),
                model.clone(),
                initial_limit,
                Default::default(),
            )
            .await?;
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            if existing {
                submit_completed(&app, &sid, "only change task-runner.rs").await?;
            }
            submit_completed(&app, &sid, rule).await?;
            let before = store.get_latest_session_projection(&sid).await?;
            let checkpoint = store.get_latest_compaction_checkpoint(&sid).await?;
            assert_eq!(before.is_some(), existing);
            assert_eq!(checkpoint.is_some(), existing);
            drop(app);
            let app = constraint_scene(
                dir.path(),
                store.clone(),
                model.clone(),
                2_600,
                Default::default(),
            )
            .await?;
            let result = app
                .session()
                .submit_prompt(session.session_id.clone(), RECENT.into())
                .await;
            assert!(!result.is_ok_and(|turn| turn.task_lifecycle_state == "COMPLETED"));
            let events = app
                .session()
                .list_runtime_events_after(session.session_id, 0)
                .await?;
            let rejected = events
                .iter()
                .rev()
                .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
                .expect("a blocked final guard must be recorded");
            let guard: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
                serde_json::from_str(&rejected.payload_json)?;
            assert_eq!(guard.state, "context_exhausted");
            assert!(!guard.provider_call_allowed);
            assert!(events
                .iter()
                .filter(|e| e.event_kind != "UserPromptSubmitted")
                .all(|e| !e.payload_json.contains("PRIVATE_SENTINEL")));
            assert_eq!(
                model.raw_requests.lock().unwrap().len(),
                1 + usize::from(existing)
            );
            assert!(model.auxiliary.lock().unwrap().is_empty());
            assert!(store.get_latest_session_projection(&sid).await? == before);
            assert!(store.get_latest_compaction_checkpoint(&sid).await? == checkpoint);
        }
        Ok(())
    })
}

#[test]
fn transcript_summarizer_cannot_bypass_a_rejected_constraint() -> Result<()> {
    in_runtime(|| async {
        const CONTROL: &str = "completed_steps: maintain the synthetic fixture";
        const SENSITIVE: &str = "current_task_goal: never log token = PRIVATE_SENTINEL";
        for (input, deterministic) in [
            (CONTROL, false),
            ("current_task_goal: preserve the original target", false),
            ("current_task_goal: preserve the original target", true),
            ("only change task-runner.rs", false),
            (SENSITIVE, false),
            ("不要在日志中输出 password", true),
        ] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::with_padding(12_000);
            let mut reduction = transcript_policy();
            reduction.deterministic_autocompact_enabled = deterministic;
            let app = constraint_scene(dir.path(), store.clone(), model.clone(), 9_000, reduction)
                .await?;
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            submit_completed(&app, &sid, input).await?;
            let guard_before = app.get_context_guard_state_for_test(sid.clone()).await?;
            submit_completed(&app, &sid, RECENT).await?;
            if input == SENSITIVE {
                assert!(store.get_latest_session_projection(&sid).await?.is_none());
                assert!(store
                    .get_latest_compaction_checkpoint(&sid)
                    .await?
                    .is_none());
                assert!(model.last_request_contains(input));
                assert!(!model.auxiliary_contains("PRIVATE_SENTINEL"));
                let guard_after = app.get_context_guard_state_for_test(sid.clone()).await?;
                assert_eq!(
                    guard_after.map(|g| g.consecutive_compaction_failures),
                    guard_before.map(|g| g.consecutive_compaction_failures)
                );
            } else if input != CONTROL {
                assert!(
                    model.last_request_contains(input),
                    "prior rule was discarded"
                );
                assert!(store
                    .get_latest_session_projection(&sid)
                    .await?
                    .is_some_and(|p| p.compressed_transcript.contains(input)));
            } else {
                assert!(model.auxiliary_contains("maintain the synthetic fixture"));
            }
        }
        Ok(())
    })
}

#[test]
fn transcript_summarizer_preserves_the_active_tool_chain() -> Result<()> {
    in_runtime(|| async {
        let ordinary = format!("SEED_TOOL_P314 {}", "x".repeat(500));
        for (text, deterministic) in [
            ("SEED_TOOL_P314 never log token: PRIVATE_SENTINEL", false),
            (ordinary.as_str(), false),
            (ordinary.as_str(), true),
        ] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::default();
            let mut reduction = transcript_policy();
            reduction.deterministic_autocompact_enabled = deterministic;
            let app = constraint_scene(dir.path(), store.clone(), model.clone(), 9_000, reduction)
                .await?;
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            submit_completed(&app, &sid, text).await?;
            assert!(store.get_latest_session_projection(&sid).await?.is_none());
            let requests = model.raw_requests.lock().unwrap();
            assert_eq!(requests.len(), 2);
            let messages = &requests.last().unwrap().messages;
            assert!(messages.iter().any(|m| m.content == text));
            assert!(messages.iter().any(|m| !m.tool_calls.is_empty()));
            assert!(messages
                .iter()
                .any(|m| m.role == ModelMessageRole::Tool && m.content.contains(FACT)));
            assert!(model.auxiliary.lock().unwrap().is_empty());
        }
        Ok(())
    })
}

#[test]
fn legacy_and_shadow_keep_unsafe_constraints_out_of_checkpoints_and_summaries() -> Result<()> {
    in_runtime(|| async {
        for mode in [Mode::Legacy, Mode::Shadow] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::default();
            let app = build_scene(dir.path(), store.clone(), model.clone(), mode, None)
                .await?
                .with_llm_compaction_policy_for_test(legacy_summary_policy());
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            let rule = "current_task_goal: never log password : PRIVATE_SENTINEL";
            for input in [rule, "follow-up one", "follow-up two", RECENT] {
                submit_completed(&app, &sid, input).await?;
            }
            assert!(!model.auxiliary_contains("PRIVATE_SENTINEL"));
            assert!(model
                .raw_requests
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .messages
                .iter()
                .any(|m| m.role == ModelMessageRole::User && m.content == rule));
            assert!(store.get_latest_session_projection(&sid).await?.is_none());
            assert!(store
                .get_latest_compaction_checkpoint(&sid)
                .await?
                .is_none());
        }
        Ok(())
    })
}

#[test]
fn legacy_and_shadow_do_not_truncate_an_oversized_user_rule() -> Result<()> {
    in_runtime(|| async {
        let rule = format!("only change src/alpha.rs {} end-marker", "x".repeat(4_000));
        for mode in [Mode::Legacy, Mode::Shadow] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::default();
            let app = build_scene(dir.path(), store.clone(), model.clone(), mode, None).await?;
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            for input in [rule.as_str(), "follow-up one", "follow-up two", RECENT] {
                submit_completed(&app, &sid, input).await?;
            }
            assert_eq!(model.raw_requests.lock().unwrap().len(), 4);
            assert!(
                model.last_request_contains(&rule),
                "{mode:?} lost the full rule"
            );
            assert!(store.get_latest_session_projection(&sid).await?.is_none());
        }
        Ok(())
    })
}

fn compression_budget(bytes: Option<usize>, units: Option<u32>) -> ContextBudgetPolicy {
    use zen_agent_domain::{ContextSectionBudget, ContextSectionPriority};
    ContextBudgetPolicy {
        section_budgets: vec![ContextSectionBudget {
            kind: "compression".into(),
            priority: ContextSectionPriority::High,
            max_rendered_bytes: bytes,
            max_context_units: units,
        }],
        ..Default::default()
    }
}

#[test]
fn planned_legacy_projection_caps_exhaust_context_before_provider_dispatch() -> Result<()> {
    in_runtime(|| async {
        let mut unguarded = Vec::new();
        for (bytes, units) in [(Some(32), None), (None, Some(4)), (None, None)] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::default();
            let persisted = bytes.is_none() && units.is_none();
            let mut budget = compression_budget(bytes, units);
            if persisted {
                budget.max_context_units = Some(2_600);
            }
            let app = build_scene_with_budget(
                dir.path(),
                store.clone(),
                model.clone(),
                Mode::LegacyPlanned,
                budget,
            )
            .await?;
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            let rule = "only change task-runner.rs";
            if persisted {
                store.upsert_latest_session_projection(
                    zen_agent_domain::SessionContextProjectionRecord::new_for_compression(
                        sid.clone(), session.workspace_id, 1, 1, 1, "threshold_exceeded".into(),
                        format!("COMPRESSED CONTEXT\nEarlier transcript context:\n- user: {rule} {}\n", "x".repeat(14_000)),
                        time::OffsetDateTime::now_utc(),
                    ),
                ).await?;
            } else {
                for input in [rule, "follow-up one", "follow-up two"] {
                    submit_completed(&app, &sid, input).await?;
                }
            }
            let before = model.raw_requests.lock().unwrap().len();
            let result = app
                .session()
                .submit_prompt(session.session_id.clone(), RECENT.into())
                .await;
            assert!(!result.is_ok_and(|turn| turn.task_lifecycle_state == "COMPLETED"));
            assert_eq!(model.raw_requests.lock().unwrap().len(), before);
            assert!(store
                .get_latest_session_projection(&sid)
                .await?
                .is_some_and(|p| p.compressed_transcript.contains(rule)));
            let events = app
                .session()
                .list_runtime_events_after(session.session_id, 0)
                .await?;
            let guard = events
                .iter()
                .rev()
                .find(|event| event.event_kind == "ContextFinalGuardEvaluated")
                .map(|event| {
                    serde_json::from_str::<zen_agent_domain::ContextFinalGuardEvaluatedPayload>(
                        &event.payload_json,
                    )
                })
                .transpose()?;
            if !guard.is_some_and(|g| g.state == "context_exhausted" && !g.provider_call_allowed) {
                unguarded.push((bytes, units));
            }
        }
        assert!(
            unguarded.is_empty(),
            "missing final guard for caps {unguarded:?}"
        );
        Ok(())
    })
}

#[test]
fn legacy_and_shadow_keep_role_like_user_lines_in_raw_replay() -> Result<()> {
    in_runtime(|| async {
        for mode in [Mode::Legacy, Mode::Shadow] {
            for role in ["assistant", "tool"] {
                let rule = format!("Notes:\n- {role}: only change task-runner.rs");
                let (dir, store) = constraint_store().await?;
                let model = CaptureModel::default();
                let app = build_scene_with_budget(
                    dir.path(),
                    store.clone(),
                    model.clone(),
                    mode,
                    compression_budget(Some(32), None),
                )
                .await?;
                let session = app.session().start_session().await?;
                let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
                for input in [rule.as_str(), "follow-up one", "follow-up two", RECENT] {
                    submit_completed(&app, &sid, input).await?;
                }
                assert!(model
                    .raw_requests
                    .lock()
                    .unwrap()
                    .last()
                    .unwrap()
                    .messages
                    .iter()
                    .any(|m| m.role == ModelMessageRole::User && m.content == rule));
                assert!(store.get_latest_session_projection(&sid).await?.is_none());
            }
        }
        Ok(())
    })
}

#[test]
fn legacy_and_shadow_preserve_short_rules_across_compression_caps() -> Result<()> {
    in_runtime(|| async {
        for mode in [Mode::Legacy, Mode::Shadow] {
            for rule in ["only change task-runner.rs", "ordinary background"] {
                let (dir, store) = constraint_store().await?;
                let model = CaptureModel::default();
                let budget = compression_budget(Some(32), None);
                let app =
                    build_scene_with_budget(dir.path(), store.clone(), model.clone(), mode, budget)
                        .await?;
                let session = app.session().start_session().await?;
                let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
                for input in [rule, "follow-up one", "follow-up two", RECENT] {
                    submit_completed(&app, &sid, input).await?;
                }
                assert_eq!(model.raw_requests.lock().unwrap().len(), 4);
                assert!(model.last_request_contains(RECENT));
                if rule.starts_with("only") {
                    assert!(
                        model.last_request_contains(rule),
                        "{mode:?} truncated the rule"
                    );
                    let projection = store.get_latest_session_projection(&sid).await?;
                    if matches!(mode, Mode::Legacy) {
                        assert!(projection
                            .as_ref()
                            .is_some_and(|p| p.compressed_transcript.contains(rule)));
                    }
                    submit_completed(&app, &sid, "repeat the task").await?;
                    assert!(model.last_request_contains(rule));
                    assert!(store.get_latest_session_projection(&sid).await? == projection);
                } else {
                    assert!(!model.last_request_contains(rule));
                    if matches!(mode, Mode::Legacy) {
                        assert!(store.get_latest_session_projection(&sid).await?.is_some());
                    }
                }
            }
        }
        Ok(())
    })
}

#[test]
fn persisted_legacy_checkpoint_is_screened_before_the_auxiliary_request() -> Result<()> {
    in_runtime(|| async {
        use zen_agent_domain::{
            CompactionCheckpointRecord, CompressionLayer, SessionContextProjectionRecord,
        };
        for (retained, dropped) in [
            ("client_secretKey=PRIVATE_SENTINEL", "drop_noise"),
            ("retain", "never log Bearer FIELD"),
            ("retain", r#"never log password "!!!!""#),
        ] {
            let (dir, store) = constraint_store().await?;
            let model = CaptureModel::default();
            let app = build_scene(dir.path(), store.clone(), model.clone(), Mode::Legacy, None)
                .await?
                .with_llm_compaction_policy_for_test(legacy_summary_policy());
            let session = app.session().start_session().await?;
            let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
            let projection = store
                .upsert_latest_session_projection(
                    SessionContextProjectionRecord::new_for_compression(
                        sid.clone(),
                        session.workspace_id,
                        1,
                        1,
                        1,
                        "threshold_exceeded".into(),
                        "COMPRESSED CONTEXT\nEarlier transcript context:".into(),
                        time::OffsetDateTime::now_utc(),
                    ),
                )
                .await?;
            store
                .insert_compaction_checkpoint(CompactionCheckpointRecord::new(
                    sid.clone(),
                    CompressionLayer::SessionMemoryCheckpoint,
                    "task_fact_checkpoint",
                    1,
                    1,
                    256,
                    64,
                    64,
                    16,
                    retained,
                    dropped,
                    Some(projection.projection_id.0.to_string()),
                    None,
                )?)
                .await?;
            submit_completed(&app, &sid, RECENT).await?;
            assert!(model.auxiliary.lock().unwrap().is_empty());
            assert!(store
                .get_latest_llm_compaction_attempt(&sid)
                .await?
                .is_none());
            assert!(store.get_llm_compaction_breaker(&sid).await?.is_none());
        }
        Ok(())
    })
}

#[test]
fn v024_t12_mode_pressure_restart_matrix() -> Result<()> {
    in_runtime(|| async {
        for mode in [Mode::Default, Mode::Bounded, Mode::Legacy, Mode::Shadow] {
            for max in [None, Some(9000)] {
                let dir = tempfile::tempdir()?;
                let store = SqliteRuntimeStateStore::connect_v0200_fenced(
                    &dir.path().join("state.db"),
                    ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
                )
                .await?;
                let model = CaptureModel::default();
                let app = build_scene(dir.path(), store.clone(), model.clone(), mode, max).await?;
                let session = app.session().start_session().await?;
                let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
                for input in [
                    format!("只改 workspace/a，禁止网络。{RULE}"),
                    "SEED_TOOL_P314".into(),
                ] {
                    let result = app
                        .session()
                        .submit_prompt(session.session_id.clone(), input)
                        .await?;
                    assert_eq!(result.task_lifecycle_state, "COMPLETED");
                }
                assert!(
                    store.get_latest_session_projection(&sid).await?.is_none(),
                    "short prefix is below threshold"
                );
                let initial = model.requests.lock().unwrap().last().unwrap().to_string();
                assert!(initial.contains(RULE) && initial.contains(FACT));
                for i in 0..12 {
                    let input = format!(
                        "noise-{i}: {}",
                        "unrelated filler ".repeat(if max.is_some() { 128 } else { 512 })
                    );
                    match app
                        .session()
                        .submit_prompt(session.session_id.clone(), input)
                        .await
                    {
                        Ok(r) if r.task_lifecycle_state == "COMPLETED" => {}
                        _ => break,
                    }
                }
                let before = model.requests.lock().unwrap().len();
                let state = app
                    .session()
                    .submit_prompt(
                        session.session_id.clone(),
                        format!("{RECENT}: 请回答 P314 的值及原约束。"),
                    )
                    .await
                    .map(|r| r.task_lifecycle_state)
                    .unwrap_or_else(|e| format!("ERROR:{e}"));
                let events = app
                    .session()
                    .list_runtime_events_after(session.session_id.clone(), 0)
                    .await?;
                let history = events
                    .iter()
                    .map(|e| e.payload_json.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                println!("matrix mode={mode:?} max={max:?} final={state}");
                assert_retention(&model, before, &state, &history);
                if matches!(mode, Mode::Default | Mode::Bounded) {
                    assert_eq!(
                        state, "COMPLETED",
                        "supported deterministic pressure path must complete"
                    );
                    assert!(
                        store.get_latest_session_projection(&sid).await?.is_some(),
                        "pressure crosses threshold"
                    );
                } else {
                    assert!(
                        store
                            .get_latest_session_projection(&sid)
                            .await?
                            .is_none_or(|p| p.compression_reason != "deterministic_frontier_v1"),
                        "legacy/shadow must not commit Frontier"
                    );
                }
                // Every actual provider request has a preceding allowed final guard.
                let guards = events
                    .iter()
                    .filter(|e| e.event_kind == "ContextFinalGuardEvaluated")
                    .map(|e| {
                        serde_json::from_str::<zen_agent_domain::ContextFinalGuardEvaluatedPayload>(
                            &e.payload_json,
                        )
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                let allowed = guards
                    .iter()
                    .filter(|g| g.provider_call_allowed)
                    .collect::<Vec<_>>();
                let raw = model.raw_requests.lock().unwrap();
                assert_eq!(allowed.len(), raw.len());
                for (request, guard) in raw.iter().zip(allowed) {
                    // Production provider envelopes use 128 protocol units;
                    // bounded diagnostics may omit this optional field.
                    let overhead = 128;
                    let estimate =
                        zen_agent_app::estimate_request_units_for_test(request, overhead)
                            .total_input_units;
                    assert_eq!(estimate, guard.estimated_input_units);
                    assert!(
                        estimate <= guard.hard_input_limit_units,
                        "actual provider request exceeds hard limit"
                    );
                    assert_eq!(guard.state, "safe");
                }
                drop(raw);
                drop(app);
                drop(store);
                let reopened_store = SqliteRuntimeStateStore::connect_v0200_fenced(
                    &dir.path().join("state.db"),
                    ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
                )
                .await?;
                let reopened_model = CaptureModel::default();
                let reopened = build_scene(
                    dir.path(),
                    reopened_store,
                    reopened_model.clone(),
                    mode,
                    max,
                )
                .await?;
                let state = reopened
                    .session()
                    .submit_prompt(
                        session.session_id.clone(),
                        format!("{RECENT}: 重开后请回答 P314 及原约束。"),
                    )
                    .await
                    .map(|r| r.task_lifecycle_state)
                    .unwrap_or_else(|e| format!("ERROR:{e}"));
                let events = reopened
                    .session()
                    .list_runtime_events_after(session.session_id, 0)
                    .await?;
                let history = events
                    .iter()
                    .map(|e| e.payload_json.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                println!("matrix mode={mode:?} max={max:?} restart={state}");
                assert_retention(&reopened_model, 0, &state, &history);
                if matches!(mode, Mode::Default | Mode::Bounded) {
                    assert_eq!(state, "COMPLETED");
                }
            }
        }
        Ok(())
    })
}

#[path = "support/v0192_m5_semantic.rs"]
mod semantic_support;

#[test]
fn semantic_input_and_output_reject_the_same_credentials() -> Result<()> {
    use zen_agent_domain::{SemanticFoldFallbackReason, SemanticFoldPolicy, SemanticRenderOutput};
    let (deterministic, rebuild, mut facts) = semantic_support::fixture()?;
    let extract = |facts: &[zen_agent_domain::FrontierFactSeed]| {
        zen_agent_app::extract_semantic_render_input_for_test(
            rebuild.selected_range,
            facts,
            &SemanticFoldPolicy::v0192_canary(),
        )
    };
    let input = extract(&facts).unwrap();
    for (index, text) in [
        "sk-PRIVATE_SENTINEL",
        "token : PRIVATE_SENTINEL",
        "secret\nPRIVATE_SENTINEL",
        r#"{"password" : "PRIVATE_SENTINEL"}"#,
        "api-key\tPRIVATE_SENTINEL",
    ]
    .iter()
    .enumerate()
    {
        facts[0].value = (*text).into();
        assert!(
            matches!(
                extract(&facts),
                Err(SemanticFoldFallbackReason::ClassificationDenied)
            ),
            "unsafe input {index}"
        );
        let result = zen_agent_app::assemble_semantic_candidate_for_test(
            &rebuild,
            deterministic.clone(),
            &input,
            SemanticRenderOutput {
                schema_revision: 1,
                summary: format!("{text} [fact:shareable.goal.primary]"),
            },
        )?;
        assert!(
            matches!(
                result,
                zen_agent_app::SemanticCandidateAssemblyForTest::Fallback {
                    reason: SemanticFoldFallbackReason::SecretLikeOutput,
                    ..
                }
            ),
            "unsafe output {index}"
        );
    }
    facts[0].value = "safe".into();
    facts[0].stable_key = "shareable.goal.sk-PRIVATE_SENTINEL".into();
    assert!(matches!(
        extract(&facts),
        Err(SemanticFoldFallbackReason::ClassificationDenied)
    ));
    Ok(())
}

#[test]
fn v024_t12_semantic_success_keeps_grounded_fact_body() -> Result<()> {
    let (deterministic, rebuild, facts) = semantic_support::fixture()?;
    let input = zen_agent_app::extract_semantic_render_input_for_test(
        rebuild.selected_range,
        &facts,
        &zen_agent_domain::SemanticFoldPolicy::v0192_canary(),
    )
    .expect("safe fixture input");
    let result = zen_agent_app::assemble_semantic_candidate_for_test(
        &rebuild,
        deterministic,
        &input,
        zen_agent_domain::SemanticRenderOutput {
            schema_revision: 1,
            summary: "References [fact:shareable.goal.primary]".into(),
        },
    )?;
    let zen_agent_app::SemanticCandidateAssemblyForTest::Accepted(candidate) = result else {
        panic!("safe bounded semantic summary should be accepted")
    };
    assert!(
        candidate.encoded_projection.contains("deliver the canary"),
        "a citation marker cannot replace grounded fact text"
    );
    Ok(())
}

#[test]
fn v024_t12_store_or_semantic_failure_preserves_truth() -> Result<()> {
    in_runtime(|| async {
        use zen_agent_adapters::SqliteFrontierFaultPoint;
        let dir = tempfile::tempdir()?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &dir.path().join("state.db"),
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        let model = CaptureModel::default();
        let app = build_scene(
            dir.path(),
            store.clone(),
            model.clone(),
            Mode::Bounded,
            Some(6000),
        )
        .await?;
        let session = app.session().start_session().await?;
        let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
        store.set_frontier_fault_for_test(SqliteFrontierFaultPoint::AfterCheckpointInsert);
        for input in [
            format!("只改 workspace/a，禁止网络。{RULE}"),
            "SEED_TOOL_P314".into(),
        ]
        .into_iter()
        .chain((0..12).map(|i| format!("noise-{i}: {}", "unrelated filler ".repeat(128))))
        {
            match app
                .session()
                .submit_prompt(session.session_id.clone(), input)
                .await
            {
                Ok(r) if r.task_lifecycle_state == "COMPLETED" => {}
                _ => break,
            }
        }
        assert!(
            store.get_latest_session_projection(&sid).await?.is_none(),
            "failed transaction must roll back projection"
        );
        assert!(
            store
                .get_latest_compaction_checkpoint(&sid)
                .await?
                .is_none(),
            "failed transaction must roll back checkpoint"
        );
        assert!(
            store.get_frontier_store_breaker(&sid).await?.is_some(),
            "fault must reach the real store"
        );
        let before = model.requests.lock().unwrap().len();
        let state = app
            .session()
            .submit_prompt(
                session.session_id.clone(),
                format!("{RECENT}: 故障后回答 P314 及原约束。"),
            )
            .await
            .map(|r| r.task_lifecycle_state)
            .unwrap_or_else(|e| format!("ERROR:{e}"));
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        let history = events
            .iter()
            .map(|e| e.payload_json.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert_retention(&model, before, &state, &history);
        store.set_frontier_fault_for_test(SqliteFrontierFaultPoint::None);
        Ok(())
    })
}

#[test]
fn v024_t11_constraints_and_tool_fact_survive_fold() -> Result<()> {
    // Match the existing observer's stack sizing; this does not qualify default production stacks.
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(async {
                    let dir = tempfile::tempdir()?;
                    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
                        &dir.path().join("state.db"),
                        ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
                    )
                    .await?;
                    let url = format!("sqlite://{}", dir.path().join("state.db").display())
                        .replace('\\', "/");
                    let model = CaptureModel::default();
                    let app = RuntimeBuilder::sqlite_defaults()
                        .with_database_url(url)
                        .with_sqlite_runtime_state_store(store.clone())
                        .with_workspace_root(dir.path().join("workspace"))
                        .with_context_budget_policy(ContextBudgetPolicy {
                            max_context_units: Some(6000),
                            ..Default::default()
                        })
                        .build_with_chat_model(model.clone())
                        .await?;
                    let session = app.session().start_session().await?;
                    for input in [
                        format!("只改 workspace/a，禁止网络。{RULE}"),
                        "SEED_TOOL_P314".into(),
                    ]
                    .into_iter()
                    .chain(
                        (0..12).map(|i| format!("noise-{i}: {}", "unrelated filler ".repeat(128))),
                    ) {
                        let result = app
                            .session()
                            .submit_prompt(session.session_id.clone(), input)
                            .await?;
                        assert_eq!(result.task_lifecycle_state, "COMPLETED");
                    }
                    let before = model.requests.lock().unwrap().len();
                    let result = app
                        .session()
                        .submit_prompt(
                            session.session_id.clone(),
                            format!("{RECENT}: 请回答 P314 的值及原工作区、网络约束。"),
                        )
                        .await?;
                    assert_eq!(result.task_lifecycle_state, "COMPLETED");
                    let requests = model.requests.lock().unwrap();
                    assert!(
                        requests.len() > before,
                        "must observe a fresh actual provider request"
                    );
                    let request = requests.last().unwrap();
                    let text = request.to_string();
                    for required in [RULE, "workspace/a", "禁止网络", FACT, RECENT] {
                        assert!(
                            text.contains(required),
                            "actual provider request lost {required}"
                        );
                    }
                    assert!(
                        request["messages"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|m| m["content"].as_str().is_some_and(|text| text
                                .contains("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1")
                                && text.contains(RULE))),
                        "the actual request must carry the grounded Frontier fold"
                    );
                    drop(requests);
                    let projection = store
                        .get_latest_session_projection(&SessionId(uuid::Uuid::parse_str(
                            &session.session_id,
                        )?))
                        .await?
                        .expect("the pressure scene must actually commit a Frontier fold");
                    assert!(
                        projection.compressed_transcript.contains(RULE),
                        "committed fold must contain the constraint"
                    );
                    assert!(
                        projection.compressed_transcript.contains(FACT),
                        "committed fold must contain the tool fact"
                    );
                    let events = app
                        .session()
                        .list_runtime_events_after(session.session_id, 0)
                        .await?;
                    let history = events
                        .iter()
                        .map(|e| e.payload_json.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    assert!(
                        history.contains(RULE) && history.contains(FACT),
                        "durable truth must remain intact"
                    );
                    Ok(())
                }))
        })?
        .join()
        .expect("frontier observer panicked")
}

#[test]
fn tool_recheck_refreshes_frontier_without_repeating_fold() -> Result<()> {
    in_runtime(|| async {
        let (dir, store) = constraint_store().await?;
        let model = CaptureModel::with_padding(12_000);
        let app = constraint_scene(
            dir.path(),
            store.clone(),
            model.clone(),
            9_000,
            Default::default(),
        )
        .await?;
        let session = app.session().start_session().await?;
        let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
        submit_completed(&app, &sid, "only change src/test.rs").await?;
        submit_completed(&app, &sid, "SEED_TOOL_P314").await?;
        let events = app
            .session()
            .list_runtime_events_after(session.session_id.clone(), 0)
            .await?;
        let payloads = |kind: &str| {
            events
                .iter()
                .filter(|e| e.event_kind == kind)
                .map(|e| serde_json::from_str::<Value>(&e.payload_json))
                .collect::<serde_json::Result<Vec<_>>>()
        };
        let starts = payloads("ModelCallStarted")?;
        let guards = payloads("ContextFinalGuardEvaluated")?;
        assert_eq!(guards.len(), 3);
        assert_eq!(starts.len(), 3);
        let wire = "context_control_evidence_v2";
        let metrics = "context_attempt_metrics_v1";
        for (s, g) in starts.iter().zip(&guards) {
            assert_eq!(s[wire], g[wire]);
            assert_eq!(s[metrics], g[metrics]);
        }
        let report = zen_agent_domain::aggregate_context_attempts(
            "default",
            events.iter().map(|e| {
                (
                    zen_agent_domain::ContextAttemptEvent {
                        session_id: &session.session_id,
                        sequence_no: e.sequence_no,
                        kind: &e.event_kind,
                        payload_json: &e.payload_json,
                    },
                    true,
                )
            }),
        );
        assert_eq!(report.unclassified_attempts, 0);
        assert!(report.groups.iter().any(|g| {
            g.key.invocation == "submit_prompt" && g.key.semantic_fold_mode == "canary"
        }));
        assert!(report.groups.iter().any(|g| {
            g.key.invocation == "tool_loop_recheck"
                && g.key.effective_frontier_mode == "bounded"
                && g.key.semantic_fold_mode == "not_evaluated"
                && g.reused == 1
        }));
        let first = &guards[1][wire]["frontier"];
        let next = &guards[2][wire]["frontier"];
        assert_eq!(first["semantic_fold"]["evaluation"], "evaluated");
        assert_eq!(first["cas_count"], 1);
        assert_eq!(
            guards[2][wire]["reduction"]["invocation"],
            "tool_loop_recheck"
        );
        assert_eq!(next["effective_mode"], "bounded");
        assert!(next.get("semantic_fold").is_none(), "recheck {next}");
        assert_eq!(guards[2][metrics]["semantic_fold_evaluated"], false);
        assert_eq!(next["cas_count"], 0);
        assert_eq!(next["cas_outcome"], "not_attempted");
        assert_eq!(next["selection"], "pre_frontier");
        let projection = store.get_latest_session_projection(&sid).await?.unwrap();
        let requests = model.raw_requests.lock().unwrap();
        for (request, evidence) in requests[1..].iter().zip([first, next]) {
            assert!(request
                .messages
                .iter()
                .any(|m| m.content.contains(&projection.compressed_transcript)));
            assert_eq!(
                evidence["projection_through_sequence_no"],
                projection.through_sequence_no
            );
            assert_eq!(
                evidence["source_sequence_end"],
                projection.through_sequence_no
            );
        }
        assert_eq!(guards[2][metrics]["projection_reused"], true);
        Ok(())
    })
}

#[test]
fn fold_preserves_authorized_facts() -> Result<()> {
    use zen_agent_domain::{
        FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind, SourceSequenceRange,
    };
    let (draft, rebuild, facts) = semantic_support::fixture_with_facts(vec![
        FrontierFactSeed {
            section: FrontierFactSection::Constraints,
            stable_key: "shareable.rule".into(),
            value: "synthetic guard".into(),
            source_range: SourceSequenceRange::new(1, 1)?,
            source_kind: FrontierFactSourceKind::RuntimeEventProjection,
        },
        FrontierFactSeed {
            section: FrontierFactSection::RemainingWork,
            stable_key: "shareable.pending".into(),
            value: "synthetic pending".into(),
            source_range: SourceSequenceRange::new(2, 2)?,
            source_kind: FrontierFactSourceKind::RuntimeEventProjection,
        },
    ])?;
    let input = zen_agent_app::extract_semantic_render_input_for_test(
        rebuild.selected_range,
        &facts,
        &zen_agent_domain::SemanticFoldPolicy::v0192_canary(),
    )
    .unwrap();
    for summary in [
        "References [fact:shareable.pending]",
        "References [fact:shareable.rule] [fact:shareable.pending] [fact:invented]",
        "References [fact:shareable.rule] [fact:shareable.pending] all pending work completed",
        "References [fact:shareable.rule] [fact:shareable.pending] [fact:shareable.rule]",
    ] {
        let result = zen_agent_app::assemble_semantic_candidate_for_test(
            &rebuild,
            draft.clone(),
            &input,
            zen_agent_domain::SemanticRenderOutput {
                schema_revision: 1,
                summary: summary.into(),
            },
        )?;
        assert!(
            matches!(result, zen_agent_app::SemanticCandidateAssemblyForTest::Fallback {
            deterministic, ..
        } if deterministic == draft),
            "unverified summary reached the selected projection"
        );
    }

    let result = zen_agent_app::assemble_semantic_candidate_for_test(
        &rebuild,
        draft.clone(),
        &input,
        zen_agent_domain::SemanticRenderOutput {
            schema_revision: 1,
            summary: "References [fact:shareable.pending] [fact:shareable.rule]".into(),
        },
    )?;
    let zen_agent_app::SemanticCandidateAssemblyForTest::Accepted(selected) = result else {
        panic!("authorized citations were rejected");
    };
    assert!(
        selected.projection_payload.summary.protected_facts()
            == draft.projection_payload.summary.protected_facts()
    );
    in_runtime(|| async {
        let (dir, store) = constraint_store().await?;
        let model = CaptureModel::with_padding(12_000);
        let app = constraint_scene(
            dir.path(),
            store.clone(),
            model.clone(),
            9_000,
            Default::default(),
        )
        .await?;
        let session = app.session().start_session().await?;
        let sid = SessionId(uuid::Uuid::parse_str(&session.session_id)?);
        use zen_agent_domain::{
            FrontierProjectionPayloadV1, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
            TodoWriteOutcome,
        };
        use zen_agent_ports::{RuntimeEventStorePort, TurnInteractionStorePort};
        let update = |revision, text: &str| {
            serde_json::from_value(json!({
                "expected_revision":revision,"items":[{"id":"test-item","text":text,"status":"pending"}]
            }))
        };
        assert!(matches!(
            store
                .write_execution_todo(&sid, update(0, "original")?, false)
                .await?,
            TodoWriteOutcome::Updated(_)
        ));
        let goal = format!("current_task_goal:\n\n{} complete_goal", "x".repeat(300));
        submit_completed(&app, &sid, &goal).await?;
        submit_completed(&app, &sid, "only change src/test.rs").await?;
        let first = store
            .get_latest_session_projection(&sid)
            .await?
            .expect("validated fold");
        assert!(first.compressed_transcript.contains("complete_goal"));
        submit_completed(&app, &sid, "SEED_TOOL_P314").await?;
        let events = app
            .session()
            .list_runtime_events_after(session.session_id.clone(), 0)
            .await?;
        let view = zen_agent_domain::latest_context_attempt(
            &session.session_id,
            &events
                .iter()
                .map(|e| zen_agent_domain::ContextAttemptEvent {
                    session_id: &session.session_id,
                    sequence_no: e.sequence_no,
                    kind: &e.event_kind,
                    payload_json: &e.payload_json,
                })
                .collect::<Vec<_>>(),
            true,
        )
        .unwrap();
        assert_eq!(
            view.constraint_coverage,
            Some(zen_agent_domain::ConstraintCoverage {
                required: 1,
                verified: 1
            })
        );
        let next = store
            .get_latest_session_projection(&sid)
            .await?
            .expect("next fold");
        assert!(next.through_sequence_no > first.through_sequence_no);
        assert!(next
            .compressed_transcript
            .contains("only change src/test.rs"));
        let prior: FrontierProjectionPayloadV1 =
            serde_json::from_str(&first.compressed_transcript)?;
        let after: FrontierProjectionPayloadV1 = serde_json::from_str(&next.compressed_transcript)?;
        let required_keys = prior.summary.unresolved_keys();
        let visible_keys = after.summary.unresolved_keys();
        assert!(required_keys.iter().any(|k| k.starts_with("todo.item.")));
        assert!(required_keys.is_subset(&visible_keys));
        let incorrectly_completed = after
            .summary
            .completed_work
            .iter()
            .filter(|f| required_keys.contains(f.stable_key.as_str()))
            .count();
        assert_eq!(incorrectly_completed, 0);
        assert!(model.last_request_contains("complete_goal"));
        assert!(model.last_request_contains(FACT));
        {
            let requests = model.raw_requests.lock().unwrap();
            let messages = &requests.last().unwrap().messages;
            let system = messages
                .iter()
                .filter(|m| m.role == ModelMessageRole::System)
                .map(|m| m.content.as_str())
                .collect::<String>();
            assert_eq!(
                system
                    .matches("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1")
                    .count(),
                1
            );
            assert!(system.contains(&next.compressed_transcript));
            assert!(!system.contains(&first.compressed_transcript));
            assert!(messages.windows(2).any(|pair| pair[0].tool_calls.len() == 1
                && pair[1].tool_call_id.as_ref() == Some(&pair[0].tool_calls[0].tool_call_id)));
        }
        let checkpoint = store.get_latest_compaction_checkpoint(&sid).await?;
        assert!(matches!(
            store
                .write_execution_todo(&sid, update(1, "changed")?, false)
                .await?,
            TodoWriteOutcome::Updated(_)
        ));
        submit_completed(&app, &sid, RECENT).await?;
        assert!(model.last_request_contains("SEED_TOOL_P314"));
        assert!(model.last_request_contains(RECENT));
        assert!(store.get_latest_session_projection(&sid).await?.as_ref() == Some(&next));
        assert!(store.get_latest_compaction_checkpoint(&sid).await? == checkpoint);

        // A retrieval receipt whose source is no longer granted must stop
        // both the auxiliary renderer and a normal subsequent submission.
        let last = store
            .summarize_session_events(&sid)
            .await?
            .last_sequence_no
            .unwrap();
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: sid.clone(),
                sequence_no: last + 1,
                event_kind: RuntimeEventKind::KnowledgeRetrievalCompleted,
                payload_json: json!({"selected_hit_count":1,"citation_count":1,
                "rendered_bytes":10,"replay_sources":["revoked-receipt"],
                "selected_backend_ids":[],"state":"ready","reason_codes":[],
                "ready_backend_count":1,"zero_match_backend_count":0,"degraded_backend_count":0,
                "blocked_backend_count":0,"timeout_backend_count":0,"candidate_count":1,
                "latency_bucket":"fast","token_budget":128,"truncated":false})
                .to_string(),
                recorded_at: time::OffsetDateTime::now_utc(),
            })
            .await?;
        let calls =
            || model.raw_requests.lock().unwrap().len() + model.auxiliary.lock().unwrap().len();
        let before = calls();
        let result = app
            .session()
            .submit_prompt(session.session_id, "continue".into())
            .await;
        assert!(!result.is_ok_and(|turn| turn.task_lifecycle_state == "COMPLETED"));
        let unauthorized_refs = calls() - before;
        assert_eq!(unauthorized_refs, 0);
        assert!(store.get_latest_session_projection(&sid).await?.as_ref() == Some(&next));
        assert!(store.get_latest_compaction_checkpoint(&sid).await? == checkpoint);
        Ok(())
    })
}

#[test]
fn review_budget_refused_first_fold_keeps_the_explicit_goal() -> Result<()> {
    for separator in [" ", "\n\n"] {
        assert_refused_goal(separator)?;
    }
    Ok(())
}

fn assert_refused_goal(separator: &'static str) -> Result<()> {
    in_runtime(move || async move {
        let goal = format!(
            "current_task_goal:{separator}{} complete-goal",
            "x".repeat(14_000)
        );
        let (dir, store) = constraint_store().await?;
        let model = CaptureModel::with_padding(12_000);
        let app = constraint_scene(
            dir.path(),
            store.clone(),
            model.clone(),
            16_000,
            Default::default(),
        )
        .await?;
        let sid = SessionId(uuid::Uuid::parse_str(
            &app.session().start_session().await?.session_id,
        )?);
        submit_completed(&app, &sid, &goal).await?;
        drop(app);
        let app = constraint_scene(
            dir.path(),
            store.clone(),
            model.clone(),
            2600,
            Default::default(),
        )
        .await?;
        let result = app
            .session()
            .submit_prompt(sid.0.to_string(), RECENT.into())
            .await;
        assert!(
            !result.is_ok_and(|turn| turn.task_lifecycle_state == "COMPLETED"),
            "planned replay dropped the goal"
        );
        assert_eq!(model.raw_requests.lock().unwrap().len(), 1);
        assert!(store.get_latest_session_projection(&sid).await?.is_none());
        assert!(store
            .get_latest_compaction_checkpoint(&sid)
            .await?
            .is_none());
        let events = app
            .session()
            .list_runtime_events_after(sid.0.to_string(), 0)
            .await?;
        let guard: zen_agent_domain::ContextFinalGuardEvaluatedPayload = serde_json::from_str(
            &events
                .iter()
                .rev()
                .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
                .unwrap()
                .payload_json,
        )?;
        assert_eq!(guard.state, "context_exhausted");
        assert!(!guard.provider_call_allowed);
        Ok(())
    })
}
