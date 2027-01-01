#[path = "support/submit_frontier.rs"]
mod submit_frontier;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{
    execute_semantic_fold_for_test, plan_frontier_with_rebuild_context_for_test,
    FrontierPlanInputForTest, RuntimeTestBuilder, SemanticAttemptRegistry,
};
use zen_agent_domain::{
    resolve_semantic_fold_runtime, AssistantTurnCompletedPayload, CalibrationRolloutPolicy,
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, FrontierBaseIdentity,
    FrontierCandidateDraft, FrontierFactSection, FrontierFactSeed, FrontierFactSourceKind,
    FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput, FrontierRuntimeMode,
    InvocationMessageSpan, MessageIndexSpan, ModelMessage, RecallRolloutPolicy, ReplayFrame,
    ReplayFrameCoverage, ReplayFrameKind, ReplayProtection, ReplayProtectionReason, RuntimeEventId,
    RuntimeEventKind, RuntimeEventRecord, SemanticFoldAttemptState, SemanticFoldFallbackReason,
    SemanticFoldRuntimeConfig, SemanticFoldRuntimeInput, SemanticRenderInput, SemanticRenderOutput,
    SemanticRouteAllowlistEntry, SemanticRouteIdentity, SourceSequenceRange,
    UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    ModelAttemptContext, ModelRouteDescriptor, NormalizedProviderUsage, RuntimeEventStorePort,
    SemanticRenderPortOutcome, SemanticRenderPortResult, SemanticRendererPort,
};

#[derive(Clone, Copy)]
enum Outcome {
    Safe,
    ToolCall,
}

#[tokio::test]
async fn submit_prompt_product_path_uses_one_semantic_call_before_frontier_cas() -> Result<()> {
    let database_url = temp_database_url("product-submit");
    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = Arc::new(RecordingRenderer {
        calls: calls.clone(),
        outcome: Outcome::Safe,
    });
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_semantic_fold_runtime_config(config("default", false))
        .with_semantic_renderer(renderer)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&database_url, &started.session_id, 14).await?;
    let snapshot = app
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "current-user")
        .await?;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(snapshot.prompt_trace.semantic_fold_provider_call_count, 0);
    assert_eq!(snapshot.prompt_trace.frontier_cas_count, 0);
    let evidence = submit_frontier::submit(&app, &started.session_id, "current-user").await?;
    let messages = app.captured_messages_for_test();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let semantic = evidence.semantic_fold.expect("semantic evidence");
    assert_eq!(semantic.attempt_state.as_deref(), Some("succeeded"));
    assert_eq!(semantic.fallback_reason, None);
    assert_eq!(evidence.selection.as_deref(), Some("committed"));
    assert_eq!(evidence.cas_count, Some(1));
    assert_eq!(
        evidence
            .source_sequence_start
            .zip(evidence.source_sequence_end),
        Some((1, 29)),
        "committed frontier evidence must bind the candidate source range"
    );
    assert!(messages.iter().any(|message| {
        message.content.contains("semantic_fold_summary.v1")
            && message.content.contains("References [fact:")
    }));
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.content == "current-user")
            .count(),
        1
    );
    Ok(())
}

struct RecordingRenderer {
    calls: Arc<AtomicUsize>,
    outcome: Outcome,
}

#[async_trait]
impl SemanticRendererPort for RecordingRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        route()
    }

    async fn render(
        &self,
        request: ChatCompletionRequest,
        _expected_route: &SemanticRouteIdentity,
        _attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        assert!(request.tools.is_empty());
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(SemanticRenderPortResult {
            outcome: match self.outcome {
                Outcome::Safe => {
                    let input: SemanticRenderInput = serde_json::from_str(
                        &request
                            .messages
                            .last()
                            .expect("semantic user input")
                            .content,
                    )?;
                    SemanticRenderPortOutcome::Output(SemanticRenderOutput {
                        schema_revision: 1,
                        summary: semantic_summary(&input),
                    })
                }
                Outcome::ToolCall => SemanticRenderPortOutcome::UnexpectedToolCall,
            },
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(40),
                output_tokens: Some(8),
                total_tokens: Some(48),
            }),
            latency_micros: 100,
        })
    }
}

