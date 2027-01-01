use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use anyhow::Result;
use async_trait::async_trait;
use uuid::Uuid;
use zen_agent_app::{
    plan_frontier_with_rebuild_context_for_test, FrontierPlanInputForTest,
    FrontierSemanticRebuildContextForTest,
};
use zen_agent_domain::{
    ChatCompletionRequest, CompactionCheckpointRecord, ContextBudgetEnvelope, ContextBudgetPolicy,
    FrontierBaseIdentity, FrontierCandidateDraft, FrontierFactSection, FrontierFactSeed,
    FrontierFactSourceKind, FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput,
    FrontierStoreBreakerRecord, FrontierStoreFailureEvidence, InvocationMessageSpan,
    LlmCompactionAttemptRecord, LlmCompactionBreakerRecord, MessageIndexSpan, ModelMessage,
    ReplayFrame, ReplayFrameCoverage, ReplayFrameKind, ReplayProtection, ReplayProtectionReason,
    SemanticFoldBreakerRecord, SemanticFoldRuntimeConfig, SemanticRenderOutput,
    SemanticRouteAllowlistEntry, SemanticRouteIdentity, SessionContextProjectionRecord, SessionId,
    SourceSequenceRange, ToolOutputContextProjectionRecord,
};
use zen_agent_ports::{
    ContextProjectionStorePort, ModelAttemptContext, ModelRouteDescriptor, NormalizedProviderUsage,
    SemanticRenderPortOutcome, SemanticRenderPortResult, SemanticRendererPort,
};

#[allow(dead_code)]
#[derive(Clone)]
pub enum TestOutcome {
    Safe,
    Output(String),
    InvalidSchema,
    ToolCall,
    ProviderFailure,
}

pub struct TestRenderer {
    pub calls: Arc<AtomicUsize>,
    pub outcome: TestOutcome,
    pub route: ModelRouteDescriptor,
}

impl TestRenderer {
    pub fn new(outcome: TestOutcome) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            outcome,
            route: route(),
        }
    }
}

#[async_trait]
impl SemanticRendererPort for TestRenderer {
    fn route(&self) -> ModelRouteDescriptor {
        self.route.clone()
    }

    async fn render(
        &self,
        request: ChatCompletionRequest,
        _expected_route: &SemanticRouteIdentity,
        _attempt: &ModelAttemptContext,
    ) -> Result<SemanticRenderPortResult> {
        assert!(request.tools.is_empty(), "semantic tools must remain empty");
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.outcome {
            TestOutcome::ProviderFailure => anyhow::bail!("synthetic provider failure"),
            outcome => Ok(SemanticRenderPortResult {
                outcome: match outcome {
                    TestOutcome::Safe => SemanticRenderPortOutcome::Output(SemanticRenderOutput {
                        schema_revision: 1,
                        summary: "References [fact:shareable.goal.primary]".to_owned(),
                    }),
                    TestOutcome::Output(summary) => {
                        SemanticRenderPortOutcome::Output(SemanticRenderOutput {
                            schema_revision: 1,
                            summary: summary.clone(),
                        })
                    }
                    TestOutcome::InvalidSchema => SemanticRenderPortOutcome::InvalidSchema,
                    TestOutcome::ToolCall => SemanticRenderPortOutcome::UnexpectedToolCall,
                    TestOutcome::ProviderFailure => unreachable!(),
                },
                usage: Some(NormalizedProviderUsage {
                    input_tokens: Some(40),
                    output_tokens: Some(8),
                    total_tokens: Some(48),
                }),
                latency_micros: 100,
            }),
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum StoreMode {
    Normal,
    ReadFail,
    WriteFail,
}

pub struct SemanticTestStore {
    pub mode: StoreMode,
    breaker: Mutex<Option<SemanticFoldBreakerRecord>>,
    pub semantic_writes: AtomicUsize,
    pub non_semantic_writes: AtomicUsize,
}

impl SemanticTestStore {
    pub fn new(mode: StoreMode) -> Self {
        Self {
            mode,
            breaker: Mutex::new(None),
            semantic_writes: AtomicUsize::new(0),
            non_semantic_writes: AtomicUsize::new(0),
        }
    }

    pub fn breaker(&self) -> Option<SemanticFoldBreakerRecord> {
        self.breaker.lock().unwrap().clone()
    }
}

#[async_trait]
impl ContextProjectionStorePort for SemanticTestStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(None)
    }

    async fn upsert_frontier_store_breaker(
        &self,
        record: FrontierStoreBreakerRecord,
    ) -> Result<FrontierStoreBreakerRecord> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(record)
    }

