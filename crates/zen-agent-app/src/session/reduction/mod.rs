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
    ChatCompletionRequest, CompressionLayer, ContextBudgetEnvelope, ContextBudgetPolicy,
    ContextGuardState, ContextPressureSource, ContextReductionPolicy, ContextReductionStats,
    LlmCompactionBreakerPolicy, LlmCompactionMode, LlmCompactionPolicy, ModelMessage,
    PromptAssemblyPlan, ReductionInvocation, ReductionOutcome, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId,
};

use crate::session::workflow::{
    compression::{deterministic_compaction_summary, CompactionSummarizerRequest},
    llm_compaction_integration::{
        apply_llm_compaction_summary, ApplyLlmCompactionInput, LlmCompactionSummarizer,
        StubLlmCompactionSummarizer,
    },
};

pub use guard::{
    apply_context_guard_failures_for_test, evaluate_final_hard_limit_for_test,
    FinalGuardTestOutcome,
};
pub(crate) use guard::{evaluate_final_hard_limit, FinalGuardInput};
pub(crate) use orchestrator::{
    ContextReductionOrchestrator, NoopContextReductionOrchestrator,
    ProductionContextReductionOrchestrator, ProductionReductionContext, ReductionInput,
    ReductionRequestView, SourceSequenceRange,
};

/// SubmitPrompt has already applied the workflow-owned M3 reduction pipeline before provider
/// preparation. This adapter preserves that result while satisfying the shared attempt boundary.
pub(crate) struct AppliedSubmitPromptReduction;

