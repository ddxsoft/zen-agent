use super::{MemoryFailureCategory, SessionPromptContext, TaskLifecycleState};
use crate::session::workflow::submit_prompt::PromptAssemblyTrace;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zen_agent_domain::{
    CompressionLayer, ContextPolicySource, ContextReductionPolicy, ProviderUsageRecordedPayload,
    RuntimeEventKind, RuntimeEventRecord,
};

pub(crate) fn nonnegative_sequence_no(sequence_no: i64) -> Option<u64> {
    u64::try_from(sequence_no).ok()
}

pub(crate) fn build_recovery_note(
    prompt_context: &SessionPromptContext,
    memory_recall_state: &str,
    memory_recall_count: usize,
    memory_recall_note: &str,
    memory_recall_error: Option<MemoryFailureCategory>,
) -> String {
    let mut note = match prompt_context.through_sequence_no {
        Some(through_sequence_no) => format!(
            "projection={} through={} memory_recall={}",
            prompt_context.projection_source, through_sequence_no, memory_recall_state
        ),
        None => format!(
            "projection={} memory_recall={}",
            prompt_context.projection_source, memory_recall_state
        ),
    };
    if let Some(layer) = prompt_context.checkpoint_layer.as_deref() {
        note.push_str(" checkpoint=");
        note.push_str(layer);
        if let Some((first, last)) = prompt_context.checkpoint_source_range {
            note.push_str(" source_range=");
            note.push_str(&first.to_string());
            note.push_str("..");
            note.push_str(&last.to_string());
        }
    }
    note.push_str(" memory_recall_count=");
    note.push_str(&memory_recall_count.to_string());
    note.push_str(" memory_recall_note=");
    note.push_str(memory_recall_note);
    if let Some(error_category) = memory_recall_error {
        note.push_str(" memory_recall_error=");
        note.push_str(error_category.as_str());
    }
    note
}

pub(crate) fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LatestProviderUsageRecord {
    pub payload: ProviderUsageRecordedPayload,
    pub recorded_at_unix_secs: u64,
    pub sequence_no: i64,
}

pub(crate) fn latest_provider_usage_record(
    events: &[RuntimeEventRecord],
) -> Option<LatestProviderUsageRecord> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ProviderUsageRecorded {
            return None;
        }
        serde_json::from_str::<ProviderUsageRecordedPayload>(&event.payload_json)
            .ok()
            .map(|payload| {
                let recorded_at = event.recorded_at.unix_timestamp().max(0) as u64;
                LatestProviderUsageRecord {
                    payload,
                    recorded_at_unix_secs: recorded_at,
                    sequence_no: event.sequence_no,
                }
            })
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_reduction_metric_sample(
    workspace_id: String,
    session_id: String,
    task_id: Option<String>,
    policy_source: ContextPolicySource,
    policy_digest: String,
    provider: String,
    model: String,
    effective_max_context_units: u32,
    trace: &PromptAssemblyTrace,
) -> Option<zen_agent_domain::ReductionInvocationMetricSample> {
    let effective_units_before = trace.effective_units_before?;
    let effective_units_after = trace.effective_units_after?;
    Some(zen_agent_domain::ReductionInvocationMetricSample {
        sample_id: Uuid::new_v4().to_string(),
        task_id,
        session_id,
        comparability_key: zen_agent_domain::ReductionMetricsComparabilityKey {
            workspace_id,
            policy_digest,
            policy_source,
            provider,
            model,
            effective_max_context_units,
            invocation_kind: reduction_invocation_kind_from_str(&trace.reduction_invocation)?,
            sample_schema_revision: 1,
        },
        effective_units_before,
        effective_units_after,
        reduction_apply_mode: reduction_apply_mode_from_str(&trace.reduction_apply_mode)?,
        reduction_outcome: trace.reduction_outcome.clone(),
        reduction_stage: trace.reduction_stage.clone(),
        context_exhausted: trace.reduction_outcome == "context_exhausted",
        compaction_disabled: false,
        replay_baseline_skipped: trace.reduction_stage == "replay_sequence_guard",
        degraded_reason: trace
            .reduction_apply_degraded_reason
            .clone()
            .or_else(|| trace.degraded_reason.clone()),
        recorded_at_unix_secs: time::OffsetDateTime::now_utc().unix_timestamp(),
    })
}

fn reduction_invocation_kind_from_str(
    value: &str,
) -> Option<zen_agent_domain::ReductionInvocationKind> {
    match value {
        "submit_prompt" => Some(zen_agent_domain::ReductionInvocationKind::SubmitPrompt),
        "tool_loop_recheck" => Some(zen_agent_domain::ReductionInvocationKind::ToolLoopRecheck),
        _ => None,
    }
}

fn reduction_apply_mode_from_str(value: &str) -> Option<zen_agent_domain::ReductionApplyMode> {
    match value {
        "in_place_mutate" => Some(zen_agent_domain::ReductionApplyMode::InPlaceMutate),
        "projection_reload" => Some(zen_agent_domain::ReductionApplyMode::ProjectionReload),
        "no_apply" => Some(zen_agent_domain::ReductionApplyMode::NoApply),
        _ => None,
    }
}

pub(crate) fn digest_context_reduction_policy(policy: &ContextReductionPolicy) -> String {
    let payload = serde_json::to_vec(policy).unwrap_or_default();
    format!("sha256:{:x}", Sha256::digest(payload))
}

pub(crate) fn classify_memory_error_category(message: &str) -> MemoryFailureCategory {
    let lower = message.to_ascii_lowercase();
    if lower.contains("sqlite") || lower.contains("database") || lower.contains("sql") {
        MemoryFailureCategory::Store
    } else if lower.contains("validation") || lower.contains("invalid") || lower.contains("must ") {
        MemoryFailureCategory::Validation
    } else if lower.contains("io") || lower.contains("path") || lower.contains("file") {
        MemoryFailureCategory::Io
    } else {
        MemoryFailureCategory::Unknown
    }
}

pub(crate) fn mcp_server_id_from_normalized_tool_name(tool_name: &str) -> Option<&str> {
    let rest = tool_name.strip_prefix("mcp.")?;
    let (server_id, raw_tool_name) = rest.split_once('.')?;
    if server_id.is_empty() || raw_tool_name.is_empty() {
        return None;
    }
    Some(server_id)
}

pub(crate) fn compression_layer_from_str(value: &str) -> Option<CompressionLayer> {
    match value {
        "prompt_replay" => Some(CompressionLayer::PromptReplay),
        "microcompact" => Some(CompressionLayer::Microcompact),
        "session_memory_checkpoint" => Some(CompressionLayer::SessionMemoryCheckpoint),
        "reactive_retry_compaction" => Some(CompressionLayer::ReactiveRetryCompaction),
        _ => None,
    }
}