    async fn insert_frontier_store_failure(
        &self,
        evidence: FrontierStoreFailureEvidence,
    ) -> Result<FrontierStoreFailureEvidence> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(evidence)
    }

    async fn upsert_llm_compaction_breaker(
        &self,
        breaker: LlmCompactionBreakerRecord,
    ) -> Result<LlmCompactionBreakerRecord> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(breaker)
    }

    async fn insert_llm_compaction_attempt(
        &self,
        attempt: LlmCompactionAttemptRecord,
    ) -> Result<LlmCompactionAttemptRecord> {
        self.non_semantic_writes.fetch_add(1, Ordering::SeqCst);
        Ok(attempt)
    }

    async fn get_semantic_fold_breaker(
        &self,
        _workspace_id: &str,
        _route_id: &str,
        _provider_id: &str,
        _model_id: &str,
        _data_processing_policy_id: &str,
        _data_processing_policy_revision: u16,
    ) -> Result<Option<SemanticFoldBreakerRecord>> {
        if matches!(self.mode, StoreMode::ReadFail) {
            anyhow::bail!("synthetic semantic breaker read failure")
        }
        Ok(self.breaker.lock().unwrap().clone())
    }

    async fn upsert_semantic_fold_breaker(
        &self,
        record: SemanticFoldBreakerRecord,
    ) -> Result<SemanticFoldBreakerRecord> {
        if matches!(self.mode, StoreMode::WriteFail) {
            anyhow::bail!("synthetic semantic breaker write failure")
        }
        record.validate().map_err(anyhow::Error::msg)?;
        self.semantic_writes.fetch_add(1, Ordering::SeqCst);
        *self.breaker.lock().unwrap() = Some(record.clone());
        Ok(record)
    }
}

pub fn config(kill_switch: bool) -> SemanticFoldRuntimeConfig {
    SemanticFoldRuntimeConfig {
        enabled: true,
        kill_switch,
        workspace_allowlist: vec!["workspace-m5".to_owned()],
        route_allowlist: vec![SemanticRouteAllowlistEntry {
            route_id: "primary".to_owned(),
            provider_id: "provider-a".to_owned(),
            model_id: "model-a".to_owned(),
            data_processing_policy_id: "shareable-v1".to_owned(),
            data_processing_policy_revision: 1,
        }],
    }
}

pub fn route() -> ModelRouteDescriptor {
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

pub fn fixture() -> Result<(
    FrontierCandidateDraft,
    FrontierSemanticRebuildContextForTest,
    Vec<FrontierFactSeed>,
)> {
    let facts = vec![FrontierFactSeed {
        section: FrontierFactSection::Goal,
        stable_key: "shareable.goal.primary".to_owned(),
        value: "deliver the canary".to_owned(),
        source_range: SourceSequenceRange::new(1, 4)?,
        source_kind: FrontierFactSourceKind::RuntimeEventProjection,
    }];
    fixture_with_facts(facts)
}

pub fn fixture_with_facts(
    facts: Vec<FrontierFactSeed>,
) -> Result<(
    FrontierCandidateDraft,
    FrontierSemanticRebuildContextForTest,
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
    let context_policy = ContextBudgetPolicy::legacy_default();
    let planned = plan_frontier_with_rebuild_context_for_test(FrontierPlanInputForTest {
        base: FrontierBaseIdentity::Absent {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m5".to_owned(),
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
        anyhow::bail!("fixture must produce candidate")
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
