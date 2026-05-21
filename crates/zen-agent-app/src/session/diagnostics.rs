use anyhow::Result;
use zen_agent_domain::{
    ReactiveRetryAttemptRecordedPayload, RuntimeEventKind, RuntimeEventRecord, SessionId,
};
use zen_agent_ports::ContextProjectionStorePort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestCompactionCheckpointDiagnosticsSnapshot {
    pub checkpoint_id: Option<String>,
    pub layer: Option<String>,
    pub trigger_reason: Option<String>,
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

pub(crate) fn build_prompt_context_compression_readiness_evidence(
    checkpoint: Option<&LatestCompactionCheckpointDiagnosticsSnapshot>,
    latest_retry: Option<&ReactiveRetryAttemptRecordedPayload>,
    fallback_checkpoint_layer: Option<String>,
) -> PromptContextCompressionReadinessEvidence {
    let latest_checkpoint_id = checkpoint.and_then(|diagnostics| diagnostics.checkpoint_id.clone());
    PromptContextCompressionReadinessEvidence {
        compression_layer: checkpoint
            .and_then(|diagnostics| diagnostics.layer.clone())
            .or(fallback_checkpoint_layer),
        latest_checkpoint_id: latest_checkpoint_id.clone(),
        checkpoint_gap: checkpoint.and_then(|diagnostics| diagnostics.checkpoint_gap),
        microcompact_available: checkpoint
            .map(|diagnostics| diagnostics.microcompact_available)
            .unwrap_or(false),
        reactive_retry_available: latest_checkpoint_id.is_some(),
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
