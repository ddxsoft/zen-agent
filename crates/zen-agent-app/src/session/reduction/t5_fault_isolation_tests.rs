use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{SqliteFrontierFaultPoint, SqliteRuntimeStateStore};
use zen_agent_domain::*;
use zen_agent_ports::{
    ContextGuardStorePort, ContextProjectionStorePort, ExpectedFrontier, FrontierCommitCommand,
    ModelAttemptContext, ModelRouteDescriptor, NormalizedProviderUsage, RuntimeEventStorePort,
    SemanticRenderPortOutcome, SemanticRenderPortResult, SemanticRendererPort,
    SessionProjectionRowToken,
};

use crate::session::workflow::{
    bounded_frontier::{select_frontier_messages, FrontierCandidateRegistry},
    compression::{
        stub_llm_compaction_summary, CompactionSummarizerRequest, CompactionSummarizerResult,
    },
    frontier::{
        materialize_frontier_candidate, plan_frontier_with_rebuild_context, FrontierPlanInput,
        FrontierSemanticRebuildContext,
    },
    frontier_commit::{
        commit_frontier_with_recompute, FrontierCommitAttempt, FrontierCommitCoordinatorDecision,
        FrontierCommitCoordinatorInput, FrontierConflictRecomputeStep,
    },
    llm_compaction_integration::{
        apply_llm_compaction_summary, ApplyLlmCompactionInput, LlmCompactionSummarizer,
    },
    semantic_fold::{
        apply_semantic_breaker_observation, execute_semantic_fold, SemanticAttemptRegistry,
        SemanticBreakerObservation,
    },
};

struct Fixture {
    app: crate::ZenAgentApp,
    store: SqliteRuntimeStateStore,
    db_path: std::path::PathBuf,
    session_id: SessionId,
    semantic_keys: Vec<SemanticFoldBreakerRecord>,
    _dir: tempfile::TempDir,
}

#[derive(Debug, PartialEq, Eq)]
struct FaultStates {
    guard: ContextGuardState,
    llm: LlmCompactionBreakerRecord,
    frontier: FrontierStoreBreakerRecord,
    semantic: Vec<SemanticFoldBreakerRecord>,
}

#[derive(Clone, Copy)]
enum FaultDomain {
    Guard,
    Llm,
    Frontier,
    Semantic,
}

impl FaultStates {
    fn assert_other_domains_unchanged(&self, after: &Self, changed: FaultDomain) {
        if !matches!(changed, FaultDomain::Guard) {
            assert_eq!(after.guard, self.guard, "unrelated ContextGuard changed");
        }
        if !matches!(changed, FaultDomain::Llm) {
            assert_eq!(after.llm, self.llm, "unrelated LLM breaker changed");
        }
        if !matches!(changed, FaultDomain::Frontier) {
            assert_eq!(
                after.frontier, self.frontier,
                "unrelated Frontier breaker changed"
            );
        }
        if matches!(changed, FaultDomain::Semantic) {
            assert_eq!(
                after.semantic[1..],
                self.semantic[1..],
                "unrelated semantic identity changed"
            );
        } else {
            assert_eq!(
                after.semantic, self.semantic,
                "unrelated semantic breaker changed"
            );
        }
    }
}

