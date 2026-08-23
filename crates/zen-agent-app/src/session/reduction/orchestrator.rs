use anyhow::Result;
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_domain::{
    CompactionCheckpointRecord, ContextGuardState, ContextPressureSource, ContextReductionPolicy,
    ContextReductionStats, LlmCompactionBreakerPolicy, ModelMessage, ReductionApplyMetadata,
    ReductionInvocation, ReductionOutcome, RuntimeEventRecord, SessionId,
    ToolOutputContextProjectionRecord, ToolSpec,
};
use zen_agent_ports::ContextProjectionStorePort;

use crate::session::workflow::context_pressure::ResolvedPressureCalibration;
use crate::session::workflow::llm_compaction_integration::LlmCompactionSummarizer;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceSequenceRange {
    pub source_first_sequence_no: i64,
    pub source_last_sequence_no: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProductionReductionContext {
    pub session_id: SessionId,
    pub workspace_id: String,
    pub invocation: ReductionInvocation,
    pub projection_through_sequence_no: Option<i64>,
    pub replay_baseline_ranges: Vec<SourceSequenceRange>,
    pub guard_state: Option<ContextGuardState>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionRequestView {
    pub tools: Vec<ToolSpec>,
    pub protocol_overhead_units: u32,
    pub provisional: bool,
}

impl Default for ReductionRequestView {
    fn default() -> Self {
        Self {
            tools: Vec::new(),
            protocol_overhead_units: 128,
            provisional: true,
        }
    }
}

#[derive(Clone)]
pub(crate) struct ReductionInput {
    pub messages: Vec<ModelMessage>,
    pub pressure: ResolvedPressureCalibration,
    pub policy: ContextReductionPolicy,
    pub invocation: ReductionInvocation,
    pub production_context: Option<ProductionReductionContext>,
    pub runtime_events: Vec<RuntimeEventRecord>,
    pub tool_output_projections: Vec<ToolOutputContextProjectionRecord>,
    pub transcript_llm_projection_store: Option<Arc<dyn ContextProjectionStorePort>>,
    pub transcript_llm_summarizer: Option<Arc<dyn LlmCompactionSummarizer>>,
    pub transcript_llm_breaker_policy: LlmCompactionBreakerPolicy,
    pub transcript_llm_provider_label: Option<String>,
    pub transcript_llm_model_label: Option<String>,
    pub request_view: ReductionRequestView,
}

impl ReductionInput {
    pub(crate) fn legacy_noop_for_test(
        messages: Vec<ModelMessage>,
        policy: ContextReductionPolicy,
        invocation: ReductionInvocation,
    ) -> Self {
        Self {
            messages,
            pressure: ResolvedPressureCalibration {
                pressure_source: ContextPressureSource::HeuristicEstimate,
                pressure_source_legacy_alias: Some("heuristic".to_owned()),
                calibration_source: "none".to_owned(),
                calibration_note: None,
                current_used_units: None,
                current_limit_units: None,
            },
            policy,
            invocation,
            production_context: None,
            runtime_events: Vec::new(),
            tool_output_projections: Vec::new(),
            transcript_llm_projection_store: None,
            transcript_llm_summarizer: None,
            transcript_llm_breaker_policy: LlmCompactionBreakerPolicy::default(),
            transcript_llm_provider_label: None,
            transcript_llm_model_label: None,
            request_view: ReductionRequestView::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionResult {
    pub outcome: ReductionOutcome,
    pub messages: Vec<ModelMessage>,
    pub apply_metadata: ReductionApplyMetadata,
    pub stats: ContextReductionStats,
    pub guard_state_update: Option<ContextGuardState>,
    pub checkpoint_update: Option<CompactionCheckpointRecord>,
    pub stage: Option<String>,
    pub applied_stages: Vec<super::pipeline::ReductionStageEvidence>,
    pub skipped_stages: Vec<super::pipeline::ReductionStageEvidence>,
    pub degraded_stages: Vec<super::pipeline::ReductionStageEvidence>,
    pub final_estimated_input_units: u32,
    pub remaining_reducible_stage_count: u32,
    pub stage_remeasure_count: u32,
    pub request_view_provisional: bool,
}

#[async_trait]
#[allow(dead_code)]
pub(crate) trait ContextReductionOrchestrator: Send + Sync {
    async fn reduce_before_model_call(&self, input: ReductionInput) -> Result<ReductionResult>;
}

#[derive(Debug, Clone, Default)]
pub(crate) struct NoopContextReductionOrchestrator;

#[async_trait]
impl ContextReductionOrchestrator for NoopContextReductionOrchestrator {
    async fn reduce_before_model_call(&self, input: ReductionInput) -> Result<ReductionResult> {
        Ok(reduce_messages_noop(input))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ProductionContextReductionOrchestrator;

#[async_trait]
impl ContextReductionOrchestrator for ProductionContextReductionOrchestrator {
    async fn reduce_before_model_call(&self, input: ReductionInput) -> Result<ReductionResult> {
        if !input.policy.orchestrator_enabled {
            return Ok(reduce_messages_noop(input));
        }
        if !input.policy.new_reduction_stages_enabled {
            return Ok(crate::session::reduction::legacy::reduce_legacy_preserved(
                input,
            ));
        }

        crate::session::reduction::pipeline::reduce_with_guard_linked_pipeline(input).await
    }
}

pub(crate) fn reduce_messages_noop(input: ReductionInput) -> ReductionResult {
    let apply_metadata =
        ReductionApplyMetadata::no_apply(super::final_pressure_recheck(&input.messages));
    let final_estimated_input_units = apply_metadata.effective_units_after;
    let stats = ContextReductionStats {
        invocation_count: 1,
        noop_count: 1,
        bytes_freed: 0,
    };

    let _ = (
        &input.pressure,
        &input.policy,
        input.invocation,
        &input.production_context,
    );
    ReductionResult {
        outcome: ReductionOutcome::NoOp,
        messages: input.messages,
        apply_metadata,
        stats,
        guard_state_update: None,
        checkpoint_update: None,
        stage: Some("shadow".to_owned()),
        applied_stages: Vec::new(),
        skipped_stages: Vec::new(),
        degraded_stages: Vec::new(),
        final_estimated_input_units,
        remaining_reducible_stage_count: 0,
        stage_remeasure_count: 0,
        request_view_provisional: input.request_view.provisional,
    }
}
