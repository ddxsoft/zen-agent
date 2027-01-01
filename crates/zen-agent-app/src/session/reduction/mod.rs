pub mod guard;
pub(crate) mod legacy;
pub(crate) mod orchestrator;
pub(crate) mod pipeline;
pub(crate) mod stage;
pub(crate) mod stages;

use anyhow::Result;
use std::sync::Arc;
use time::OffsetDateTime;
use zen_agent_domain::{
    ChatCompletionRequest, ContextBudgetEnvelope, ContextBudgetPolicy, ContextGuardState,
    ContextPressureSource, ContextReductionPolicy, ContextReductionStats,
    LlmCompactionBreakerPolicy, ModelMessage, PromptAssemblyPlan, ReductionInvocation,
    ReductionOutcome, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
};
#[cfg(any(test, feature = "test-support"))]
use zen_agent_domain::{CompressionLayer, LlmCompactionMode, LlmCompactionPolicy};

use crate::session::workflow::llm_compaction_integration::LlmCompactionSummarizer;
#[cfg(any(test, feature = "test-support"))]
use crate::session::workflow::{
    compression::{deterministic_compaction_summary, CompactionSummarizerRequest},
    llm_compaction_integration::{
        apply_llm_compaction_summary, ApplyLlmCompactionInput, StubLlmCompactionSummarizer,
    },
};

pub(crate) use guard::{evaluate_final_hard_limit, FinalGuardInput};
pub use guard::{evaluate_final_hard_limit_for_test, FinalGuardTestOutcome};
pub(crate) use orchestrator::{
    ContextReductionOrchestrator, ProductionContextReductionOrchestrator,
    ProductionReductionContext, ReductionInput, ReductionRequestView, SourceSequenceRange,
};

/// SubmitPrompt has already applied the workflow-owned M3 reduction pipeline before provider
/// preparation. This adapter preserves that result while satisfying the shared attempt boundary.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct AppliedSubmitPromptReduction {
    pub remaining_reducible_stage_count: u32,
    pub degraded_stage_count: u32,
}