impl Fixture {
    async fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("isolation.sqlite3");
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &db_path,
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        let app = crate::RuntimeBuilder::sqlite_defaults()
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(dir.path().join("workspace"))
            .with_frontier_release_default(FrontierRuntimeMode::Legacy)
            .with_context_budget_policy(ContextBudgetPolicy {
                max_context_units: Some(8_000),
                ..ContextBudgetPolicy::legacy_default()
            })
            .with_context_reduction_policy(ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                compaction_trigger_percent: 70,
                hard_limit_percent: 90,
                ..ContextReductionPolicy::default()
            })
            .build()
            .await?;
        let started = app.session().start_session().await?;
        assert_eq!(started.workspace_id, "default");
        let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
        let now = OffsetDateTime::now_utc() - Duration::seconds(120);
        // Nonzero histories detect accidental resets as well as increments.
        store
            .upsert_context_guard_state(
                ContextGuardState::new(session_id.clone(), now).record_compaction_failure(
                    &ContextReductionPolicy::default(),
                    44,
                    "historical_failure",
                    now,
                ),
            )
            .await?;
        let mut llm = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
        llm.consecutive_failures = 1;
        store.upsert_llm_compaction_breaker(llm).await?;
        let mut frontier = FrontierStoreBreakerRecord::new(session_id.clone(), true, now);
        frontier.consecutive_failures = 1;
        store.upsert_frontier_store_breaker(frontier).await?;
        let primary = SemanticFoldBreakerRecord::new(
            "default",
            "primary",
            "provider-a",
            "model-a",
            "shareable-v1",
            1,
            true,
            now,
        );
        let mut semantic_keys = vec![primary.clone()];
        // Change each element of the six-part identity independently.
        for field in 0..6 {
            let mut other = primary.clone();
            match field {
                0 => other.workspace_id = "other-workspace".into(),
                1 => other.route_id = "other-route".into(),
                2 => other.provider_id = "other-provider".into(),
                3 => other.model_id = "other-model".into(),
                4 => other.data_processing_policy_id = "other-policy".into(),
                _ => other.data_processing_policy_revision = 2,
            }
            semantic_keys.push(other);
        }
        for record in &mut semantic_keys {
            record.consecutive_failures = 1;
            store.upsert_semantic_fold_breaker(record.clone()).await?;
        }
        Ok(Self {
            app,
            store,
            db_path,
            session_id,
            semantic_keys,
            _dir: dir,
        })
    }

    async fn states(&self, store: &SqliteRuntimeStateStore) -> Result<FaultStates> {
        let mut semantic = Vec::new();
        for key in &self.semantic_keys {
            semantic.push(
                store
                    .get_semantic_fold_breaker(
                        &key.workspace_id,
                        &key.route_id,
                        &key.provider_id,
                        &key.model_id,
                        &key.data_processing_policy_id,
                        key.data_processing_policy_revision,
                    )
                    .await?
                    .expect("seeded semantic identity"),
            );
        }
        Ok(FaultStates {
            guard: store
                .get_context_guard_state(&self.session_id)
                .await?
                .expect("guard"),
            llm: store
                .get_llm_compaction_breaker(&self.session_id)
                .await?
                .expect("LLM breaker"),
            frontier: store
                .get_frontier_store_breaker(&self.session_id)
                .await?
                .expect("Frontier breaker"),
            semantic,
        })
    }

    async fn reopened_states(&self) -> Result<FaultStates> {
        // Observe committed state through a separate SQLite connection, not returned records.
        self.states(&self.reopen().await?).await
    }

    async fn reopen(&self) -> Result<SqliteRuntimeStateStore> {
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &self.db_path,
            ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await
    }
}

#[tokio::test]
async fn capacity_guard_uses_session_pipeline_without_mutating_other_domains() -> Result<()> {
    let f = Fixture::new().await?;
    let mut guard = f
        .store
        .get_context_guard_state(&f.session_id)
        .await?
        .unwrap();
    guard.compaction_disabled = true;
    guard.consecutive_compaction_failures = 3;
    f.store.upsert_context_guard_state(guard).await?;
    let before = f.reopened_states().await?;

    let result = f
        .app
        .session()
        .submit_prompt(
            f.session_id.0.to_string(),
            "capacity pressure ".repeat(2_000),
        )
        .await;
    let events = f.store.list_session_events_after(&f.session_id, 0).await?;
    assert!(!events
        .iter()
        .any(|e| e.event_kind == RuntimeEventKind::ModelCallStarted));
    assert!(
        events
            .iter()
            .any(|e| e.event_kind == RuntimeEventKind::ContextSignalEmitted
                && e.payload_json.contains("compaction_disabled_hard_limit")),
        "capacity failure must reach persisted guard diagnostics"
    );
    assert_eq!(result?.task_lifecycle_state, "FAILED");
    let after = f.reopened_states().await?;
    assert!(after.guard.compaction_disabled);
    assert!(
        after.guard.consecutive_compaction_failures > before.guard.consecutive_compaction_failures
    );
    assert_eq!(
        after.guard.last_failure_reason.as_deref(),
        Some("compaction_disabled_hard_limit")
    );
    before.assert_other_domains_unchanged(&after, FaultDomain::Guard);
    Ok(())
}

#[derive(Default)]
struct ControlledSummarizer {
    fail: AtomicBool,
    calls: AtomicUsize,
}