fn semantic_summary(input: &SemanticRenderInput) -> String {
    let mut stable_keys = Vec::new();
    if let Some(goal) = &input.goal {
        stable_keys.push(goal.stable_key.as_str());
    }
    for facts in [
        input.constraints.as_slice(),
        input.decisions.as_slice(),
        input.completed_work.as_slice(),
        input.remaining_work.as_slice(),
        input.material_outcomes.as_slice(),
        input.errors_and_risks.as_slice(),
    ] {
        stable_keys.extend(facts.iter().map(|fact| fact.stable_key.as_str()));
    }
    stable_keys.extend(
        input
            .durable_references
            .iter()
            .map(|reference| reference.stable_key.as_str()),
    );
    format!(
        "References {}",
        stable_keys
            .into_iter()
            .map(|key| format!("[fact:{key}]"))
            .collect::<Vec<_>>()
            .join(" ")
    )
}

#[tokio::test]
async fn explicit_canary_calls_tools_empty_renderer_once_and_selects_trusted_rebuild() -> Result<()>
{
    let (deterministic, rebuild, facts) = fixture()?;
    let store = store().await?;
    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = RecordingRenderer {
        calls: calls.clone(),
        outcome: Outcome::Safe,
    };
    let result = execute_semantic_fold_for_test(
        &config("workspace-m5", false),
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "invocation-a",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(result.semantic_provider_call_count, 1);
    assert_eq!(result.attempt_state, SemanticFoldAttemptState::Succeeded);
    assert_eq!(result.fallback_reason, None);
    assert!(result.outbound.is_some());
    assert!(result.telemetry.is_some());
    assert_ne!(
        result.selected_draft.encoded_projection,
        deterministic.encoded_projection
    );
    assert_eq!(result.selected_draft.base, deterministic.base);
    assert_eq!(
        result.selected_draft.checkpoint_delta,
        deterministic.checkpoint_delta
    );
    Ok(())
}

#[tokio::test]
async fn disabled_mismatch_and_tool_call_complete_through_exact_deterministic_fallback(
) -> Result<()> {
    for (config, renderer_outcome, workspace, expected_state, expected_reason, expected_calls) in [
        (
            SemanticFoldRuntimeConfig::default(),
            Outcome::Safe,
            "workspace-m5",
            SemanticFoldAttemptState::NotEvaluated,
            SemanticFoldFallbackReason::Disabled,
            0,
        ),
        (
            config("another-workspace", false),
            Outcome::Safe,
            "workspace-m5",
            SemanticFoldAttemptState::PreflightDenied,
            SemanticFoldFallbackReason::WorkspaceNotAllowlisted,
            0,
        ),
        (
            config("workspace-m5", false),
            Outcome::ToolCall,
            "workspace-m5",
            SemanticFoldAttemptState::FellBack,
            SemanticFoldFallbackReason::UnexpectedToolCall,
            1,
        ),
    ] {
        let (deterministic, rebuild, facts) = fixture()?;
        let expected = serde_json::to_vec(&deterministic)?;
        let store = store().await?;
        let calls = Arc::new(AtomicUsize::new(0));
        let renderer = RecordingRenderer {
            calls: calls.clone(),
            outcome: renderer_outcome,
        };
        let result = execute_semantic_fold_for_test(
            &config,
            Some(&renderer),
            &store,
            None,
            workspace,
            "invocation-b",
            &rebuild,
            deterministic,
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(calls.load(Ordering::SeqCst), expected_calls);
        assert_eq!(result.attempt_state, expected_state);
        assert_eq!(result.fallback_reason, Some(expected_reason));
        assert_eq!(serde_json::to_vec(&result.selected_draft)?, expected);
    }
    Ok(())
}

#[tokio::test]
async fn one_registry_never_allows_a_second_provider_call() -> Result<()> {
    let (deterministic, rebuild, facts) = fixture()?;
    let store = store().await?;
    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = RecordingRenderer {
        calls: calls.clone(),
        outcome: Outcome::Safe,
    };
    let mut registry = SemanticAttemptRegistry::default();
    let first = execute_semantic_fold_for_test(
        &config("workspace-m5", false),
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "invocation-c",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut registry,
    )
    .await?;
    assert_eq!(first.attempt_state, SemanticFoldAttemptState::Succeeded);
    let second = execute_semantic_fold_for_test(
        &config("workspace-m5", false),
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "invocation-c",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut registry,
    )
    .await?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(second.semantic_provider_call_count, 0);
    assert_eq!(
        second.fallback_reason,
        Some(SemanticFoldFallbackReason::DuplicateCandidate)
    );
    assert_eq!(second.selected_draft, deterministic);
    Ok(())
}

#[tokio::test]
async fn semantic_fold_rollback_keeps_guards_and_other_policies_stable() -> Result<()> {
    let recall = RecallRolloutPolicy::release_default();
    let calibration = CalibrationRolloutPolicy::release_default();
    let frontier = FrontierPlanningPolicy::v0191_default();
    let unchanged = (recall.clone(), calibration.clone(), frontier);
    let (deterministic, rebuild, facts) = fixture()?;
    let store = store().await?;
    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = RecordingRenderer {
        calls: calls.clone(),
        outcome: Outcome::Safe,
    };

    let enabled = config("workspace-m5", false);
    let first_decision = runtime_decision(&enabled, "workspace-m5");
    assert!(first_decision.semantic_final_guard_required);
    assert!(first_decision.main_final_guard_required);
    let first = execute_semantic_fold_for_test(
        &enabled,
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "rollback-enabled",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(first.semantic_provider_call_count, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let killed = config("workspace-m5", true);
    let second_decision = runtime_decision(&killed, "workspace-m5");
    assert!(second_decision.semantic_final_guard_required);
    assert!(second_decision.main_final_guard_required);
    let second = execute_semantic_fold_for_test(
        &killed,
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "rollback-killed",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(second.semantic_provider_call_count, 0);
    assert_eq!(second.selected_draft, deterministic);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let removed = config("another-workspace", false);
    let third_decision = runtime_decision(&removed, "workspace-m5");
    assert!(third_decision.semantic_final_guard_required);
    assert!(third_decision.main_final_guard_required);
    let third = execute_semantic_fold_for_test(
        &removed,
        Some(&renderer),
        &store,
        None,
        "workspace-m5",
        "rollback-opt-out",
        &rebuild,
        deterministic.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(third.semantic_provider_call_count, 0);
    assert_eq!(third.selected_draft, deterministic);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!((recall, calibration, frontier), unchanged);
    Ok(())
}

fn runtime_decision(
    config: &SemanticFoldRuntimeConfig,
    workspace_id: &str,
) -> zen_agent_domain::SemanticFoldRuntimeDecision {
    resolve_semantic_fold_runtime(SemanticFoldRuntimeInput {
        globally_enabled: config.enabled,
        kill_switch: config.kill_switch,
        workspace_id,
        workspace_allowlist: &config.workspace_allowlist,
        route_id: "primary",
        provider_id: "provider-a",
        model_id: "model-a",
        route_allowlist: &config.route_allowlist,
        policy_id: Some("shareable-v1"),
        policy_revision: Some(1),
        fallback_route_index: None,
    })
}

fn config(workspace: &str, kill_switch: bool) -> SemanticFoldRuntimeConfig {
    SemanticFoldRuntimeConfig {
        enabled: true,
        kill_switch,
        workspace_allowlist: vec![workspace.into()],
        route_allowlist: vec![SemanticRouteAllowlistEntry {
            route_id: "primary".into(),
            provider_id: "provider-a".into(),
            model_id: "model-a".into(),
            data_processing_policy_id: "shareable-v1".into(),
            data_processing_policy_revision: 1,
        }],
    }
}

fn route() -> ModelRouteDescriptor {
    ModelRouteDescriptor::from_provider_status(
        "primary",
        "provider-a",
        "model-a",
        true,
        true,
        Some(8_000),
        Duration::from_secs(30),
        Duration::from_secs(30),
    )
}

async fn store() -> Result<SqliteRuntimeStateStore> {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-semantic-runtime-{}.sqlite3",
        Uuid::new_v4()
    ));
    SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        path.to_string_lossy().replace('\\', "/")
    ))
    .await
}

fn fixture() -> Result<(
    FrontierCandidateDraft,
    zen_agent_app::FrontierSemanticRebuildContextForTest,
    Vec<FrontierFactSeed>,
)> {
    let messages = vec![
        ModelMessage::user("old-1"),
        ModelMessage::assistant("old-2"),
        ModelMessage::user("old-3"),
        ModelMessage::assistant("old-4"),
        ModelMessage::user("old-5"),
        ModelMessage::assistant("old-6"),
        ModelMessage::user("recent-user"),
        ModelMessage::assistant("recent-answer"),
        ModelMessage::user("current-user"),
    ];
    let frames = vec![
        frame(1, 2, 0, 2, ReplayProtection::Foldable)?,
        frame(3, 4, 2, 4, ReplayProtection::Foldable)?,
        frame(5, 6, 4, 6, ReplayProtection::Foldable)?,
        frame(
            7,
            8,
            6,
            8,
            ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange),
        )?,
        ReplayFrame {
            coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
            kind: ReplayFrameKind::CurrentInput,
            estimated_units: 10,
            protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
            message_span: Some(MessageIndexSpan::new(8, 9)?),
        },
    ];
    let facts = vec![FrontierFactSeed {
        section: FrontierFactSection::Goal,
        stable_key: "shareable.goal.primary".into(),
        value: "deliver the canary".into(),
        source_range: SourceSequenceRange::new(1, 4)?,
        source_kind: FrontierFactSourceKind::RuntimeEventProjection,
    }];
    let before_request = ChatCompletionRequest {
        messages: messages.clone(),
        tools: vec![],
    };
    let envelope = ContextBudgetEnvelope {
        provider_window_units: 2_000,
        effective_window_units: 2_000,
        requested_output_units: 500,
        output_reserve_units: 500,
        provider_input_capacity_units: 1_500,
        tool_schema_reserve_units: 0,
        protocol_overhead_units: 20,
        safety_margin_units: 0,
        hard_input_limit_units: 1_000,
        candidate_capacity_units: 980,
        soft_trigger_units: 500,
        estimator_revision: 1,
        degraded_reason: None,
    };
    let context_policy = ContextBudgetPolicy::legacy_default();
    let planned = plan_frontier_with_rebuild_context_for_test(FrontierPlanInputForTest {
        base: FrontierBaseIdentity::Absent {
            session_id: zen_agent_domain::SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m5".into(),
            bootstrap_start_sequence_no: 1,
        },
        projection: FrontierProjectionInput::Absent,
        frames: &frames,
        messages: &messages,
        fact_seeds: &facts,
        before_request: &before_request,
        envelope: &envelope,
        context_policy: &context_policy,
        frontier_policy: FrontierPlanningPolicy::v0191_default(),
    })?;
    let FrontierPlanDecision::Candidate(draft) = planned.decision else {
        panic!("candidate")
    };
    Ok((draft, planned.rebuild.unwrap(), facts))
}

fn frame(
    start: i64,
    end: i64,
    message_start: usize,
    message_end: usize,
    protection: ReplayProtection,
) -> Result<ReplayFrame> {
    Ok(ReplayFrame {
        coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(start, end)?),
        kind: ReplayFrameKind::CompletedTurn,
        estimated_units: 100,
        protection,
        message_span: Some(MessageIndexSpan::new(message_start, message_end)?),
    })
}

