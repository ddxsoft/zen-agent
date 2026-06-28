use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ContextPressureSource, ContextReductionPolicy, ContextReductionStats, ModelMessage,
    ReductionInvocation, ReductionOutcome,
};

use crate::session::workflow::context_pressure::ResolvedPressureCalibration;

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
