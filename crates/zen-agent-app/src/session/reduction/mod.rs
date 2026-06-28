pub mod guard;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ContextPressureSource, ContextReductionPolicy, ContextReductionStats, ModelMessage,
    ReductionInvocation, ReductionOutcome,
};

use crate::session::workflow::context_pressure::ResolvedPressureCalibration;

pub use guard::apply_context_guard_failures_for_test;

#[derive(Debug, Clone)]
pub(crate) struct ReductionInput {
    pub messages: Vec<ModelMessage>,
    pub pressure: ResolvedPressureCalibration,
    pub policy: ContextReductionPolicy,
    pub invocation: ReductionInvocation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReductionResult {
    pub outcome: ReductionOutcome,
    pub messages: Vec<ModelMessage>,
    pub stats: ContextReductionStats,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReductionNoopTestOutcome {
    pub outcome: ReductionOutcome,
    pub messages_len: usize,
    pub stats: ContextReductionStats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutputReductionTestOutcome {
    pub tier: String,
    pub projected_output_json: String,
    pub bytes_freed: usize,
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
    let result = reduce_messages_noop(ReductionInput {
        messages,
        pressure: ResolvedPressureCalibration {
            pressure_source: ContextPressureSource::HeuristicEstimate,
            pressure_source_legacy_alias: Some("heuristic".to_owned()),
            calibration_source: "none".to_owned(),
            calibration_note: None,
            calibrated_used_units: None,
        },
        policy,
        invocation,
    });

    ReductionNoopTestOutcome {
        outcome: result.outcome,
        messages_len: result.messages.len(),
        stats: result.stats,
    }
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

fn reduce_messages_noop(input: ReductionInput) -> ReductionResult {
    let stats = ContextReductionStats {
        invocation_count: 1,
        noop_count: 1,
        bytes_freed: 0,
    };

    let _ = (&input.pressure, &input.policy, input.invocation);
    ReductionResult {
        outcome: ReductionOutcome::NoOp,
        messages: input.messages,
        stats,
    }
}