async fn seed_long_history(database_url: &str, session_id: &str, turns: usize) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let session_id = zen_agent_domain::SessionId(Uuid::parse_str(session_id)?);
    let mut sequence_no = store
        .summarize_session_events(&session_id)
        .await?
        .last_sequence_no
        .unwrap_or(0)
        + 1;
    for turn in 0..turns {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: format!("turn-{turn}"),
                    prompt_text: format!("history-{turn}-{}", "x".repeat(2_000)),
                })?,
                recorded_at: time::OffsetDateTime::from_unix_timestamp(
                    1_800_000_000 + sequence_no,
                )?,
            })
            .await?;
        sequence_no += 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::AssistantTurnCompleted,
                payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: format!("task-{turn}"),
                    turn_id: format!("turn-{turn}"),
                    assistant_text: format!("assistant-{turn}-{}", "y".repeat(2_000)),
                })?,
                recorded_at: time::OffsetDateTime::from_unix_timestamp(
                    1_800_000_000 + sequence_no,
                )?,
            })
            .await?;
        sequence_no += 1;
    }
    Ok(())
}

fn temp_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-semantic-{name}-{}.sqlite3",
        Uuid::new_v4()
    ));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn review_budget_retries_the_deterministic_frontier_before_dispatch() -> Result<()> {
    use zen_agent_domain::{ContextFinalGuardEvaluatedPayload, ContextReductionPolicy};
    use zen_agent_ports::ContextProjectionStorePort;
    let mut padding = 0;
    for semantic in [false, true] {
        let url = temp_database_url("budget-between");
        let calls = Arc::new(AtomicUsize::new(0));
        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(url.clone())
            .with_context_budget_policy(ContextBudgetPolicy {
                max_context_units: Some(16000),
                ..Default::default()
            })
            .with_context_reduction_policy(ContextReductionPolicy {
                global_context_planner_enabled: false,
                global_context_planner_shadow_enabled: false,
                composable_reduction_pipeline_enabled: false,
                ..Default::default()
            })
            .with_frontier_release_default(FrontierRuntimeMode::Bounded)
            .with_semantic_fold_runtime_config(config("default", !semantic))
            .with_semantic_renderer(Arc::new(RecordingRenderer {
                calls: calls.clone(),
                outcome: Outcome::Safe,
            }))
            .build_memory_aware()
            .await?;
        let session = app.session().start_session().await?.session_id;
        seed_long_history(&url, &session, 14).await?;
        let sid = zen_agent_domain::SessionId(Uuid::parse_str(&session)?);
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let current = format!("current-user{}", "x".repeat(padding));
        let result = app
            .session()
            .submit_prompt(session.clone(), current.clone())
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(semantic));
        let events = app.session().list_runtime_events_after(session, 0).await?;
        let guard: ContextFinalGuardEvaluatedPayload = serde_json::from_str(
            &events
                .iter()
                .rev()
                .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
                .unwrap()
                .payload_json,
        )?;
        assert!(
            guard.provider_call_allowed,
            "deterministic candidate was skipped ({semantic})"
        );
        assert_eq!(result?.task_lifecycle_state, "COMPLETED");
        let record = store
            .get_latest_session_projection(&sid)
            .await?
            .expect("deterministic CAS");
        assert!(!record
            .compressed_transcript
            .contains("semantic_fold_summary.v1"));
        assert!(app
            .captured_messages_for_test()
            .iter()
            .any(|m| m.content.contains(&record.compressed_transcript)));
        assert!(app
            .captured_messages_for_test()
            .iter()
            .any(|m| m.content == current));
        let frontier = guard.context_control_evidence_v2.unwrap().frontier.unwrap();
        assert_eq!(frontier.cas_count, Some(1));
        let margin = guard.hard_input_limit_units - guard.estimated_input_units;
        if semantic {
            assert!(margin < 20);
            let fold = frontier.semantic_fold.unwrap();
            assert_eq!(fold.attempt_state.as_deref(), Some("fell_back"));
            assert_eq!(fold.fallback_reason.as_deref(), Some("final_guard_blocked"));
        } else {
            // Leave less than the cost of even one extra V1 citation.
            padding = (margin - 8) as usize * 4;
        }
    }
    Ok(())
}

