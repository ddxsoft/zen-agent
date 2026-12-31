use anyhow::Result;
use zen_agent_domain::{
    LlmCompactionPolicy, ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, RuntimeEventRecord,
    SessionId,
};
use zen_agent_ports::ContextProjectionStorePort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestCompactionCheckpointDiagnosticsSnapshot {
    pub checkpoint_id: Option<String>,
    pub layer: Option<String>,
    pub trigger_reason: Option<String>,
    pub source_sequence_start: Option<i64>,
    pub source_sequence_end: Option<i64>,
    pub checkpoint_gap: Option<i64>,
    pub microcompact_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptContextCompressionReadinessEvidence {
    pub compression_layer: Option<String>,
    pub latest_checkpoint_id: Option<String>,
    pub checkpoint_gap: Option<i64>,
    pub microcompact_available: bool,
    pub reactive_retry_available: bool,
    pub latest_retry_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmCompactionDiagnosticsSnapshot {
    pub policy_enabled: bool,
    pub configured_mode: String,
    pub active_mode: String,
    pub breaker_state: String,
    pub breaker_reason: Option<String>,
    pub consecutive_failures: u32,
    pub latest_attempt_id: Option<String>,
    pub latest_attempt_layer: Option<String>,
    pub latest_attempt_state: Option<String>,
    pub latest_attempt_provider: Option<String>,
    pub latest_attempt_model: Option<String>,
    pub latest_attempt_input_units: Option<u32>,
    pub latest_attempt_output_units: Option<u32>,
    pub latest_attempt_fallback_reason: Option<String>,
    pub latest_attempt_validation_failure: Option<String>,
    pub latest_attempt_cost_micros: Option<u64>,
    pub deterministic_fallback_available: bool,
}

pub async fn build_llm_compaction_diagnostics<P>(
    store: &P,
    session_id: &SessionId,
    policy: &LlmCompactionPolicy,
) -> Result<LlmCompactionDiagnosticsSnapshot>
where
    P: ContextProjectionStorePort + ?Sized,
{
    let breaker = store.get_llm_compaction_breaker(session_id).await?;
    let attempt = store.get_latest_llm_compaction_attempt(session_id).await?;
    let breaker_state = breaker
        .as_ref()
        .map(|record| record.state.as_str().to_owned())
        .unwrap_or_else(|| {
            if policy.enabled {
                "closed".to_owned()
            } else {
                "operator_disabled".to_owned()
            }
        });
    let active_mode = if !policy.enabled {
        "deterministic"
    } else if breaker_state == "open"
        || breaker_state == "operator_disabled"
        || attempt
            .as_ref()
            .is_some_and(|record| record.mode.as_str() == "fallback")
    {
        "fallback"
    } else {
        policy.mode.as_str()
    };
    Ok(LlmCompactionDiagnosticsSnapshot {
        policy_enabled: policy.enabled,
        configured_mode: policy.mode.as_str().to_owned(),
        active_mode: active_mode.to_owned(),
        breaker_state,
        breaker_reason: breaker
            .as_ref()
            .and_then(|record| record.reason.map(|reason| reason.as_str().to_owned())),
        consecutive_failures: breaker
            .as_ref()
            .map(|record| record.consecutive_failures)
            .unwrap_or(0),
        latest_attempt_id: attempt
            .as_ref()
            .map(|record| record.attempt_id.0.to_string()),
        latest_attempt_layer: attempt
            .as_ref()
            .map(|record| record.layer.as_str().to_owned()),
        latest_attempt_state: attempt
            .as_ref()
            .map(|record| record.result_state.as_str().to_owned()),
        latest_attempt_provider: attempt
            .as_ref()
            .and_then(|record| record.provider_label.clone()),
        latest_attempt_model: attempt
            .as_ref()
            .and_then(|record| record.model_label.clone()),
        latest_attempt_input_units: attempt.as_ref().map(|record| record.input_units),
        latest_attempt_output_units: attempt.as_ref().map(|record| record.output_units),
        latest_attempt_fallback_reason: attempt
            .as_ref()
            .and_then(|record| record.fallback_reason.clone()),
        latest_attempt_validation_failure: attempt.as_ref().and_then(|record| {
            record
                .validation_failure
                .map(|failure| failure.as_str().to_owned())
        }),
        latest_attempt_cost_micros: attempt.as_ref().and_then(|record| record.cost_micros),
        deterministic_fallback_available: true,
    })
}

pub async fn build_latest_compaction_checkpoint_diagnostics<P>(
    store: &P,
    session_id: &SessionId,
    latest_sequence_no: Option<i64>,
) -> Result<LatestCompactionCheckpointDiagnosticsSnapshot>
where
    P: ContextProjectionStorePort + ?Sized,
{
    let checkpoint = store.get_latest_compaction_checkpoint(session_id).await?;
    let checkpoint_gap = checkpoint.as_ref().and_then(|record| {
        latest_sequence_no.map(|latest| latest.saturating_sub(record.evidence.source_sequence_end))
    });
    let microcompact_available = checkpoint
        .as_ref()
        .map(|record| record.evidence.layer.as_str() == "microcompact")
        .unwrap_or(false);
    Ok(LatestCompactionCheckpointDiagnosticsSnapshot {
        checkpoint_id: checkpoint
            .as_ref()
            .map(|record| record.evidence.checkpoint_id.0.to_string()),
        layer: checkpoint
            .as_ref()
            .map(|record| record.evidence.layer.as_str().to_owned()),
        trigger_reason: checkpoint
            .as_ref()
            .map(|record| record.evidence.trigger_reason.clone()),
        source_sequence_start: checkpoint
            .as_ref()
            .map(|record| record.evidence.source_sequence_start),
        source_sequence_end: checkpoint
            .as_ref()
            .map(|record| record.evidence.source_sequence_end),
        checkpoint_gap,
        microcompact_available,
    })
}

pub(crate) fn latest_reactive_retry_attempt_payload(
    events: &[RuntimeEventRecord],
) -> Option<ReactiveRetryAttemptRecordedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ReactiveRetryAttemptRecorded)
        .and_then(|event| {
            serde_json::from_str::<ReactiveRetryAttemptRecordedPayload>(&event.payload_json).ok()
        })
}