#[async_trait]
impl LlmCompactionSummarizer for ControlledSummarizer {
    async fn summarize(
        &self,
        request: CompactionSummarizerRequest,
    ) -> Result<CompactionSummarizerResult> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        anyhow::ensure!(
            !self.fail.load(Ordering::SeqCst),
            "injected provider failure"
        );
        stub_llm_compaction_summary(&request, "LLM COMPACTION CHECKPOINT")
    }
}

async fn compact(
    f: &Fixture,
    summarizer: &ControlledSummarizer,
    now: OffsetDateTime,
) -> Result<crate::session::workflow::llm_compaction_integration::ApplyLlmCompactionOutput> {
    apply_llm_compaction_summary(
        &f.store,
        summarizer,
        ApplyLlmCompactionInput {
            session_id: f.session_id.clone(),
            decision_layer: CompressionLayer::PromptReplay,
            checkpoint_id: None,
            deterministic_summary_text: "DETERMINISTIC FALLBACK".into(),
            summarizer_request: CompactionSummarizerRequest {
                layer: CompressionLayer::PromptReplay,
                source_sequence_start: 1,
                source_sequence_end: 6,
                source_summaries: vec!["historical context".into()],
                retention_policy: "retain_fact".into(),
                dropped_policy: "drop_noise".into(),
                max_input_units: 500,
                max_output_units: 100,
                provider_label: Some("provider-a".into()),
                model_label: Some("model-a".into()),
            },
            policy: &LlmCompactionPolicy {
                enabled: true,
                mode: LlmCompactionMode::LlmAssisted,
                ..LlmCompactionPolicy::default()
            },
            breaker_policy: &LlmCompactionBreakerPolicy {
                failure_threshold: 2,
                ..LlmCompactionBreakerPolicy::default()
            },
            provider_label: Some("provider-a".into()),
            model_label: Some("model-a".into()),
            now,
        },
    )
    .await
}

#[tokio::test]
async fn llm_failure_and_cooldown_recovery_persist_without_mutating_other_domains() -> Result<()> {
    let f = Fixture::new().await?;
    let before = f.reopened_states().await?;
    let summarizer = ControlledSummarizer::default();
    summarizer.fail.store(true, Ordering::SeqCst);
    let now = OffsetDateTime::now_utc();
    let failed = compact(&f, &summarizer, now).await?;
    assert_eq!(failed.summary_text, "DETERMINISTIC FALLBACK");
    assert_eq!(
        failed.fallback_reason.as_deref(),
        Some("provider_unavailable")
    );
    let opened = f.reopened_states().await?;
    assert_eq!(opened.llm.state, LlmCompactionBreakerState::Open);
    assert_eq!(opened.llm.consecutive_failures, 2);
    before.assert_other_domains_unchanged(&opened, FaultDomain::Llm);

    let blocked = compact(&f, &summarizer, now + Duration::seconds(1)).await?;
    assert_eq!(blocked.fallback_reason.as_deref(), Some("breaker_open"));
    assert_eq!(summarizer.calls.load(Ordering::SeqCst), 1);
    summarizer.fail.store(false, Ordering::SeqCst);
    let recovered = compact(&f, &summarizer, now + Duration::seconds(61)).await?;
    assert_eq!(recovered.mode, LlmCompactionMode::LlmAssisted);
    assert_eq!(recovered.fallback_reason, None);
    assert_eq!(summarizer.calls.load(Ordering::SeqCst), 2);
    let after = f.reopened_states().await?;
    assert_eq!(after.llm.state, LlmCompactionBreakerState::Closed);
    assert_eq!(after.llm.consecutive_failures, 0);
    assert_eq!(
        f.store
            .get_latest_llm_compaction_attempt(&f.session_id)
            .await?
            .unwrap()
            .result_state,
        LlmCompactionAttemptState::Succeeded
    );
    before.assert_other_domains_unchanged(&after, FaultDomain::Llm);
    Ok(())
}

struct NoConflictRecompute;

#[async_trait]
impl FrontierConflictRecomputeStep for NoConflictRecompute {
    async fn reload_and_recompute(
        &mut self,
        _: Option<SessionProjectionRowToken>,
        _: &mut ReplayInvocationLoadContext,
        _: u8,
    ) -> Result<Option<FrontierCommitAttempt>> {
        anyhow::bail!("transaction fault must not be treated as CAS conflict")
    }
}