struct ConcurrentRenderer {
    recorder: RecordingRenderer,
    through: i64,
    store: SqliteRuntimeStateStore,
}

#[async_trait]
impl SemanticRendererPort for ConcurrentRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        route()
    }

    async fn render(
        &self,
        request: ChatCompletionRequest,
        route: &SemanticRouteIdentity,
        attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        use zen_agent_domain::{
            CompactionCheckpointRecord, CompressionLayer, DeterministicFoldSummaryV1, FrontierFact,
            FrontierProjectionPayloadV1, SessionContextProjectionId,
            SessionContextProjectionRecord,
        };
        use zen_agent_ports::{
            ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand,
            FrontierCommitOutcome, SessionStorePort,
        };
        let session = self
            .store
            .list_sessions(zen_agent_ports::SessionListQuery {
                limit: 1,
                status_filter: None,
            })
            .await?
            .pop()
            .unwrap();
        let through = self.through;
        let id = SessionContextProjectionId(Uuid::new_v4());
        let mut summary = DeterministicFoldSummaryV1::empty();
        summary.durable_references.push(FrontierFact {
            stable_key: "runtime_history".into(),
            value: format!("durable events 1..{through}"),
            source_range: SourceSequenceRange::new(1, through)?,
        });
        let body = serde_json::to_string(&FrontierProjectionPayloadV1 {
            schema_version: 1,
            source_first_sequence_no: 1,
            source_last_sequence_no: through,
            source_event_count: through as usize,
            summary,
        })?;
        let checkpoint = CompactionCheckpointRecord::new(
            session.session_id.clone(),
            CompressionLayer::PromptReplay,
            "deterministic_frontier_v1",
            1,
            through,
            4096,
            body.len(),
            1024,
            body.len().div_ceil(4),
            "frontier_summary_v1",
            "folded_contiguous_prefix",
            Some(id.0.to_string()),
            None,
        )?;
        let result = self
            .store
            .compare_and_advance_session_frontier(FrontierCommitCommand {
                expected: ExpectedFrontier::Absent {
                    session_id: session.session_id.clone(),
                    workspace_id: session.workspace_id.clone(),
                },
                candidate_projection: SessionContextProjectionRecord {
                    projection_id: id,
                    session_id: session.session_id,
                    workspace_id: session.workspace_id,
                    through_sequence_no: through,
                    source_first_sequence_no: 1,
                    source_last_sequence_no: through,
                    source_event_count: through as usize,
                    compression_reason: "deterministic_frontier_v1".into(),
                    compressed_transcript: body,
                    created_at: checkpoint.evidence.created_at,
                    updated_at: checkpoint.evidence.created_at,
                },
                candidate_checkpoint: checkpoint,
            })
            .await?;
        assert!(matches!(result, FrontierCommitOutcome::Advanced { .. }));
        self.recorder.render(request, route, attempt).await
    }
}