// A measured retry can have valid evidence without owning a persisted range.
// A checkpoint from earlier versions is also evidence, not permission to resend.
pub(crate) fn has_reactive_retry_evidence(
    checkpoint: Option<&LatestCompactionCheckpointDiagnosticsSnapshot>,
    retry: Option<&ReactiveRetryAttemptRecordedPayload>,
) -> bool {
    retry.is_some() || checkpoint.is_some_and(|value| value.checkpoint_id.is_some())
}

pub(crate) fn build_prompt_context_compression_readiness_evidence(
    checkpoint: Option<&LatestCompactionCheckpointDiagnosticsSnapshot>,
    latest_retry: Option<&ReactiveRetryAttemptRecordedPayload>,
    fallback_checkpoint_layer: Option<String>,
) -> PromptContextCompressionReadinessEvidence {
    PromptContextCompressionReadinessEvidence {
        compression_layer: checkpoint
            .and_then(|diagnostics| diagnostics.layer.clone())
            .or(fallback_checkpoint_layer),
        latest_checkpoint_id: checkpoint.and_then(|diagnostics| diagnostics.checkpoint_id.clone()),
        checkpoint_gap: checkpoint.and_then(|diagnostics| diagnostics.checkpoint_gap),
        microcompact_available: checkpoint
            .map(|diagnostics| diagnostics.microcompact_available)
            .unwrap_or(false),
        reactive_retry_available: has_reactive_retry_evidence(checkpoint, latest_retry),
        latest_retry_state: latest_retry.map(|payload| payload.result_state.clone()),
    }
}

pub(crate) fn client_safe_relative_path(path: Option<String>) -> Option<String> {
    let path = path?;
    if path.trim().is_empty() {
        return None;
    }
    let normalized = path.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(":/") || normalized.contains("../") {
        return None;
    }
    Some(normalized)
}
