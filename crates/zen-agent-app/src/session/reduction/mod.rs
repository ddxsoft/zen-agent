pub mod guard;

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    CompressionLayer, ContextGuardState, ContextPressureSource, ContextReductionPolicy,
    ContextReductionStats, LlmCompactionBreakerPolicy, LlmCompactionMode, LlmCompactionPolicy,
    ModelMessage, ReductionInvocation, ReductionOutcome, SessionId,
};

use crate::session::workflow::context_pressure::ResolvedPressureCalibration;
use crate::session::workflow::{
    compression::{deterministic_compaction_summary, CompactionSummarizerRequest},
    llm_compaction_integration::{
        apply_llm_compaction_summary, ApplyLlmCompactionInput, StubLlmCompactionSummarizer,
    },
};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionalLlmToolSummaryTestOutcome {
    pub summary_text: String,
    pub mode: String,
    pub validation_failure: Option<String>,
    pub public_diagnostics: String,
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