#[tokio::test]
async fn conflict_remeasures_frozen_suffix_without_second_renderer_call() -> Result<()> {
    run_conflict(3).await
}

#[tokio::test]
async fn conflict_reuses_winner_covering_entire_target_without_advancing() -> Result<()> {
    run_conflict(29).await
}

async fn run_conflict(through: i64) -> Result<()> {
    use zen_agent_ports::ContextProjectionStorePort;
    let url = temp_database_url("conflict");
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let calls = Arc::new(AtomicUsize::new(0));
    let renderer = Arc::new(ConcurrentRenderer {
        through,
        recorder: RecordingRenderer {
            calls: calls.clone(),
            outcome: Outcome::Safe,
        },
        store: store.clone(),
    });
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_semantic_fold_runtime_config(config("default", false))
        .with_semantic_renderer(renderer)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&url, &started.session_id, 14).await?;
    let evidence = submit_frontier::submit(&app, &started.session_id, "current-user").await?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    if through == 29 {
        assert_eq!(evidence.cas_count, Some(1));
        assert_eq!(evidence.selection.as_deref(), Some("pre_frontier"));
        assert_eq!(
            evidence
                .source_sequence_start
                .zip(evidence.source_sequence_end),
            Some((1, 29))
        );
    } else {
        assert_eq!(evidence.cas_count, Some(2));
        assert_eq!(evidence.selection.as_deref(), Some("recomputed_committed"));
        assert_eq!(
            evidence
                .source_sequence_start
                .zip(evidence.source_sequence_end),
            Some((4, 29))
        );
    }
    let sid = zen_agent_domain::SessionId(Uuid::parse_str(&started.session_id)?);
    let winner = store.get_latest_session_projection(&sid).await?.unwrap();
    assert_eq!(winner.through_sequence_no, 29);
    assert!(!winner
        .compressed_transcript
        .contains("semantic_fold_summary.v1"));
    assert!(app
        .captured_messages_for_test()
        .iter()
        .any(|m| m.content.contains(&winner.compressed_transcript)));
    let checkpoint = store
        .get_frontier_checkpoint_by_projection_id(&winner.projection_id)
        .await?
        .unwrap();
    assert_eq!(
        checkpoint.evidence.source_sequence_start,
        if through == 29 { 1 } else { 4 }
    );
    assert_eq!(checkpoint.evidence.source_sequence_end, 29);
    Ok(())
}