async fn commit(
    f: &Fixture,
    draft: &FrontierCandidateDraft,
    now: OffsetDateTime,
) -> Result<FrontierCommitCoordinatorDecision> {
    let candidate = materialize_frontier_candidate(
        draft.clone(),
        FrontierMaterializationIdentity {
            projection_id: SessionContextProjectionId(Uuid::new_v4()),
            checkpoint_id: CompactionCheckpointId(Uuid::new_v4()),
            observed_at: now,
        },
    )?;
    let mut load_context = ReplayInvocationLoadContext::new(ReplayLoadSnapshot::new(
        None,
        ReplayLoadTarget::Through(draft.projection_payload.source_last_sequence_no),
        ReplayLoadBudget::new(100, 10, 100_000, 10_000)?,
    )?);
    commit_frontier_with_recompute(FrontierCommitCoordinatorInput {
        store: &f.store,
        load_context: &mut load_context,
        recompute_step: &mut NoConflictRecompute,
        breaker_policy: &FrontierStoreBreakerPolicy::default(),
        breaker_enabled: true,
        initial_attempt: FrontierCommitAttempt {
            command: FrontierCommitCommand {
                expected: ExpectedFrontier::Absent {
                    session_id: f.session_id.clone(),
                    workspace_id: "default".into(),
                },
                candidate_projection: candidate.projection,
                candidate_checkpoint: candidate.checkpoint,
            },
            attempt_id: FrontierStoreAttemptId(Uuid::new_v4()),
            observed_at: now,
        },
    })
    .await
}

#[tokio::test]
async fn frontier_transaction_fault_and_recovery_persist_without_mutating_other_domains(
) -> Result<()> {
    let f = Fixture::new().await?;
    let before = f.reopened_states().await?;
    let (draft, _, _) = semantic_fixture(&f.session_id)?;
    let now = OffsetDateTime::now_utc();
    f.store
        .set_frontier_fault_for_test(SqliteFrontierFaultPoint::AfterCheckpointInsert);
    for step in 0..2 {
        let failed = commit(&f, &draft, now + Duration::seconds(step)).await?;
        assert!(matches!(
            failed,
            FrontierCommitCoordinatorDecision::StoreCommitDegraded {
                failure_kind: FrontierStoreFailureKind::CommitFailed,
                ..
            }
        ));
        let pre_frontier = vec![ModelMessage::user("preserve original context")];
        let selected = select_frontier_messages(
            &failed,
            &FrontierCandidateRegistry::default(),
            &pre_frontier,
            None,
        )?;
        assert_eq!(selected.selection, FrontierMessageSelection::PreFrontier);
        assert_eq!(selected.messages, pre_frontier);
        assert!(f
            .store
            .get_latest_session_projection(&f.session_id)
            .await?
            .is_none());
        assert!(f
            .store
            .get_latest_compaction_checkpoint(&f.session_id)
            .await?
            .is_none());
        before.assert_other_domains_unchanged(&f.reopened_states().await?, FaultDomain::Frontier);
    }
    let opened = f.reopened_states().await?;
    assert_eq!(opened.frontier.state, FrontierStoreBreakerState::Open);
    assert_eq!(opened.frontier.consecutive_failures, 3);
    let blocked = commit(&f, &draft, now + Duration::seconds(2)).await?;
    assert!(matches!(
        blocked,
        FrontierCommitCoordinatorDecision::BreakerOpen { .. }
    ));

    f.store
        .set_frontier_fault_for_test(SqliteFrontierFaultPoint::None);
    let recovered = commit(&f, &draft, now + Duration::seconds(62)).await?;
    let FrontierCommitCoordinatorDecision::Advanced { projection_id, .. } = recovered else {
        panic!("Frontier probe did not advance: {recovered:?}");
    };
    let reopened = f.reopen().await?;
    assert_eq!(
        reopened
            .get_latest_session_projection(&f.session_id)
            .await?
            .unwrap()
            .projection_id,
        projection_id
    );
    assert!(reopened
        .get_frontier_checkpoint_by_projection_id(&projection_id)
        .await?
        .is_some());
    let after = f.states(&reopened).await?;
    assert_eq!(after.frontier.state, FrontierStoreBreakerState::Closed);
    assert_eq!(after.frontier.consecutive_failures, 0);
    before.assert_other_domains_unchanged(&after, FaultDomain::Frontier);
    Ok(())
}