#[async_trait::async_trait]
impl crate::session::context_planning::preparation::ProviderAttemptReductionPort
    for AppliedSubmitPromptReduction
{
    fn stage_counts(&self) -> (u32, u32) {
        (
            self.remaining_reducible_stage_count,
            self.degraded_stage_count,
        )
    }

    async fn reduce_planned_attempt(
        &self,
        _plan: &PromptAssemblyPlan,
        request: ChatCompletionRequest,
        _envelope: &ContextBudgetEnvelope,
    ) -> Result<crate::session::context_planning::preparation::ProviderAttemptReductionResult> {
        Ok(
            crate::session::context_planning::preparation::ProviderAttemptReductionResult {
                request,
                remaining_reducible_stage_count: self.remaining_reducible_stage_count,
                degraded_stage_count: self.degraded_stage_count,
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalLlmToolSummaryTestOutcome {
    pub summary_text: String,
    pub mode: String,
    pub validation_failure: Option<String>,
    pub public_diagnostics: String,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductionReductionContextTestOutcome {
    pub session_id: SessionId,
    pub workspace_id: String,
    pub projection_through_sequence_no: Option<i64>,
    pub replay_baseline_ranges: Vec<(i64, i64)>,
    pub guard_last_utilization_pct: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductionReductionTestOutcome {
    pub outcome: ReductionOutcome,
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: zen_agent_domain::ReductionApplyMetadata,
    pub stats: ContextReductionStats,
    pub stage: Option<String>,
    pub guard_state_update: Option<ContextGuardState>,
    pub applied_stages: Vec<String>,
    pub skipped_stages: Vec<String>,
    pub skipped_reasons: Vec<String>,
    pub degraded_stages: Vec<String>,
    pub remaining_reducible_stage_count: u32,
    pub final_estimated_input_units: u32,
    pub stage_remeasure_count: u32,
    pub request_view_provisional: bool,
}

fn production_reduction_test_outcome(
    result: orchestrator::ReductionResult,
) -> ProductionReductionTestOutcome {
    ProductionReductionTestOutcome {
        outcome: result.outcome,
        messages: result.messages,
        apply_metadata: result.apply_metadata,
        stats: result.stats,
        stage: result.stage,
        guard_state_update: result.guard_state_update,
        applied_stages: result
            .applied_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect(),
        skipped_stages: result
            .skipped_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect(),
        skipped_reasons: result
            .skipped_stages
            .iter()
            .map(|item| item.reason.clone())
            .collect(),
        degraded_stages: result
            .degraded_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect(),
        remaining_reducible_stage_count: result.remaining_reducible_stage_count,
        final_estimated_input_units: result.final_estimated_input_units,
        stage_remeasure_count: result.stage_remeasure_count,
        request_view_provisional: result.request_view_provisional,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageAdapterTestOutcome {
    pub stage_id: String,
    pub control: String,
    pub skip_reason: Option<String>,
    pub degraded_reason: Option<String>,
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: zen_agent_domain::ReductionApplyMetadata,
    pub checkpoint_updated: bool,
    pub source_range: Option<(i64, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppliedReduction {
    pub messages: Vec<ModelMessage>,
    pub guard_state_update: Option<ContextGuardState>,
    pub checkpoint_update: Option<zen_agent_domain::CompactionCheckpointRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLoopRecheckReductionTestOutcome {
    pub messages: Vec<ModelMessage>,
    pub final_estimated_input_units: u32,
}

pub(crate) fn estimate_message_units_for_apply_metadata(messages: &[ModelMessage]) -> u32 {
    messages
        .iter()
        .map(|message| message.content.chars().count().div_ceil(4) as u32)
        .sum::<u32>()
        .max(1)
}

pub(crate) fn final_pressure_recheck(messages: &[ModelMessage]) -> u32 {
    estimate_message_units_for_apply_metadata(messages)
}

pub fn final_pressure_recheck_for_test(messages: &[ModelMessage]) -> u32 {
    final_pressure_recheck(messages)
}

pub(crate) fn final_pressure_recheck_trace(
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    messages: &[ModelMessage],
) -> u32 {
    let after = final_pressure_recheck(messages);
    trace.used_context_units = after;
    let policy = ContextBudgetPolicy::legacy_default();
    trace.pressure_state = rechecked_pressure_state(after, trace.max_context_units, &policy);
    trace.pressure_controller_decision = pressure_controller_decision_for_rechecked_state(
        &trace.pressure_state,
        after,
        trace.max_context_units,
    );
    after
}

pub fn final_pressure_recheck_trace_for_test(
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    messages: &[ModelMessage],
) -> u32 {
    final_pressure_recheck_trace(trace, messages)
}

fn rechecked_pressure_state(
    used_context_units: u32,
    max_context_units: u32,
    policy: &ContextBudgetPolicy,
) -> String {
    let percent = if max_context_units == 0 {
        0
    } else {
        used_context_units.saturating_mul(100) / max_context_units
    };
    if percent >= u32::from(policy.critical_context_percent) {
        "CRITICAL".to_owned()
    } else if percent >= u32::from(policy.warn_context_percent) {
        "WARN".to_owned()
    } else {
        "OK".to_owned()
    }
}

fn pressure_controller_decision_for_rechecked_state(
    pressure_state: &str,
    used_context_units: u32,
    max_context_units: u32,
) -> String {
    if used_context_units > max_context_units {
        return "critical".to_owned();
    }
    match pressure_state.to_ascii_lowercase().as_str() {
        "retry_over_budget" => "retry_over_budget",
        "critical" => "critical",
        "warn" => "warn",
        _ => "normal",
    }
    .to_owned()
}

#[cfg(any(test, feature = "test-support"))]
pub async fn summarize_tool_output_with_optional_llm_for_test(
    service: &crate::app::test_support::MemoryAwareZenAgentApp,
    session_id: SessionId,
    tool_name: &str,
    original_output_json: &str,
    llm_output: &str,
) -> Result<OptionalLlmToolSummaryTestOutcome> {
    let architecture = service.architecture();
    let reduction_policy = architecture.options().context_reduction_policy.clone();
    let max_input_units = reduction_policy.tool_summarizer_max_payload_tokens.max(64) as u32;
    let max_output_units = (max_input_units / 2).max(1);
    let request = CompactionSummarizerRequest {
        layer: CompressionLayer::ToolOutputCompaction,
        source_sequence_start: 1,
        source_sequence_end: 1,
        source_summaries: vec![format!(
            "tool_name={tool_name}; output_bytes={}",
            original_output_json.len()
        )],
        retention_policy: "retain_tool_outcome_truth_and_projection_evidence".to_owned(),
        dropped_policy: "drop_raw_tool_output_from_optional_llm_prompt".to_owned(),
        max_input_units,
        max_output_units,
        provider_label: Some("stub".to_owned()),
        model_label: reduction_policy.tool_summarizer_model.clone(),
    };
    let deterministic = deterministic_compaction_summary(&request)?;
    if !reduction_policy.new_reduction_stages_enabled
        || !reduction_policy.tool_llm_summarizer_enabled
    {
        return Ok(OptionalLlmToolSummaryTestOutcome {
            summary_text: deterministic.summary_text,
            mode: "deterministic".to_owned(),
            validation_failure: None,
            public_diagnostics: "llm_tool_summarizer state=disabled redaction_status=none"
                .to_owned(),
        });
    }

    let llm_policy = LlmCompactionPolicy {
        enabled: true,
        mode: LlmCompactionMode::LlmAssisted,
        max_input_units,
        max_output_units,
        ..LlmCompactionPolicy::default()
    };
    let breaker_policy = LlmCompactionBreakerPolicy::default();
    let summarizer = StubLlmCompactionSummarizer::new(llm_output);
    let now = OffsetDateTime::now_utc();
    let output = apply_llm_compaction_summary(
        architecture.context_projection_store(),
        &summarizer,
        ApplyLlmCompactionInput {
            session_id: session_id.clone(),
            decision_layer: CompressionLayer::ToolOutputCompaction,
            checkpoint_id: None,
            deterministic_summary_text: "deterministic tool result fallback".to_owned(),
            summarizer_request: request,
            policy: &llm_policy,
            breaker_policy: &breaker_policy,
            provider_label: Some("stub".to_owned()),
            model_label: reduction_policy.tool_summarizer_model.clone(),
            now,
        },
    )
    .await?;

    let validation_failure = output
        .validation_failure
        .map(|failure| failure.as_str().to_owned());
    if let Some(reason) = validation_failure.as_deref() {
        let existing = architecture
            .context_guard_store()
            .get_context_guard_state(&session_id)
            .await?;
        let state = existing
            .unwrap_or_else(|| ContextGuardState::new(session_id.clone(), now))
            .record_compaction_failure(
                &reduction_policy,
                reduction_policy.compaction_trigger_percent,
                reason,
                now,
            );
        architecture
            .context_guard_store()
            .upsert_context_guard_state(state)
            .await?;
    }

    let redaction_status = if validation_failure.as_deref() == Some("unsafe_secret_like_output") {
        "redacted"
    } else {
        "none"
    };
    let state = if output.mode == LlmCompactionMode::Fallback {
        "fell_back"
    } else {
        "succeeded"
    };
    let reason = validation_failure
        .as_deref()
        .or(output.fallback_reason.as_deref())
        .unwrap_or("none")
        .to_owned();
    let attempt_id = output
        .attempt_id
        .as_ref()
        .map(|id| id.0.to_string())
        .unwrap_or_else(|| "none".to_owned());
    let mut summary_text = output.summary_text;
    if output.mode == LlmCompactionMode::Fallback && !summary_text.contains("deterministic") {
        summary_text = format!("deterministic fallback\n{summary_text}");
    }

    Ok(OptionalLlmToolSummaryTestOutcome {
        summary_text,
        mode: output.mode.as_str().to_owned(),
        validation_failure,
        public_diagnostics: format!(
            "llm_tool_summarizer state={state} reason={reason} attempt_id={attempt_id} redaction_status={redaction_status}"
        ),
    })
}

pub fn reduce_messages_with_production_orchestrator_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
) -> Result<ProductionReductionTestOutcome> {
    let orchestrator = ProductionContextReductionOrchestrator;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(orchestrator.reduce_before_model_call(
        ReductionInput::legacy_noop_for_test(messages, policy, invocation),
    ))?;

    Ok(production_reduction_test_outcome(result))
}

pub fn reduce_messages_with_production_context_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<(i64, i64)>,
    utilization_pct: Option<u8>,
) -> Result<ProductionReductionTestOutcome> {
    let orchestrator = ProductionContextReductionOrchestrator;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let session_id = guard_state
        .as_ref()
        .map(|state| state.session_id.clone())
        .unwrap_or_else(|| SessionId(uuid::Uuid::from_u128(0x103)));
    let replay_baseline_ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect();
    let input = ReductionInput {
        messages,
        pressure: crate::session::workflow::context_pressure::ResolvedPressureCalibration {
            pressure_source: ContextPressureSource::HeuristicEstimate,
            pressure_source_legacy_alias: Some("heuristic".to_owned()),
            calibration_source: "fixture".to_owned(),
            calibration_note: None,
            current_used_units: utilization_pct.map(u32::from),
            current_limit_units: Some(100),
        },
        policy,
        invocation,
        production_context: Some(ProductionReductionContext {
            session_id,
            workspace_id: "default".to_owned(),
            invocation,
            projection_through_sequence_no: None,
            replay_baseline_ranges,
            guard_state,
        }),
        runtime_events: Vec::new(),
        tool_output_projections: Vec::new(),
        transcript_llm_projection_store: None,
        transcript_llm_summarizer: None,
        transcript_llm_breaker_policy: LlmCompactionBreakerPolicy::default(),
        transcript_llm_provider_label: None,
        transcript_llm_model_label: None,
        request_view: ReductionRequestView::default(),
    };
    let result = runtime.block_on(orchestrator.reduce_before_model_call(input))?;

    Ok(production_reduction_test_outcome(result))
}

pub fn reduce_messages_with_production_context_and_events_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<(i64, i64)>,
    utilization_pct: Option<u8>,
    events: Vec<(&str, String)>,
) -> Result<ProductionReductionTestOutcome> {
    reduce_messages_with_production_pressure_context_and_events_for_test(
        messages,
        policy,
        invocation,
        guard_state,
        replay_baseline_ranges,
        utilization_pct.map(u32::from),
        Some(100),
        events,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_composable_reduction_pipeline_for_test(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    policy: ContextReductionPolicy,
    used_units: u32,
    max_units: u32,
    runtime_events: Vec<RuntimeEventRecord>,
    projections: Vec<(String, String)>,
    replay_baseline_ranges: Vec<(i64, i64)>,
) -> Result<ProductionReductionTestOutcome> {
    run_composable_reduction_pipeline_with_request_view_for_test(
        messages,
        session_id,
        policy,
        used_units,
        max_units,
        runtime_events,
        projections,
        replay_baseline_ranges,
        Vec::new(),
        128,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn run_composable_reduction_pipeline_with_request_view_for_test(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    policy: ContextReductionPolicy,
    used_units: u32,
    max_units: u32,
    runtime_events: Vec<RuntimeEventRecord>,
    projections: Vec<(String, String)>,
    replay_baseline_ranges: Vec<(i64, i64)>,
    request_tools: Vec<zen_agent_domain::ToolSpec>,
    protocol_overhead_units: u32,
    provisional: bool,
) -> Result<ProductionReductionTestOutcome> {
    let projection_records = projections
        .into_iter()
        .map(|(tool_call_id, compacted_output_json)| {
            let tool_name = "native.echo".to_owned();
            let original_output_json = "projection_candidate ".repeat(180);
            let evidence = zen_agent_domain::ToolOutputCompactionEvidence::new(
                tool_call_id.clone(),
                tool_name.clone(),
                zen_agent_domain::ToolOutputCompactionRule::None,
                original_output_json.len(),
                compacted_output_json.len(),
                None,
            )?;
            zen_agent_domain::ToolOutputContextProjectionRecord::new(
                session_id.clone(),
                "task-m3",
                tool_call_id,
                tool_name,
                original_output_json,
                compacted_output_json,
                evidence,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let replay_baseline_ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect();
    let input = ReductionInput {
        messages,
        pressure: crate::session::workflow::context_pressure::ResolvedPressureCalibration {
            pressure_source: ContextPressureSource::HeuristicEstimate,
            pressure_source_legacy_alias: Some("heuristic".to_owned()),
            calibration_source: "fixture".to_owned(),
            calibration_note: None,
            current_used_units: Some(used_units),
            current_limit_units: Some(max_units),
        },
        policy,
        invocation: ReductionInvocation::SubmitPrompt,
        production_context: Some(ProductionReductionContext {
            session_id,
            workspace_id: "default".to_owned(),
            invocation: ReductionInvocation::SubmitPrompt,
            projection_through_sequence_no: None,
            replay_baseline_ranges,
            guard_state: None,
        }),
        runtime_events,
        tool_output_projections: projection_records,
        transcript_llm_projection_store: None,
        transcript_llm_summarizer: None,
        transcript_llm_breaker_policy: LlmCompactionBreakerPolicy::default(),
        transcript_llm_provider_label: None,
        transcript_llm_model_label: None,
        request_view: ReductionRequestView {
            tools: request_tools,
            protocol_overhead_units,
            provisional,
        },
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result =
        runtime.block_on(ProductionContextReductionOrchestrator.reduce_before_model_call(input))?;
    Ok(production_reduction_test_outcome(result))
}

#[allow(clippy::too_many_arguments)]
pub async fn reduce_messages_with_transcript_llm_pipeline_for_test<P, S>(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
    used_units: u32,
    max_units: u32,
    events: Vec<(&str, String)>,
    projection_store: &P,
    summarizer: &S,
    breaker_policy: LlmCompactionBreakerPolicy,
    provider_label: Option<String>,
    model_label: Option<String>,
) -> Result<ProductionReductionTestOutcome>
where
    P: zen_agent_ports::ContextProjectionStorePort + Clone + 'static,
    S: LlmCompactionSummarizer + Clone + 'static,
{
    let orchestrator = ProductionContextReductionOrchestrator;
    let runtime_events = runtime_events_from_fixture_for_test(session_id.clone(), events)?;
    let input = ReductionInput {
        messages,
        pressure: crate::session::workflow::context_pressure::ResolvedPressureCalibration {
            pressure_source: ContextPressureSource::HeuristicEstimate,
            pressure_source_legacy_alias: Some("heuristic".to_owned()),
            calibration_source: "fixture".to_owned(),
            calibration_note: None,
            current_used_units: Some(used_units),
            current_limit_units: Some(max_units),
        },
        policy,
        invocation,
        production_context: Some(ProductionReductionContext {
            session_id,
            workspace_id: "default".to_owned(),
            invocation,
            projection_through_sequence_no: None,
            replay_baseline_ranges: Vec::new(),
            guard_state: None,
        }),
        runtime_events,
        tool_output_projections: Vec::new(),
        transcript_llm_projection_store: Some(Arc::new(projection_store.clone())),
        transcript_llm_summarizer: Some(Arc::new(summarizer.clone())),
        transcript_llm_breaker_policy: breaker_policy,
        transcript_llm_provider_label: provider_label,
        transcript_llm_model_label: model_label,
        request_view: ReductionRequestView::default(),
    };
    let result = orchestrator.reduce_before_model_call(input).await?;

    Ok(production_reduction_test_outcome(result))
}

#[allow(clippy::too_many_arguments)]
fn reduce_messages_with_production_pressure_context_and_events_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<(i64, i64)>,
    used_units: Option<u32>,
    max_units: Option<u32>,
    events: Vec<(&str, String)>,
) -> Result<ProductionReductionTestOutcome> {
    let orchestrator = ProductionContextReductionOrchestrator;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let session_id = guard_state
        .as_ref()
        .map(|state| state.session_id.clone())
        .unwrap_or_else(|| SessionId(uuid::Uuid::from_u128(0x109)));
    let replay_baseline_ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect();
    let runtime_events = runtime_events_from_fixture_for_test(session_id.clone(), events)?;
    let input = ReductionInput {
        messages,
        pressure: crate::session::workflow::context_pressure::ResolvedPressureCalibration {
            pressure_source: ContextPressureSource::HeuristicEstimate,
            pressure_source_legacy_alias: Some("heuristic".to_owned()),
            calibration_source: "fixture".to_owned(),
            calibration_note: None,
            current_used_units: used_units,
            current_limit_units: max_units,
        },
        policy,
        invocation,
        production_context: Some(ProductionReductionContext {
            session_id,
            workspace_id: "default".to_owned(),
            invocation,
            projection_through_sequence_no: None,
            replay_baseline_ranges,
            guard_state,
        }),
        runtime_events,
        tool_output_projections: Vec::new(),
        transcript_llm_projection_store: None,
        transcript_llm_summarizer: None,
        transcript_llm_breaker_policy: LlmCompactionBreakerPolicy::default(),
        transcript_llm_provider_label: None,
        transcript_llm_model_label: None,
        request_view: ReductionRequestView::default(),
    };
    let result = runtime.block_on(orchestrator.reduce_before_model_call(input))?;

    Ok(production_reduction_test_outcome(result))
}

#[cfg(any(test, feature = "test-support"))]
pub fn assert_production_orchestrator_constructible_for_test() {
    let _ = ProductionContextReductionOrchestrator;
}

pub(crate) fn apply_reduction_result_to_trace(
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    invocation: ReductionInvocation,
    result: &orchestrator::ReductionResult,
) {
    trace.reduction_outcome = result.outcome.canonical_name().to_owned();
    trace.reduction_stage = result.stage.clone().unwrap_or_else(|| {
        if result.outcome == ReductionOutcome::NoOp {
            "shadow".to_owned()
        } else {
            "production".to_owned()
        }
    });
    trace.reduction_bytes_freed = result.stats.bytes_freed;
    trace.reduction_invocation = invocation.canonical_name().to_owned();
    trace.effective_units_before = Some(result.apply_metadata.effective_units_before);
    trace.effective_units_after = Some(result.apply_metadata.effective_units_after);
    trace.reduction_apply_mode = result.apply_metadata.apply_mode.canonical_name().to_owned();
    trace.reduction_apply_degraded_reason = result.apply_metadata.degraded_reason.clone();
    trace.reduction_applied_stages = result
        .applied_stages
        .iter()
        .take(4)
        .map(|evidence| evidence.stage_id.canonical_name().to_owned())
        .collect();
    trace.reduction_skipped_stages = result
        .skipped_stages
        .iter()
        .take(4)
        .map(|evidence| evidence.stage_id.canonical_name().to_owned())
        .collect();
    trace.reduction_degraded_reasons = result
        .degraded_stages
        .iter()
        .filter_map(|evidence| bounded_reduction_degraded_reason(&evidence.reason))
        .map(str::to_owned)
        .take(4)
        .collect();
    if result.request_view_provisional
        && trace.reduction_degraded_reasons.len() < 4
        && !trace
            .reduction_degraded_reasons
            .iter()
            .any(|reason| reason == "provisional_request_view")
    {
        trace
            .reduction_degraded_reasons
            .push("provisional_request_view".to_owned());
    }
    // Count stages before sanitizing reasons or adding request-view diagnostics.
    trace.applied_reduction = AppliedSubmitPromptReduction {
        remaining_reducible_stage_count: result.remaining_reducible_stage_count,
        degraded_stage_count: u32::try_from(result.degraded_stages.len()).unwrap_or(u32::MAX),
    };
    trace.reduction_stage_remeasure_count = result.stage_remeasure_count.min(4);
    trace.reduction_final_estimated_input_units = Some(result.final_estimated_input_units);
}

fn bounded_reduction_degraded_reason(reason: &str) -> Option<&'static str> {
    [
        zen_agent_domain::ReductionDegradedReason::StageFailedContinue,
        zen_agent_domain::ReductionDegradedReason::ProvisionalRequestView,
        zen_agent_domain::ReductionDegradedReason::RemeasureFailed,
    ]
    .into_iter()
    .find_map(|candidate| {
        (reason == candidate.canonical_name()).then_some(candidate.canonical_name())
    })
}

pub(crate) fn replay_baseline_ranges_from_trace(
    trace: &crate::session::workflow::submit_prompt::PromptAssemblyTrace,
) -> Vec<SourceSequenceRange> {
    trace
        .checkpoint_source_range
        .map(|(source_first_sequence_no, source_last_sequence_no)| {
            vec![SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            }]
        })
        .unwrap_or_default()
}

fn production_context_from_trace(
    session_id: SessionId,
    workspace_id: String,
    invocation: ReductionInvocation,
    trace: &crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<SourceSequenceRange>,
) -> ProductionReductionContext {
    ProductionReductionContext {
        session_id,
        workspace_id,
        invocation,
        projection_through_sequence_no: trace.projection_through_sequence_no,
        replay_baseline_ranges,
        guard_state,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub async fn production_reduction_context_from_prompt_trace_for_test(
    service: &crate::app::test_support::MemoryAwareZenAgentApp,
    session_id: SessionId,
    prompt_text: &str,
) -> Result<ProductionReductionContextTestOutcome> {
    let snapshot = service
        .build_prompt_context_snapshot_for_test(session_id.0.to_string(), prompt_text)
        .await?;
    let guard_state = service
        .get_context_guard_state_for_test(session_id.clone())
        .await?;
    let context = production_context_from_trace(
        session_id,
        snapshot.workspace_id.clone(),
        ReductionInvocation::SubmitPrompt,
        &snapshot.prompt_trace,
        guard_state,
        replay_baseline_ranges_from_trace(&snapshot.prompt_trace),
    );
    Ok(ProductionReductionContextTestOutcome {
        session_id: context.session_id,
        workspace_id: context.workspace_id,
        projection_through_sequence_no: context.projection_through_sequence_no,
        replay_baseline_ranges: context
            .replay_baseline_ranges
            .iter()
            .map(|range| {
                (
                    range.source_first_sequence_no,
                    range.source_last_sequence_no,
                )
            })
            .collect(),
        guard_last_utilization_pct: context
            .guard_state
            .as_ref()
            .and_then(|state| state.last_utilization_pct),
    })
}

pub(crate) async fn reduce_submit_prompt_messages(
    messages: Vec<ModelMessage>,
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    policy: ContextReductionPolicy,
    session_id: SessionId,
    workspace_id: String,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<SourceSequenceRange>,
    runtime_events: Vec<RuntimeEventRecord>,
    transcript_llm_projection_store: Option<Arc<dyn zen_agent_ports::ContextProjectionStorePort>>,
    transcript_llm_summarizer: Option<Arc<dyn LlmCompactionSummarizer>>,
    transcript_llm_breaker_policy: LlmCompactionBreakerPolicy,
    transcript_llm_provider_label: Option<String>,
    transcript_llm_model_label: Option<String>,
) -> Result<AppliedReduction> {
    reduce_messages_for_invocation(
        messages,
        trace,
        policy,
        session_id,
        workspace_id,
        guard_state,
        replay_baseline_ranges,
        runtime_events,
        ReductionInvocation::SubmitPrompt,
        ReductionRequestView::default(),
        Vec::new(),
        transcript_llm_projection_store,
        transcript_llm_summarizer,
        transcript_llm_breaker_policy,
        transcript_llm_provider_label,
        transcript_llm_model_label,
    )
    .await
}

pub(crate) async fn reduce_tool_loop_recheck_messages(
    messages: Vec<ModelMessage>,
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    policy: ContextReductionPolicy,
    session_id: SessionId,
    workspace_id: String,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<SourceSequenceRange>,
    runtime_events: Vec<RuntimeEventRecord>,
    tool_output_projections: Vec<zen_agent_domain::ToolOutputContextProjectionRecord>,
    request_tools: Vec<zen_agent_domain::ToolSpec>,
    transcript_llm_projection_store: Option<Arc<dyn zen_agent_ports::ContextProjectionStorePort>>,
    transcript_llm_summarizer: Option<Arc<dyn LlmCompactionSummarizer>>,
    transcript_llm_breaker_policy: LlmCompactionBreakerPolicy,
    transcript_llm_provider_label: Option<String>,
    transcript_llm_model_label: Option<String>,
) -> Result<AppliedReduction> {
    reduce_messages_for_invocation(
        messages,
        trace,
        policy,
        session_id,
        workspace_id,
        guard_state,
        replay_baseline_ranges,
        runtime_events,
        ReductionInvocation::ToolLoopRecheck,
        ReductionRequestView {
            tools: request_tools,
            protocol_overhead_units: 128,
            provisional: true,
        },
        tool_output_projections,
        transcript_llm_projection_store,
        transcript_llm_summarizer,
        transcript_llm_breaker_policy,
        transcript_llm_provider_label,
        transcript_llm_model_label,
    )
    .await
}

pub async fn reduce_tool_loop_recheck_messages_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    session_id: SessionId,
    workspace_id: String,
    runtime_events: Vec<RuntimeEventRecord>,
) -> Result<ToolLoopRecheckReductionTestOutcome> {
    let mut trace =
        crate::session::workflow::submit_prompt::build_prompt_pressure_trace_for_messages(
            &messages,
            crate::session::workflow::submit_prompt::PromptPressureInput::default(),
        );
    let applied = reduce_tool_loop_recheck_messages(
        messages,
        &mut trace,
        policy,
        session_id,
        workspace_id,
        None,
        Vec::new(),
        runtime_events,
        Vec::new(),
        Vec::new(),
        None,
        None,
        LlmCompactionBreakerPolicy::default(),
        None,
        None,
    )
    .await?;
    Ok(ToolLoopRecheckReductionTestOutcome {
        messages: applied.messages,
        final_estimated_input_units: trace
            .reduction_final_estimated_input_units
            .unwrap_or(trace.used_context_units),
    })
}

pub fn production_reduction_stage_order_for_test(
    invocation: ReductionInvocation,
    policy: ContextReductionPolicy,
) -> Vec<String> {
    if !policy.orchestrator_enabled {
        return vec![
            invocation.canonical_name().to_owned(),
            "shadow".to_owned(),
            ReductionOutcome::NoOp.canonical_name().to_owned(),
        ];
    }
    if !policy.new_reduction_stages_enabled {
        return vec![
            invocation.canonical_name().to_owned(),
            "production".to_owned(),
            ReductionOutcome::LegacyDeterministicPreserved
                .canonical_name()
                .to_owned(),
        ];
    }
    vec![
        invocation.canonical_name().to_owned(),
        "guard".to_owned(),
        "replay_sequence_guard".to_owned(),
        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD.to_owned(),
        "microcompact".to_owned(),
        "deterministic_autocompact".to_owned(),
        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT.to_owned(),
    ]
}

pub fn run_tool_projection_reload_stage_for_test(
    messages: Vec<zen_agent_domain::ModelMessage>,
    stub_projections: Vec<(String, String)>,
) -> ProductionReductionTestOutcome {
    let result = stages::tool_projection_reload::run_tool_projection_reload_stage(
        messages,
        stub_projections
            .into_iter()
            .map(|(tool_call_id, projected_content)| {
                stages::tool_projection_reload::ToolProjectionReloadProjection {
                    tool_call_id,
                    projected_content,
                }
            })
            .collect(),
    );
    let applied =
        result.apply_metadata.apply_mode == zen_agent_domain::ReductionApplyMode::ProjectionReload;
    let final_estimated_input_units = result.apply_metadata.effective_units_after;

    ProductionReductionTestOutcome {
        outcome: ReductionOutcome::NoOp,
        messages: result.messages,
        apply_metadata: result.apply_metadata,
        stats: ContextReductionStats {
            invocation_count: 1,
            noop_count: u64::from(!applied),
            bytes_freed: 0,
        },
        stage: Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD.to_owned()),
        guard_state_update: None,
        applied_stages: vec![
            zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD.to_owned(),
        ],
        skipped_stages: Vec::new(),
        skipped_reasons: Vec::new(),
        degraded_stages: Vec::new(),
        remaining_reducible_stage_count: 0,
        final_estimated_input_units,
        stage_remeasure_count: u32::from(applied),
        request_view_provisional: true,
    }
}

pub fn adapt_transcript_stage_metadata_for_test(
    messages: Vec<ModelMessage>,
    apply_metadata: zen_agent_domain::ReductionApplyMetadata,
) -> StageAdapterTestOutcome {
    stage_adapter_test_outcome(
        stages::transcript_llm_autocompact::map_transcript_stage_result(
            messages,
            apply_metadata,
            None,
        ),
    )
}

pub fn adapt_stage_error_for_test(
    stage_id: zen_agent_domain::ReductionStageId,
    messages: Vec<ModelMessage>,
    error_message: &str,
) -> StageAdapterTestOutcome {
    let execution = stage::stage_execution_from_error(
        stage_id,
        messages,
        anyhow::anyhow!(error_message.to_owned()),
    )
    .expect("ordinary fixture failure must degrade and continue");
    stage_adapter_test_outcome(execution)
}

fn stage_adapter_test_outcome(execution: stage::StageExecution) -> StageAdapterTestOutcome {
    let (control, skip_reason) = match execution.control {
        stage::StageControl::Continue { changed: true } => ("continue_changed".to_owned(), None),
        stage::StageControl::Continue { changed: false } => ("continue_unchanged".to_owned(), None),
        stage::StageControl::Skip { reason } => {
            ("skip".to_owned(), Some(reason.canonical_name().to_owned()))
        }
        stage::StageControl::Terminal { .. } => ("terminal".to_owned(), None),
    };
    StageAdapterTestOutcome {
        stage_id: execution.stage_id.canonical_name().to_owned(),
        control,
        skip_reason,
        degraded_reason: execution
            .degraded_reason
            .map(|reason| reason.canonical_name().to_owned()),
        messages: execution.messages,
        apply_metadata: execution.apply_metadata,
        checkpoint_updated: execution.checkpoint_update.is_some(),
        source_range: execution.source_range.map(|range| {
            (
                range.source_first_sequence_no,
                range.source_last_sequence_no,
            )
        }),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_transcript_llm_autocompact_stage_for_test<P, S>(
    messages: Vec<zen_agent_domain::ModelMessage>,
    session_id: SessionId,
    runtime_events: Vec<RuntimeEventRecord>,
    projection_store: &P,
    summarizer: &S,
    policy: ContextReductionPolicy,
    breaker_policy: LlmCompactionBreakerPolicy,
    provider_label: Option<String>,
    model_label: Option<String>,
) -> Result<ProductionReductionTestOutcome>
where
    P: zen_agent_ports::ContextProjectionStorePort + ?Sized,
    S: LlmCompactionSummarizer + ?Sized,
{
    let result = stages::transcript_llm_autocompact::run_transcript_llm_autocompact_stage(
        messages,
        session_id,
        &runtime_events,
        &[],
        projection_store,
        summarizer,
        &policy,
        &breaker_policy,
        provider_label,
        model_label,
        OffsetDateTime::from_unix_timestamp(1_700_000_000)?,
    )
    .await?;
    let applied =
        result.apply_metadata.apply_mode == zen_agent_domain::ReductionApplyMode::InPlaceMutate;
    let bytes_freed = result
        .apply_metadata
        .effective_units_before
        .saturating_sub(result.apply_metadata.effective_units_after) as u64;
    let final_estimated_input_units = result.apply_metadata.effective_units_after;

    Ok(ProductionReductionTestOutcome {
        outcome: ReductionOutcome::NoOp,
        messages: result.messages,
        apply_metadata: result.apply_metadata,
        stats: ContextReductionStats {
            invocation_count: 1,
            noop_count: u64::from(!applied),
            bytes_freed,
        },
        stage: Some(
            zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT.to_owned(),
        ),
        guard_state_update: None,
        applied_stages: if applied {
            vec![zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT.to_owned()]
        } else {
            Vec::new()
        },
        skipped_stages: if applied {
            Vec::new()
        } else {
            vec![zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT.to_owned()]
        },
        skipped_reasons: if applied {
            Vec::new()
        } else {
            vec!["no_eligible_input".to_owned()]
        },
        degraded_stages: Vec::new(),
        remaining_reducible_stage_count: 0,
        final_estimated_input_units,
        stage_remeasure_count: u32::from(applied),
        request_view_provisional: true,
    })
}

fn runtime_events_from_fixture_for_test(
    session_id: SessionId,
    events: Vec<(&str, String)>,
) -> Result<Vec<RuntimeEventRecord>> {
    events
        .into_iter()
        .enumerate()
        .map(|(index, (event_kind, payload_json))| {
            let event_kind = match event_kind {
                "ToolCallCompleted" => RuntimeEventKind::ToolCallCompleted,
                "UserPromptSubmitted" => RuntimeEventKind::UserPromptSubmitted,
                "AssistantTurnCompleted" => RuntimeEventKind::AssistantTurnCompleted,
                other => anyhow::bail!("unsupported fixture event kind: {other}"),
            };
            Ok(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no: (index + 1) as i64,
                event_kind,
                payload_json,
                recorded_at: OffsetDateTime::from_unix_timestamp(1_700_000_000)?,
            })
        })
        .collect::<Result<Vec<_>>>()
}

async fn reduce_messages_for_invocation(
    messages: Vec<ModelMessage>,
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    policy: ContextReductionPolicy,
    session_id: SessionId,
    workspace_id: String,
    guard_state: Option<ContextGuardState>,
    replay_baseline_ranges: Vec<SourceSequenceRange>,
    runtime_events: Vec<RuntimeEventRecord>,
    invocation: ReductionInvocation,
    request_view: ReductionRequestView,
    tool_output_projections: Vec<zen_agent_domain::ToolOutputContextProjectionRecord>,
    transcript_llm_projection_store: Option<Arc<dyn zen_agent_ports::ContextProjectionStorePort>>,
    transcript_llm_summarizer: Option<Arc<dyn LlmCompactionSummarizer>>,
    transcript_llm_breaker_policy: LlmCompactionBreakerPolicy,
    transcript_llm_provider_label: Option<String>,
    transcript_llm_model_label: Option<String>,
) -> Result<AppliedReduction> {
    if !policy.orchestrator_enabled {
        apply_reduction_trace_shadow(trace, invocation);
        return Ok(AppliedReduction {
            messages,
            guard_state_update: None,
            checkpoint_update: None,
        });
    }

    let pressure = crate::session::workflow::context_pressure::ResolvedPressureCalibration {
        pressure_source: ContextPressureSource::from_diagnostic_name(&trace.pressure_source)
            .unwrap_or(ContextPressureSource::HeuristicEstimate),
        pressure_source_legacy_alias: trace.pressure_source_legacy_alias.clone(),
        calibration_source: trace.calibration_source.clone(),
        calibration_note: trace.calibration_note.clone(),
        current_used_units: Some(trace.used_context_units),
        current_limit_units: Some(trace.max_context_units),
    };
    let production_context = production_context_from_trace(
        session_id,
        workspace_id,
        invocation,
        trace,
        guard_state,
        replay_baseline_ranges,
    );
    let orchestrator = ProductionContextReductionOrchestrator;
    let result = orchestrator
        .reduce_before_model_call(ReductionInput {
            messages,
            pressure,
            policy,
            invocation,
            production_context: Some(production_context),
            runtime_events,
            tool_output_projections,
            transcript_llm_projection_store,
            transcript_llm_summarizer,
            transcript_llm_breaker_policy,
            transcript_llm_provider_label,
            transcript_llm_model_label,
            request_view,
        })
        .await?;
    apply_reduction_result_to_trace(trace, invocation, &result);
    if result.apply_metadata.apply_mode != zen_agent_domain::ReductionApplyMode::NoApply {
        final_pressure_recheck_trace(trace, &result.messages);
    }
    Ok(AppliedReduction {
        messages: result.messages,
        guard_state_update: result.guard_state_update,
        checkpoint_update: result.checkpoint_update,
    })
}

pub(crate) fn apply_reduction_trace_shadow(
    trace: &mut crate::session::workflow::submit_prompt::PromptAssemblyTrace,
    invocation: ReductionInvocation,
) {
    trace.reduction_outcome = ReductionOutcome::NoOp.canonical_name().to_owned();
    trace.applied_reduction = AppliedSubmitPromptReduction::default();
    trace.reduction_stage = "shadow".to_owned();
    trace.reduction_bytes_freed = 0;
    trace.reduction_invocation = invocation.canonical_name().to_owned();
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchestrator::NoopContextReductionOrchestrator;
    use uuid::Uuid;
    use zen_agent_domain::{
        AssistantTurnCompletedPayload, ReductionApplyMode, ReductionApplyTarget,
        ToolCallCompletedPayload, UserPromptSubmittedPayload,
    };

    fn runtime_event(
        session_id: &SessionId,
        sequence_no: i64,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> RuntimeEventRecord {
        RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no,
            event_kind,
            payload_json,
            recorded_at: OffsetDateTime::now_utc(),
        }
    }

    fn tool_messages() -> Vec<ModelMessage> {
        vec![
            ModelMessage::system("system"),
            ModelMessage::user("prior context"),
            ModelMessage::tool(
                "tool-2",
                Some("native.echo".to_owned()),
                "repeated_tool_noise ".repeat(120),
            ),
            ModelMessage::tool(
                "tool-3",
                Some("native.echo".to_owned()),
                "repeated_tool_noise ".repeat(120),
            ),
            ModelMessage::user("current prompt"),
        ]
    }

    #[test]
    fn paired_microcompact_uses_provider_id_and_never_replaces_an_unrelated_result() -> Result<()> {
        let session = SessionId(Uuid::new_v4());
        let mut events = repeated_tool_noise_events(&session)?;
        events.insert(0, runtime_event(
            &session, 1, RuntimeEventKind::ToolCallRequested,
            serde_json::json!({
                "task_id": "task-2", "tool_call_id": "tool-2", "provider_tool_call_id": "call_B",
                "tool_name": "native.echo"
            }).to_string(),
        ));
        let stage = stages::microcompact::run_microcompact_stage(None, &events, &[])?
            .expect("repeated noise is eligible");
        assert_eq!(stage.tool_call_id.as_deref(), Some("call_B"));
        let messages = vec![
            ModelMessage::user("earlier turn"),
            ModelMessage::assistant_tool_calls(vec![zen_agent_domain::ModelToolCall {
                tool_call_id: "call_A".into(),
                tool_name: "native.echo".into(),
                arguments_json: "{}".into(),
            }]),
            ModelMessage::tool("call_A", None, "must stay intact".repeat(500)),
            ModelMessage::user("follow up"),
        ];
        let plan = pipeline::build_reduction_apply_plan(&messages, 2, 7, Some("call_B"), &[])
            .expect("plan");
        assert!(plan.apply_target.is_none());
        Ok(())
    }

    #[test]
    fn deterministic_compaction_keeps_active_tools_and_summarizes_whole_history_pairs() {
        let mut messages = vec![
            ModelMessage::system("system"),
            ModelMessage::user("first question"),
            ModelMessage::assistant_tool_calls(vec![zen_agent_domain::ModelToolCall {
                tool_call_id: "paired".into(),
                tool_name: "native.echo".into(),
                arguments_json: "{}".into(),
            }]),
            ModelMessage::tool("paired", None, "the answer".repeat(100)),
        ];
        let active =
            pipeline::build_reduction_apply_plan(&messages, 2, 7, None, &[]).expect("plan");
        assert!(
            active.apply_target.is_none(),
            "never remove the live tool result"
        );
        messages.push(ModelMessage::user("next question"));
        let historical =
            pipeline::build_reduction_apply_plan(&messages, 2, 7, None, &[]).expect("plan");
        let applied = pipeline::apply_deterministic_autocompact_to_messages(
            &messages,
            &historical,
            "earlier summary",
        )
        .expect("summary");
        assert_eq!(
            applied,
            vec![
                messages[0].clone(),
                messages[1].clone(),
                ModelMessage::system("earlier summary"),
                messages[4].clone(),
            ]
        );
    }

    #[test]
    fn projection_bindings_follow_requests_not_sort_order_and_skip_ambiguous_ids() -> Result<()> {
        let session = SessionId(Uuid::new_v4());
        let mut events = repeated_tool_noise_events(&session)?;
        let request =
            |number: i64, wire: &str| {
                runtime_event(
            &session, 1, RuntimeEventKind::ToolCallRequested,
            serde_json::json!({
                "task_id": format!("task-{number}"), "tool_call_id": format!("tool-{number}"),
                "provider_tool_call_id": wire, "tool_name": "native.echo"
            }).to_string(),
        )
            };
        events.insert(0, request(2, "call_Z"));
        events.insert(0, request(3, "call_A"));
        let bindings = crate::session::workflow::tool_history::tool_result_bindings(&events);
        assert_eq!(bindings["tool-2"], "call_Z");
        assert_eq!(bindings["tool-3"], "call_A");
        events.insert(0, request(4, "call_Z"));
        let bindings = crate::session::workflow::tool_history::tool_result_bindings(&events);
        assert!(!bindings.contains_key("tool-2"));
        assert!(!bindings.contains_key("tool-4"));
        assert_eq!(bindings["tool-3"], "call_A");
        Ok(())
    }

    fn repeated_tool_noise_events(session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        let mut events = Vec::new();
        for sequence_no in 2..=7 {
            events.push(runtime_event(
                session_id,
                sequence_no,
                RuntimeEventKind::ToolCallCompleted,
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: format!("tool-{sequence_no}"),
                    task_id: format!("task-{sequence_no}"),
                    turn_id: String::new(),
                    tool_name: "native.echo".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: serde_json::json!({
                        "contract_kind": "tool_succeeded",
                        "truncated": true,
                        "stdout": "repeated_tool_noise repeated_tool_noise repeated_tool_noise repeated_tool_noise",
                        "summary": "repeated_tool_noise"
                    })
                    .to_string(),
                    output_projection_json: None,
                })?,
            ));
        }
        Ok(events)
    }

    fn task_fact_events(session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
        Ok(vec![
            runtime_event(
                session_id,
                2,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: "current_task_goal: implement composable pipeline".to_owned(),
                })?,
            ),
            runtime_event(
                session_id,
                3,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text: "completed_steps: adapter contract frozen".to_owned(),
                })?,
            ),
            runtime_event(
                session_id,
                4,
                RuntimeEventKind::UserPromptSubmitted,
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: "decision: retain source-linked evidence".to_owned(),
                })?,
            ),
            runtime_event(
                session_id,
                5,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text: "completed_steps: checkpoint remains bounded".to_owned(),
                })?,
            ),
        ])
    }

    #[test]
    fn replay_baseline_prevents_double_microcompact() {
        let ranges = vec![SourceSequenceRange {
            source_first_sequence_no: 10,
            source_last_sequence_no: 20,
        }];
        let outcome = pipeline::evaluate_replay_sequence_guard(&ranges, 12, 18);

        assert_eq!(outcome.stage, "replay_sequence_guard");
        assert_eq!(outcome.reason, "replay_baseline_respected");
        assert!(!outcome.allowed);
    }

    #[test]
    fn reduction_apply_plan_maps_source_range_to_prompt_target() {
        let messages = vec![
            ModelMessage::system("system"),
            ModelMessage::user("before"),
            ModelMessage::tool(
                "tool-call-1",
                Some("large_tool".to_owned()),
                "large output body",
            ),
            ModelMessage::user("current prompt"),
        ];

        let plan =
            pipeline::build_reduction_apply_plan(&messages, 10, 20, Some("tool-call-1"), &[])
                .expect("tool target should map to apply target");

        assert_eq!(plan.apply_mode, ReductionApplyMode::NoApply);
        assert_eq!(plan.applied_source_range, Some((10, 20)));
        assert_eq!(
            plan.apply_target,
            Some(ReductionApplyTarget::ToolCallId("tool-call-1".to_owned()))
        );

        let covered_ranges = [SourceSequenceRange {
            source_first_sequence_no: 1,
            source_last_sequence_no: 30,
        }];
        let replay_covered = pipeline::build_reduction_apply_plan(
            &messages,
            10,
            20,
            Some("tool-call-1"),
            &covered_ranges,
        );
        assert!(replay_covered.is_none());
    }

    #[test]
    fn production_pipeline_uses_pressure_percent_not_raw_used_units() -> Result<()> {
        let mut policy = ContextReductionPolicy::default();
        policy.new_reduction_stages_enabled = true;
        policy.microcompact_enabled = true;
        policy.deterministic_autocompact_enabled = true;
        policy.compaction_trigger_percent = 60;

        let outcome = reduce_messages_with_production_pressure_context_and_events_for_test(
            vec![ModelMessage::user("30 percent should not compact")],
            policy,
            ReductionInvocation::SubmitPrompt,
            None,
            Vec::new(),
            Some(300),
            Some(1_000),
            vec![
                (
                    "UserPromptSubmitted",
                    serde_json::to_string(&UserPromptSubmittedPayload {
                        turn_id: String::new(),
                        prompt_text: "current_task_goal: stay below threshold".to_owned(),
                    })?,
                ),
                (
                    "AssistantTurnCompleted",
                    serde_json::to_string(&AssistantTurnCompletedPayload {
                        task_id: String::new(),
                        turn_id: String::new(),
                        assistant_text: "completed_steps: enough evidence exists".to_owned(),
                    })?,
                ),
            ],
        )?;

        assert_eq!(outcome.outcome, ReductionOutcome::NoOp);
        assert_eq!(outcome.stats.bytes_freed, 0);
        Ok(())
    }

    #[test]
    fn soft_threshold_triggers_microcompact_before_autocompact() -> Result<()> {
        let mut policy = ContextReductionPolicy::default();
        policy.new_reduction_stages_enabled = true;
        policy.microcompact_enabled = true;
        policy.deterministic_autocompact_enabled = true;
        policy.compaction_trigger_percent = 60;

        let event_payloads = vec![
            (
                "ToolCallCompleted",
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: "tool-1".to_owned(),
                    task_id: "task-1".to_owned(),
                    turn_id: String::new(),
                    tool_name: "shell".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: serde_json::json!({
                        "stdout": "noise noise noise repeated_tool_noise"
                    })
                    .to_string(),
                    output_projection_json: None,
                })?,
            ),
            (
                "ToolCallCompleted",
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: "tool-2".to_owned(),
                    task_id: "task-2".to_owned(),
                    turn_id: String::new(),
                    tool_name: "shell".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: serde_json::json!({
                        "stdout": "diagnostic diagnostic diagnostic repeated_tool_noise"
                    })
                    .to_string(),
                    output_projection_json: None,
                })?,
            ),
        ];
        let events = runtime_events_from_fixture_for_test(
            SessionId(Uuid::from_u128(0x106)),
            event_payloads,
        )?;
        let outcome = pipeline::reduce_fixture_for_test(policy, 75, Vec::new(), events)
            .expect("microcompact fixture should reduce");

        assert_eq!(
            outcome.outcome,
            ReductionOutcome::MicrocompactProjectionUpdated {
                envelopes_cleared: 2,
                checkpoint_id: None,
            }
        );
        assert_eq!(outcome.stage, "microcompact");
        assert!(outcome.bytes_freed > 0);
        assert_eq!(outcome.guard_last_utilization_pct, Some(75));
        Ok(())
    }

    #[test]
    fn deterministic_autocompact_runs_when_microcompact_has_no_eligible_tool_range() -> Result<()> {
        let mut policy = ContextReductionPolicy::default();
        policy.new_reduction_stages_enabled = true;
        policy.microcompact_enabled = true;
        policy.deterministic_autocompact_enabled = true;
        policy.compaction_trigger_percent = 60;

        let events = runtime_events_from_fixture_for_test(
            SessionId(Uuid::from_u128(0x106)),
            vec![
                (
                    "UserPromptSubmitted",
                    serde_json::to_string(&UserPromptSubmittedPayload {
                        turn_id: String::new(),
                        prompt_text: "current_task_goal: finish m3".to_owned(),
                    })?,
                ),
                (
                    "AssistantTurnCompleted",
                    serde_json::to_string(&AssistantTurnCompletedPayload {
                        task_id: String::new(),
                        turn_id: String::new(),
                        assistant_text: "completed_steps: wired m2".to_owned(),
                    })?,
                ),
            ],
        )?;
        let outcome = pipeline::reduce_fixture_for_test(policy, 85, Vec::new(), events)
            .expect("autocompact fixture should reduce");

        assert_eq!(
            outcome.outcome.canonical_name(),
            "deterministic_compaction_applied"
        );
        assert_eq!(outcome.stage, "deterministic_autocompact");
        assert!(outcome.bytes_freed > 0);
        Ok(())
    }

    #[test]
    fn guard_linked_pipeline_failure_fixture_disables_compaction_after_three_failures() {
        let mut policy = ContextReductionPolicy::default();
        policy.new_reduction_stages_enabled = true;
        policy.microcompact_enabled = true;
        policy.max_consecutive_compaction_failures = 3;

        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)
            .expect("unix timestamp should be valid");
        let mut state = ContextGuardState::new(SessionId(Uuid::from_u128(0x108)), now);
        for utilization in [70_u8, 72, 75] {
            state = state.record_compaction_failure(&policy, utilization, "stage_failed", now);
        }

        assert!(state.compaction_disabled);
        assert_eq!(state.consecutive_compaction_failures, 3);
        assert_eq!(state.last_failure_reason.as_deref(), Some("stage_failed"));
    }

    #[test]
    fn reduction_orchestrator_noop_records_shadow_stats() {
        let _orchestrator: &dyn ContextReductionOrchestrator = &NoopContextReductionOrchestrator;
        let policy = ContextReductionPolicy::default();
        let outcome = orchestrator::reduce_messages_noop(ReductionInput::legacy_noop_for_test(
            vec![
                ModelMessage::system("unchanged"),
                ModelMessage::user("hello"),
            ],
            policy,
            ReductionInvocation::SubmitPrompt,
        ));

        assert_eq!(outcome.outcome, ReductionOutcome::NoOp);
        assert_eq!(outcome.messages.len(), 2);
        assert_eq!(outcome.stats.invocation_count, 1);
        assert_eq!(outcome.stats.noop_count, 1);
        assert_eq!(outcome.stats.bytes_freed, 0);
    }

    #[test]
    fn reduction_apply_metadata_defaults_on_noop() {
        let _orchestrator: &dyn ContextReductionOrchestrator = &NoopContextReductionOrchestrator;
        let messages = vec![
            ModelMessage::system("unchanged"),
            ModelMessage::user("hello"),
        ];
        let outcome = orchestrator::reduce_messages_noop(ReductionInput::legacy_noop_for_test(
            messages.clone(),
            ContextReductionPolicy::default(),
            ReductionInvocation::SubmitPrompt,
        ));

        assert_eq!(outcome.messages, messages);
        assert_eq!(
            outcome.apply_metadata.apply_mode,
            ReductionApplyMode::NoApply
        );
        assert_eq!(
            outcome.apply_metadata.effective_units_before,
            outcome.apply_metadata.effective_units_after
        );
        assert_eq!(
            outcome.apply_metadata.effective_units_after,
            final_pressure_recheck(&outcome.messages)
        );
        assert_eq!(outcome.apply_metadata.applied_source_range, None);
        assert_eq!(outcome.apply_metadata.apply_target, None);
        assert_eq!(outcome.apply_metadata.degraded_reason, None);
    }

    #[test]
    fn production_reduction_input_carries_session_projection_and_guard_context() {
        let session_id = SessionId(Uuid::from_u128(0x102));
        let workspace_id = "workspace-m1".to_owned();
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let guard_state =
            ContextGuardState::new(session_id.clone(), now).record_observation(71, now);

        let context = ProductionReductionContext {
            session_id: session_id.clone(),
            workspace_id: workspace_id.clone(),
            invocation: ReductionInvocation::SubmitPrompt,
            projection_through_sequence_no: Some(42),
            replay_baseline_ranges: vec![
                SourceSequenceRange {
                    source_first_sequence_no: 10,
                    source_last_sequence_no: 20,
                },
                SourceSequenceRange {
                    source_first_sequence_no: 30,
                    source_last_sequence_no: 35,
                },
            ],
            guard_state: Some(guard_state),
        };
        let ranges: Vec<(i64, i64)> = context
            .replay_baseline_ranges
            .iter()
            .map(|range| {
                (
                    range.source_first_sequence_no,
                    range.source_last_sequence_no,
                )
            })
            .collect();

        assert_eq!(context.session_id, session_id);
        assert_eq!(context.workspace_id, workspace_id);
        assert_eq!(context.projection_through_sequence_no, Some(42));
        assert_eq!(ranges, vec![(10, 20), (30, 35)]);
        assert_eq!(
            context
                .guard_state
                .as_ref()
                .and_then(|state| state.last_utilization_pct),
            Some(71)
        );
    }

    #[test]
    fn production_reduction_result_merges_into_prompt_trace() {
        let messages = vec![ModelMessage::system("trace merge")];
        let mut trace =
            crate::session::workflow::submit_prompt::build_prompt_pressure_trace_for_messages(
                &messages,
                crate::session::workflow::submit_prompt::PromptPressureInput::default(),
            );
        let result = orchestrator::ReductionResult {
            outcome: ReductionOutcome::LegacyDeterministicPreserved,
            messages,
            apply_metadata: zen_agent_domain::ReductionApplyMetadata::no_apply(
                estimate_message_units_for_apply_metadata(&[]),
            ),
            stats: ContextReductionStats {
                invocation_count: 1,
                noop_count: 0,
                bytes_freed: 0,
            },
            guard_state_update: None,
            checkpoint_update: None,
            stage: None,
            applied_stages: Vec::new(),
            skipped_stages: Vec::new(),
            degraded_stages: vec![pipeline::ReductionStageEvidence {
                stage_id: zen_agent_domain::ReductionStageId::ToolProjectionReload,
                reason: "stage_failed_continue".to_owned(),
                before_input_units: 1,
                after_input_units: 1,
                source_range: None,
            }],
            final_estimated_input_units: 1,
            remaining_reducible_stage_count: 2,
            stage_remeasure_count: 0,
            request_view_provisional: true,
        };
        apply_reduction_result_to_trace(&mut trace, ReductionInvocation::SubmitPrompt, &result);

        assert_eq!(trace.reduction_outcome, "legacy_deterministic_preserved");
        assert_eq!(trace.reduction_stage, "production");
        assert_eq!(trace.reduction_bytes_freed, 0);
        assert_eq!(trace.reduction_invocation, "submit_prompt");
        // Provisional view is a diagnostic, not another degraded stage.
        assert_eq!(trace.reduction_degraded_reasons.len(), 2);
        let evidence =
            crate::session::context_evidence::AttemptEvidenceBase::from_trace(&mut trace);
        assert_eq!(evidence.reduction.remaining_reducible_stage_count, 2);
        assert_eq!(evidence.reduction.degraded_stage_count, 1);
    }

    #[test]
    fn tool_projection_reload_adapter_reports_continue_changed() {
        let messages = vec![
            ModelMessage::system("system"),
            ModelMessage::tool("tool-1", Some("shell".to_owned()), "raw output ".repeat(80)),
            ModelMessage::user("current prompt"),
        ];
        let direct = stages::tool_projection_reload::run_tool_projection_reload_stage(
            messages.clone(),
            vec![
                stages::tool_projection_reload::ToolProjectionReloadProjection {
                    tool_call_id: "tool-1".to_owned(),
                    projected_content: "bounded projection".to_owned(),
                },
            ],
        );
        let adapted = stage_adapter_test_outcome(
            stages::tool_projection_reload::adapt_tool_projection_reload_stage(
                messages,
                vec![
                    stages::tool_projection_reload::ToolProjectionReloadProjection {
                        tool_call_id: "tool-1".to_owned(),
                        projected_content: "bounded projection".to_owned(),
                    },
                ],
            ),
        );

        assert_eq!(adapted.stage_id, "tool_projection_reload");
        assert_eq!(adapted.control, "continue_changed");
        assert_eq!(adapted.messages, direct.messages);
        assert_eq!(adapted.apply_metadata, direct.apply_metadata);
    }

    #[test]
    fn microcompact_adapter_distinguishes_changed_from_no_eligible_input() -> Result<()> {
        let messages = tool_messages();
        let skipped = stage_adapter_test_outcome(stages::microcompact::adapt_microcompact_stage(
            messages.clone(),
            Some(SessionId(Uuid::new_v4())),
            &[],
            &[],
        )?);
        assert_eq!(skipped.control, "skip");
        assert_eq!(skipped.skip_reason.as_deref(), Some("no_eligible_input"));
        assert_eq!(skipped.messages, messages);

        let session_id = SessionId(Uuid::new_v4());
        let events = repeated_tool_noise_events(&session_id)?;
        let changed = stage_adapter_test_outcome(stages::microcompact::adapt_microcompact_stage(
            tool_messages(),
            Some(session_id),
            &events,
            &[],
        )?);
        assert_eq!(changed.control, "continue_changed");
        assert_eq!(
            changed.apply_metadata.apply_mode,
            ReductionApplyMode::InPlaceMutate
        );
        Ok(())
    }

    #[test]
    fn deterministic_autocompact_adapter_preserves_checkpoint_and_source_range() -> Result<()> {
        let session_id = SessionId(Uuid::new_v4());
        let events = task_fact_events(&session_id)?;
        let adapted = stage_adapter_test_outcome(
            stages::deterministic_autocompact::adapt_deterministic_autocompact_stage(
                vec![
                    ModelMessage::system("system"),
                    ModelMessage::user("prior context ".repeat(160)),
                    ModelMessage::assistant("completed prior work"),
                    ModelMessage::user("current prompt"),
                ],
                Some(session_id),
                &events,
                &[],
            )?,
        );

        assert_eq!(adapted.stage_id, "deterministic_autocompact");
        assert_eq!(adapted.control, "continue_changed");
        assert!(adapted.checkpoint_updated);
        assert_eq!(adapted.source_range, Some((2, 5)));
        assert!(matches!(
            adapted.apply_metadata.apply_mode,
            ReductionApplyMode::InPlaceMutate
        ));
        Ok(())
    }

    #[test]
    fn replay_covered_range_skips_only_the_affected_stage() {
        let mut state = pipeline::ReductionPipelineState::new(
            vec![ModelMessage::system("fixture")],
            10,
            Vec::new(),
        );
        let controls = [
            (
                zen_agent_domain::ReductionStageId::Microcompact,
                stage::StageControl::Skip {
                    reason: zen_agent_domain::ReductionSkipReason::ReplayRangeCovered,
                },
                Some(SourceSequenceRange {
                    source_first_sequence_no: 2,
                    source_last_sequence_no: 7,
                }),
            ),
            (
                zen_agent_domain::ReductionStageId::ToolProjectionReload,
                stage::StageControl::Continue { changed: true },
                None,
            ),
        ];
        let total = controls.len();
        for (index, (stage_id, stage_control, source_range)) in controls.into_iter().enumerate() {
            let mut apply_metadata = zen_agent_domain::ReductionApplyMetadata::no_apply(
                state.current_estimated_input_units,
            );
            if matches!(
                stage_control,
                stage::StageControl::Continue { changed: true }
            ) {
                apply_metadata.apply_mode = ReductionApplyMode::InPlaceMutate;
                apply_metadata.effective_units_after =
                    apply_metadata.effective_units_before.saturating_sub(1);
            }
            state.record(
                stage::StageExecution {
                    stage_id,
                    control: stage_control,
                    messages: state.messages.clone(),
                    apply_metadata,
                    checkpoint_update: None,
                    outcome: ReductionOutcome::NoOp,
                    source_range,
                    degraded_reason: None,
                },
                total.saturating_sub(index + 1) as u32,
            );
        }
        let skipped_stages: Vec<String> = state
            .skipped_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect();
        let applied_stages: Vec<String> = state
            .applied_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect();

        assert_eq!(skipped_stages, vec!["microcompact"]);
        assert_eq!(applied_stages, vec!["tool_projection_reload"]);
        assert_eq!(state.remaining_reducible_stage_count, 0);
    }
}