#[tokio::test]
async fn mismatched_checkpoint_never_reaches_provider_or_rebuild_after_restart() -> Result<()> {
    use zen_agent_ports::ContextProjectionStorePort;
    let url = temp_database_url("mismatched");
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    seed_long_history(&url, &started.session_id, 14).await?;
    submit_frontier::submit(&app, &started.session_id, "current-user").await?;
    drop(app);
    let sid = zen_agent_domain::SessionId(Uuid::parse_str(&started.session_id)?);
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let row = store.get_latest_session_projection(&sid).await?.unwrap();
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let changed=sqlx::query("UPDATE compaction_checkpoints SET output_bytes=output_bytes+1 WHERE source_projection_id=?1")
        .bind(row.projection_id.0.to_string()).execute(&pool).await?;
    assert_eq!(changed.rows_affected(), 1);
    let before = store
        .get_frontier_checkpoint_by_projection_id(&row.projection_id)
        .await?;
    for mode in [
        FrontierRuntimeMode::Bounded,
        FrontierRuntimeMode::Shadow,
        FrontierRuntimeMode::Legacy,
    ] {
        let app = RuntimeTestBuilder::sqlite()
            .with_database_url(url.clone())
            .with_frontier_release_default(mode)
            .build_memory_aware()
            .await?;
        let snapshot = app
            .build_prompt_context_snapshot_for_test(started.session_id.clone(), "inspect")
            .await?;
        assert_eq!(snapshot.prompt_trace.frontier_cas_count, 0);
        let _ = app
            .submit_prompt_and_capture_messages(started.session_id.clone(), "after-restart".into())
            .await;
        assert!(app.captured_messages_for_test().is_empty());
        assert!(store.get_latest_session_projection(&sid).await?.as_ref() == Some(&row));
        assert!(
            store
                .get_frontier_checkpoint_by_projection_id(&row.projection_id)
                .await?
                == before
        );
    }
    Ok(())
}