#[derive(Default)]
struct ControlledRenderer {
    fail: AtomicBool,
    calls: AtomicUsize,
}

#[async_trait]
impl SemanticRendererPort for ControlledRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        ModelRouteDescriptor::from_provider_status(
            "primary",
            "provider-a",
            "model-a",
            true,
            true,
            Some(8_000),
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(1),
        )
    }

    async fn render(
        &self,
        request: ChatCompletionRequest,
        _: &SemanticRouteIdentity,
        _: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(request.tools.is_empty());
        anyhow::ensure!(
            !self.fail.load(Ordering::SeqCst),
            "injected semantic provider failure"
        );
        Ok(SemanticRenderPortResult {
            outcome: SemanticRenderPortOutcome::Output(SemanticRenderOutput {
                schema_revision: 1,
                summary: "preserve the accepted decision [fact:shareable.goal.primary]".into(),
            }),
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(40),
                output_tokens: Some(8),
                total_tokens: Some(48),
            }),
            latency_micros: 100,
        })
    }
}

#[tokio::test]
async fn semantic_failure_and_recovery_persist_without_crossing_domains_or_identity_keys(
) -> Result<()> {
    let f = Fixture::new().await?;
    let before = f.reopened_states().await?;
    let (draft, rebuild, facts) = semantic_fixture(&f.session_id)?;
    let renderer = ControlledRenderer::default();
    renderer.fail.store(true, Ordering::SeqCst);
    let config = SemanticFoldRuntimeConfig {
        enabled: true,
        kill_switch: false,
        workspace_allowlist: vec!["default".into()],
        route_allowlist: vec![SemanticRouteAllowlistEntry {
            route_id: "primary".into(),
            provider_id: "provider-a".into(),
            model_id: "model-a".into(),
            data_processing_policy_id: "shareable-v1".into(),
            data_processing_policy_revision: 1,
        }],
    };
    for _ in 0..2 {
        let failed = execute_semantic_fold(
            &config,
            Some(&renderer),
            &f.store,
            None,
            "default",
            &Uuid::new_v4().to_string(),
            &rebuild,
            draft.clone(),
            &facts,
            &mut SemanticAttemptRegistry::default(),
        )
        .await?;
        assert_eq!(failed.selected_draft, draft);
        assert_eq!(
            failed.fallback_reason,
            Some(SemanticFoldFallbackReason::ProviderFailure)
        );
        assert_eq!(failed.semantic_provider_call_count, 1);
        before.assert_other_domains_unchanged(&f.reopened_states().await?, FaultDomain::Semantic);
    }
    let opened = f.reopened_states().await?;
    assert_eq!(opened.semantic[0].state, SemanticFoldBreakerState::Open);
    assert_eq!(opened.semantic[0].consecutive_failures, 3);
    let blocked = execute_semantic_fold(
        &config,
        Some(&renderer),
        &f.store,
        None,
        "default",
        "blocked",
        &rebuild,
        draft.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(
        blocked.fallback_reason,
        Some(SemanticFoldFallbackReason::BreakerOpen)
    );
    assert_eq!(blocked.selected_draft, draft);
    assert_eq!(renderer.calls.load(Ordering::SeqCst), 2);

    // The coordinator owns wall-clock time. Expire only the stored cooldown;
    // the following real provider attempt must perform and persist recovery.
    let mut expired = opened.semantic[0].clone();
    let past = OffsetDateTime::now_utc() - Duration::seconds(61);
    expired.opened_at = Some(past);
    expired.updated_at = past;
    f.store.upsert_semantic_fold_breaker(expired).await?;
    renderer.fail.store(false, Ordering::SeqCst);
    let recovered = execute_semantic_fold(
        &config,
        Some(&renderer),
        &f.store,
        None,
        "default",
        "recovered",
        &rebuild,
        draft.clone(),
        &facts,
        &mut SemanticAttemptRegistry::default(),
    )
    .await?;
    assert_eq!(recovered.attempt_state, SemanticFoldAttemptState::Succeeded);
    assert_eq!(recovered.fallback_reason, None);
    assert_ne!(recovered.selected_draft, draft);
    assert_eq!(renderer.calls.load(Ordering::SeqCst), 3);
    let after = f.reopened_states().await?;
    assert_eq!(after.semantic[0].state, SemanticFoldBreakerState::Closed);
    assert_eq!(after.semantic[0].consecutive_failures, 0);
    assert_eq!(after.semantic[0].reason, None);
    before.assert_other_domains_unchanged(&after, FaultDomain::Semantic);
    Ok(())
}

fn semantic_fixture(
    session_id: &SessionId,
) -> Result<(
    FrontierCandidateDraft,
    FrontierSemanticRebuildContext,
    Vec<FrontierFactSeed>,
)> {
    // Real materialization rejects checkpoints that expand the original byte count.
    let mut messages = (0..6)
        .map(|n| {
            let text = format!("history-{n}: {}", "completed historical work ".repeat(32));
            if n % 2 == 0 {
                ModelMessage::user(text)
            } else {
                ModelMessage::assistant(text)
            }
        })
        .collect::<Vec<_>>();
    messages.extend([
        ModelMessage::user("recent-user"),
        ModelMessage::assistant("recent-answer"),
        ModelMessage::user("current-user"),
    ]);
    let mut frames = Vec::new();
    for n in 0..4 {
        frames.push(ReplayFrame {
            coverage: ReplayFrameCoverage::durable_only(SourceSequenceRange::new(
                1 + n * 2,
                2 + n * 2,
            )?),
            kind: ReplayFrameKind::CompletedTurn,
            estimated_units: 100,
            protection: if n < 3 {
                ReplayProtection::Foldable
            } else {
                ReplayProtection::Protected(ReplayProtectionReason::RecentCompleteExchange)
            },
            message_span: Some(MessageIndexSpan::new(n as usize * 2, n as usize * 2 + 2)?),
        });
    }
    frames.push(ReplayFrame {
        coverage: ReplayFrameCoverage::invocation_only(InvocationMessageSpan::new(0, 1)?),
        kind: ReplayFrameKind::CurrentInput,
        estimated_units: 10,
        protection: ReplayProtection::Protected(ReplayProtectionReason::CurrentUser),
        message_span: Some(MessageIndexSpan::new(8, 9)?),
    });
    let facts = vec![FrontierFactSeed {
        section: FrontierFactSection::Goal,
        stable_key: "shareable.goal.primary".into(),
        value: "deliver the canary".into(),
        source_range: SourceSequenceRange::new(1, 4)?,
        source_kind: FrontierFactSourceKind::RuntimeEventProjection,
    }];
    let before_request = ChatCompletionRequest {
        messages: messages.clone(),
        tools: Vec::new(),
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
    let planned = plan_frontier_with_rebuild_context(FrontierPlanInput {
        base: FrontierBaseIdentity::Absent {
            session_id: session_id.clone(),
            workspace_id: "default".into(),
            bootstrap_start_sequence_no: 1,
        },
        projection: FrontierProjectionInput::Absent,
        frames: &frames,
        messages: &messages,
        fact_seeds: &facts,
        before_request: &before_request,
        envelope: &envelope,
        context_policy: &ContextBudgetPolicy::legacy_default(),
        frontier_policy: FrontierPlanningPolicy::v0191_default(),
    })?;
    let FrontierPlanDecision::Candidate(draft) = planned.decision else {
        anyhow::bail!("fixture must produce a valid Frontier candidate")
    };
    Ok((
        draft,
        planned.rebuild.expect("semantic rebuild context"),
        facts,
    ))
}

#[test]
fn semantic_store_fault_observation_remains_neutral() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let mut record = SemanticFoldBreakerRecord::new(
        "default",
        "primary",
        "provider-a",
        "model-a",
        "shareable-v1",
        1,
        true,
        now,
    );
    record.consecutive_failures = 2;
    assert_eq!(
        apply_semantic_breaker_observation(
            &SemanticFoldPolicy::v0192_canary(),
            &record,
            SemanticBreakerObservation::StoreFault,
            now,
        )?,
        record,
    );
    Ok(())
}

#[test]
fn pipeline_shares_event_sequence_range_and_replay_coverage_helpers_without_duplication() {
    let source = include_str!("pipeline.rs").replace("\r\n", "\n");
    let production = source.split("#[cfg(test)]").next().unwrap();
    let transcript = include_str!("stages/transcript_llm_autocompact.rs");
    assert!(production.contains("pub(crate) fn event_sequence_range("));
    assert!(!transcript.contains("fn event_sequence_range("));
    assert!(production.contains("fn is_range_covered_by_replay_baseline("));
}