#[async_trait::async_trait]
impl crate::session::context_planning::preparation::ProviderAttemptReductionPort
    for AppliedSubmitPromptReduction
{
    async fn reduce_planned_attempt(
        &self,
        _plan: &PromptAssemblyPlan,
        request: ChatCompletionRequest,
        _envelope: &ContextBudgetEnvelope,
    ) -> Result<crate::session::context_planning::preparation::ProviderAttemptReductionResult> {
        Ok(
            crate::session::context_planning::preparation::ProviderAttemptReductionResult {
                request,
                remaining_reducible_stage_count: 0,
                degraded_stage_count: 0,
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionNoopTestOutcome {
    pub outcome: ReductionOutcome,
    pub messages: Vec<ModelMessage>,
    pub messages_len: usize,
    pub apply_metadata: zen_agent_domain::ReductionApplyMetadata,
    pub stats: ContextReductionStats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutputReductionTestOutcome {
    pub tier: String,
    pub projected_output_json: String,
    pub bytes_freed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalLlmToolSummaryTestOutcome {
    pub summary_text: String,
    pub mode: String,
    pub validation_failure: Option<String>,
    pub public_diagnostics: String,
}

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
pub struct ReplaySequenceGuardTestOutcome {
    pub allowed: bool,
    pub stage: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionApplyPlanTestOutcome {
    pub apply_mode: zen_agent_domain::ReductionApplyMode,
    pub applied_source_range: Option<(i64, i64)>,
    pub apply_target: Option<zen_agent_domain::ReductionApplyTarget>,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardLinkedPipelineFixtureOutcome {
    pub outcome: ReductionOutcome,
    pub stage: String,
    pub bytes_freed: u64,
    pub guard_last_utilization_pct: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardLinkedPipelineFailureFixtureOutcome {
    pub compaction_disabled: bool,
    pub consecutive_compaction_failures: u8,
    pub last_failure_reason: Option<String>,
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
pub struct StageAccumulationTestOutcome {
    pub applied_stages: Vec<String>,
    pub skipped_stages: Vec<String>,
    pub remaining_reducible_stage_count: u32,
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

pub fn reduce_tool_output_projection_for_test(
    tool_name: &str,
    original_output_json: &str,
    policy: ContextReductionPolicy,
) -> Result<ToolOutputReductionTestOutcome> {
    let (tier, _rule, projected_output_json, _degraded_reason) =
        zen_agent_adapters::reduce_tool_output_projection(
            tool_name,
            original_output_json,
            &policy,
        )?;
    let bytes_freed = original_output_json
        .len()
        .saturating_sub(projected_output_json.len());

    Ok(ToolOutputReductionTestOutcome {
        tier: tier.canonical_name().to_owned(),
        projected_output_json,
        bytes_freed,
    })
}

pub fn reduce_messages_noop_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
) -> ReductionNoopTestOutcome {
    let _orchestrator: &dyn ContextReductionOrchestrator = &NoopContextReductionOrchestrator;
    let result = orchestrator::reduce_messages_noop(ReductionInput::legacy_noop_for_test(
        messages, policy, invocation,
    ));

    ReductionNoopTestOutcome {
        outcome: result.outcome,
        messages_len: result.messages.len(),
        messages: result.messages,
        apply_metadata: result.apply_metadata,
        stats: result.stats,
    }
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

pub fn reduce_messages_with_production_pressure_for_test(
    messages: Vec<ModelMessage>,
    policy: ContextReductionPolicy,
    invocation: ReductionInvocation,
    used_units: u32,
    max_units: u32,
    events: Vec<(&str, String)>,
) -> Result<ProductionReductionTestOutcome> {
    reduce_messages_with_production_pressure_context_and_events_for_test(
        messages,
        policy,
        invocation,
        None,
        Vec::new(),
        Some(used_units),
        Some(max_units),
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

pub type StageControlTestInput = (String, String, Option<String>, Option<(i64, i64)>);

pub fn accumulate_stage_controls_for_test(
    controls: Vec<StageControlTestInput>,
) -> StageAccumulationTestOutcome {
    let mut state = pipeline::ReductionPipelineState::new(
        vec![ModelMessage::system("fixture")],
        10,
        Vec::new(),
    );
    let total = controls.len();
    for (index, (stage, control, reason, source_range)) in controls.into_iter().enumerate() {
        let stage_id = match stage.as_str() {
            "tool_projection_reload" => zen_agent_domain::ReductionStageId::ToolProjectionReload,
            "microcompact" => zen_agent_domain::ReductionStageId::Microcompact,
            "deterministic_autocompact" => {
                zen_agent_domain::ReductionStageId::DeterministicAutocompact
            }
            "transcript_llm_autocompact" => {
                zen_agent_domain::ReductionStageId::TranscriptLlmAutocompact
            }
            other => panic!("unsupported stage fixture: {other}"),
        };
        let skip_reason = reason.as_deref().map(|reason| match reason {
            "replay_range_covered" => zen_agent_domain::ReductionSkipReason::ReplayRangeCovered,
            "below_soft_trigger" => zen_agent_domain::ReductionSkipReason::BelowSoftTrigger,
            "disabled_by_policy" => zen_agent_domain::ReductionSkipReason::DisabledByPolicy,
            "no_eligible_input" => zen_agent_domain::ReductionSkipReason::NoEligibleInput,
            "breaker_open" => zen_agent_domain::ReductionSkipReason::BreakerOpen,
            other => panic!("unsupported skip reason fixture: {other}"),
        });
        let stage_control = match control.as_str() {
            "continue_changed" => stage::StageControl::Continue { changed: true },
            "continue_unchanged" => stage::StageControl::Continue { changed: false },
            "skip" => stage::StageControl::Skip {
                reason: skip_reason.expect("skip fixture needs reason"),
            },
            other => panic!("unsupported control fixture: {other}"),
        };
        let mut apply_metadata =
            zen_agent_domain::ReductionApplyMetadata::no_apply(state.current_estimated_input_units);
        if matches!(
            stage_control,
            stage::StageControl::Continue { changed: true }
        ) {
            apply_metadata.apply_mode = zen_agent_domain::ReductionApplyMode::InPlaceMutate;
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
                source_range: source_range.map(
                    |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                        source_first_sequence_no,
                        source_last_sequence_no,
                    },
                ),
                degraded_reason: None,
            },
            total.saturating_sub(index + 1) as u32,
        );
    }
    StageAccumulationTestOutcome {
        applied_stages: state
            .applied_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect(),
        skipped_stages: state
            .skipped_stages
            .iter()
            .map(|item| item.stage_id.canonical_name().to_owned())
            .collect(),
        remaining_reducible_stage_count: state.remaining_reducible_stage_count,
    }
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

pub fn assert_production_orchestrator_constructible_for_test() {
    let _ = ProductionContextReductionOrchestrator;
}

pub fn inspect_production_reduction_context_for_test(
    session_id: SessionId,
    workspace_id: String,
    projection_through_sequence_no: Option<i64>,
    replay_baseline_ranges: Vec<(i64, i64)>,
    guard_state: Option<ContextGuardState>,
) -> ProductionReductionContextTestOutcome {
    let context = ProductionReductionContext {
        session_id,
        workspace_id,
        invocation: ReductionInvocation::SubmitPrompt,
        projection_through_sequence_no,
        replay_baseline_ranges: replay_baseline_ranges
            .into_iter()
            .map(
                |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                    source_first_sequence_no,
                    source_last_sequence_no,
                },
            )
            .collect(),
        guard_state,
    };

    ProductionReductionContextTestOutcome {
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
    }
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

pub fn merge_production_reduction_trace_for_test(
    invocation: ReductionInvocation,
    outcome: ReductionOutcome,
    stats: ContextReductionStats,
) -> crate::session::workflow::submit_prompt::PromptAssemblyTrace {
    let messages = vec![ModelMessage::system("trace merge")];
    let mut trace =
        crate::session::workflow::submit_prompt::build_prompt_pressure_trace_for_messages(
            &messages,
            crate::session::workflow::submit_prompt::PromptPressureInput::default(),
        );
    let result = orchestrator::ReductionResult {
        outcome,
        messages,
        apply_metadata: zen_agent_domain::ReductionApplyMetadata::no_apply(
            estimate_message_units_for_apply_metadata(&[]),
        ),
        stats,
        guard_state_update: None,
        checkpoint_update: None,
        stage: None,
        applied_stages: Vec::new(),
        skipped_stages: Vec::new(),
        degraded_stages: Vec::new(),
        final_estimated_input_units: 1,
        remaining_reducible_stage_count: 0,
        stage_remeasure_count: 0,
        request_view_provisional: true,
    };
    apply_reduction_result_to_trace(&mut trace, invocation, &result);
    trace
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

pub fn replay_sequence_guard_for_test(
    replay_baseline_ranges: Vec<(i64, i64)>,
    source_sequence_start: i64,
    source_sequence_end: i64,
) -> ReplaySequenceGuardTestOutcome {
    let replay_baseline_ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect::<Vec<_>>();
    let decision = pipeline::evaluate_replay_sequence_guard(
        &replay_baseline_ranges,
        source_sequence_start,
        source_sequence_end,
    );

    ReplaySequenceGuardTestOutcome {
        allowed: decision.allowed,
        stage: decision.stage,
        reason: decision.reason,
    }
}

pub fn build_reduction_apply_plan_for_test(
    messages: &[zen_agent_domain::ModelMessage],
    source_sequence_start: i64,
    source_sequence_end: i64,
    tool_call_id: Option<String>,
    replay_baseline_ranges: &[(i64, i64)],
) -> Result<Option<ReductionApplyPlanTestOutcome>> {
    let ranges = replay_baseline_ranges
        .iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no: *source_first_sequence_no,
                source_last_sequence_no: *source_last_sequence_no,
            },
        )
        .collect::<Vec<_>>();
    Ok(pipeline::build_reduction_apply_plan(
        messages,
        source_sequence_start,
        source_sequence_end,
        tool_call_id.as_deref(),
        &ranges,
    )
    .map(|plan| ReductionApplyPlanTestOutcome {
        apply_mode: plan.apply_mode,
        applied_source_range: plan.applied_source_range,
        apply_target: plan.apply_target,
        degraded_reason: plan.degraded_reason,
    }))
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

pub fn adapt_tool_projection_reload_stage_for_test(
    messages: Vec<zen_agent_domain::ModelMessage>,
    stub_projections: Vec<(String, String)>,
) -> StageAdapterTestOutcome {
    stage_adapter_test_outcome(
        stages::tool_projection_reload::adapt_tool_projection_reload_stage(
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
        ),
    )
}

pub fn adapt_microcompact_stage_for_test(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    events: Vec<RuntimeEventRecord>,
    replay_baseline_ranges: Vec<(i64, i64)>,
) -> Result<StageAdapterTestOutcome> {
    let ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect::<Vec<_>>();
    stages::microcompact::adapt_microcompact_stage(messages, Some(session_id), &events, &ranges)
        .map(stage_adapter_test_outcome)
}

pub fn adapt_deterministic_autocompact_stage_for_test(
    messages: Vec<ModelMessage>,
    session_id: SessionId,
    events: Vec<RuntimeEventRecord>,
    replay_baseline_ranges: Vec<(i64, i64)>,
) -> Result<StageAdapterTestOutcome> {
    let ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect::<Vec<_>>();
    stages::deterministic_autocompact::adapt_deterministic_autocompact_stage(
        messages,
        Some(session_id),
        &events,
        &ranges,
    )
    .map(stage_adapter_test_outcome)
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

pub fn run_guard_linked_pipeline_fixture_for_test(
    policy: ContextReductionPolicy,
    utilization_pct: u8,
    replay_baseline_ranges: Vec<(i64, i64)>,
    events: Vec<(&str, String)>,
) -> Result<GuardLinkedPipelineFixtureOutcome> {
    let session_id = SessionId(uuid::Uuid::from_u128(0x106));
    let replay_baseline_ranges = replay_baseline_ranges
        .into_iter()
        .map(
            |(source_first_sequence_no, source_last_sequence_no)| SourceSequenceRange {
                source_first_sequence_no,
                source_last_sequence_no,
            },
        )
        .collect::<Vec<_>>();
    let events = events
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
        .collect::<Result<Vec<_>>>()?;
    let result =
        pipeline::reduce_fixture_for_test(policy, utilization_pct, replay_baseline_ranges, events)?;

    Ok(GuardLinkedPipelineFixtureOutcome {
        outcome: result.outcome,
        stage: result.stage,
        bytes_freed: result.bytes_freed,
        guard_last_utilization_pct: result.guard_last_utilization_pct,
    })
}

pub fn guard_linked_pipeline_failure_fixture_for_test(
    policy: ContextReductionPolicy,
    utilizations: Vec<u8>,
    failure_reason: &str,
) -> Result<GuardLinkedPipelineFailureFixtureOutcome> {
    let now = OffsetDateTime::from_unix_timestamp(1_700_000_000)?;
    let mut state = ContextGuardState::new(SessionId(uuid::Uuid::from_u128(0x108)), now);
    for utilization in utilizations {
        state = state.record_compaction_failure(&policy, utilization, failure_reason, now);
    }

    Ok(GuardLinkedPipelineFailureFixtureOutcome {
        compaction_disabled: state.compaction_disabled,
        consecutive_compaction_failures: state.consecutive_compaction_failures,
        last_failure_reason: state.last_failure_reason,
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
    trace.reduction_stage = "shadow".to_owned();
    trace.reduction_bytes_freed = 0;
    trace.reduction_invocation = invocation.canonical_name().to_owned();
}