#[tokio::test]
async fn coalesced_reply_declines_stale_index_before_first_cas() -> Result<()> {
    use zen_agent_ports::ContextProjectionStorePort;
    let url = temp_database_url("coalesced");
    let calls = Arc::new(AtomicUsize::new(0));
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_semantic_fold_runtime_config(config("default", false))
        .with_semantic_renderer(Arc::new(RecordingRenderer {
            calls: calls.clone(),
            outcome: Outcome::Safe,
        }))
        .build_memory_aware()
        .await?;
    let started = app.session().start_session().await?;
    let sid = zen_agent_domain::SessionId(Uuid::parse_str(&started.session_id)?);
    seed_long_history(&url, &started.session_id, 14).await?;
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    store
        .append_event(RuntimeEventRecord {
            session_id: sid.clone(),
            event_id: RuntimeEventId(Uuid::new_v4()),
            sequence_no: 30,
            event_kind: RuntimeEventKind::TaskStateChanged,
            payload_json: serde_json::to_string(&zen_agent_domain::TaskStateChangedPayload {
                task_id: "task-13".into(),
                from_state: "running".into(),
                to_state: "completed".into(),
                reason: "assistant reply persisted".into(),
            })?,
            recorded_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    let evidence = submit_frontier::submit(&app, &started.session_id, "current-user").await?;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(evidence.cas_count, Some(1));
    assert_eq!(evidence.selection.as_deref(), Some("committed"));
    assert_eq!(
        evidence.semantic_fold.unwrap().attempt_state.as_deref(),
        Some("fell_back")
    );
    let row = store.get_latest_session_projection(&sid).await?.unwrap();
    assert!(row.compressed_transcript.contains("shareable.latest_reply"));
    assert!(!row
        .compressed_transcript
        .contains("semantic_fold_summary.v1"));
    assert!(app
        .captured_messages_for_test()
        .iter()
        .any(|m| m.content.contains(&row.compressed_transcript)));
    Ok(())
}
