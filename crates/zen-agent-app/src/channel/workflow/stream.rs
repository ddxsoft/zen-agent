use anyhow::{anyhow, Result};
use zen_agent_domain::{
    AssistantDeltaPayload, AssistantTurnCompletedPayload, ChannelKind,
    ChannelPromptEvidenceRecordedPayload, RuntimeEventKind, RuntimeEventRecord, SessionId, TaskId,
    TaskStateChangedPayload,
};
use zen_agent_ports::{
    ChannelStorePort, ChannelStreamAbandonRequest, ChannelStreamDraftRequest,
    ChannelStreamFinalizeRequest, ChannelStreamHandle, ChannelStreamUpdateRequest,
    ChannelTransportRegistryPort,
};

use crate::channel::snapshot::QueuedChannelDeliverySnapshot;

use super::delivery::{
    queue_channel_stream_fallback_delivery, record_channel_stream_finalized_delivery,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelStreamSupervisorConfig {
    pub enabled: bool,
    pub stream_update_interval_ms: u64,
    pub stream_min_chars_delta: usize,
    pub edit_failure_threshold: u32,
    pub timeout_ms: u64,
}

impl Default for ChannelStreamSupervisorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            stream_update_interval_ms: 1_500,
            stream_min_chars_delta: 64,
            edit_failure_threshold: 1,
            timeout_ms: 1_000,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelStreamSupervisorInput {
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub evidence: ChannelPromptEvidenceRecordedPayload,
    pub events: Vec<RuntimeEventRecord>,
    pub final_assistant_text: String,
    pub config: ChannelStreamSupervisorConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelStreamSupervisorOutcome {
    pub terminal_state: String,
    pub fallback_reason: Option<String>,
    pub delivery: Option<QueuedChannelDeliverySnapshot>,
    pub draft_created: bool,
    pub update_count: usize,
}

#[derive(Debug, Clone)]
struct AssistantDeltaForStream {
    text: String,
    recorded_at: time::OffsetDateTime,
}

pub async fn run_channel_stream_supervisor(
    channels: &dyn ChannelStorePort,
    registry: &dyn ChannelTransportRegistryPort,
    input: ChannelStreamSupervisorInput,
) -> Result<ChannelStreamSupervisorOutcome> {
    let final_text = final_text_from_events(&input.events, &input.final_assistant_text)?;
    if final_text.trim().is_empty() {
        return Ok(ChannelStreamSupervisorOutcome {
            terminal_state: "skipped_empty_final_text".to_owned(),
            fallback_reason: Some("empty_final_text".to_owned()),
            delivery: None,
            draft_created: false,
            update_count: 0,
        });
    }
    if !input.config.enabled {
        return atomic_fallback(
            channels,
            input.task_id,
            input.evidence,
            final_text,
            "stream_disabled".to_owned(),
            false,
            0,
        )
        .await;
    }

    let capability = registry.stream_capability(&input.evidence.adapter_id).await?;
    if !capability.supported {
        return atomic_fallback(
            channels,
            input.task_id,
            input.evidence,
            final_text,
            capability.reason_code,
            false,
            0,
        )
        .await;
    }

    let Some(ChannelStreamHandle::StreamDelivery(stream)) = registry
        .resolve_stream_transport(&input.evidence.adapter_id)
        .await?
    else {
        return atomic_fallback(
            channels,
            input.task_id,
            input.evidence,
            final_text,
            "stream_transport_missing".to_owned(),
            false,
            0,
        )
        .await;
    };

    let Some(thread_binding_id) = input.evidence.thread_binding_id.clone() else {
        return Ok(ChannelStreamSupervisorOutcome {
            terminal_state: "skipped_missing_thread_binding".to_owned(),
            fallback_reason: None,
            delivery: None,
            draft_created: false,
            update_count: 0,
        });
    };
    let channel = channels
        .get_channel_by_adapter_id(&input.evidence.adapter_id)
        .await?
        .ok_or_else(|| anyhow!("channel not found: {}", input.evidence.adapter_id))?;
    let Some(config) = channels
        .get_feishu_channel_config_by_adapter_id(&input.evidence.adapter_id)
        .await?
    else {
        return atomic_fallback(
            channels,
            input.task_id,
            input.evidence,
            final_text,
            "stream_config_missing".to_owned(),
            false,
            0,
        )
        .await;
    };

    let deltas = assistant_deltas_for_task(&input.events, &input.task_id)?;
    let first_text = deltas
        .first()
        .map(|delta| delta.text.clone())
        .unwrap_or_else(|| final_text.clone());

    let draft = match stream
        .send_draft(ChannelStreamDraftRequest {
            adapter_id: input.evidence.adapter_id.clone(),
            config: config.clone(),
            thread_binding_id,
            external_thread_id: input.evidence.external_thread_id.clone(),
            receive_id_type: receive_id_type_for_channel_kind(channel.kind),
            text: first_text,
            timeout_ms: input.config.timeout_ms,
        })
        .await
    {
        Ok(draft) => draft,
        Err(_) => {
            return atomic_fallback(
                channels,
                input.task_id,
                input.evidence,
                final_text,
                "stream_draft_failed".to_owned(),
                false,
                0,
            )
            .await;
        }
    };

    if has_interrupt_or_cancel(&input.events, &input.task_id) {
        let _ = stream
            .abandon_draft(ChannelStreamAbandonRequest {
                config,
                handle: draft.handle,
                timeout_ms: input.config.timeout_ms,
            })
            .await;
        return Ok(ChannelStreamSupervisorOutcome {
            terminal_state: "stream_abandoned".to_owned(),
            fallback_reason: Some("interrupted_or_canceled".to_owned()),
            delivery: None,
            draft_created: true,
            update_count: 0,
        });
    }

    let mut accumulated = String::new();
    let mut last_updated_chars = 0;
    let mut last_update_at = deltas.first().map(|delta| delta.recorded_at);
    let mut update_count = 0;
    let mut update_failures = 0;
    for delta in deltas {
        accumulated.push_str(&delta.text);
        let accumulated_chars = accumulated.chars().count();
        let enough_new_chars = accumulated_chars.saturating_sub(last_updated_chars)
            >= input.config.stream_min_chars_delta;
        let interval_elapsed = last_update_at.is_some_and(|last_update_at| {
            (delta.recorded_at - last_update_at).whole_milliseconds()
                >= input.config.stream_update_interval_ms as i128
        });
        if !(enough_new_chars || interval_elapsed) {
            continue;
        }
        match stream
            .update_draft(ChannelStreamUpdateRequest {
                config: config.clone(),
                handle: draft.handle.clone(),
                text: accumulated.clone(),
                timeout_ms: input.config.timeout_ms,
            })
            .await
        {
            Ok(()) => {
                update_count += 1;
                last_updated_chars = accumulated_chars;
                last_update_at = Some(delta.recorded_at);
            }
            Err(_) => {
                update_failures += 1;
                if update_failures >= input.config.edit_failure_threshold {
                    return atomic_fallback(
                        channels,
                        input.task_id,
                        input.evidence,
                        final_text,
                        "edit_disabled".to_owned(),
                        true,
                        update_count,
                    )
                    .await;
                }
            }
        }
    }

    if stream
        .finalize_draft(ChannelStreamFinalizeRequest {
            config,
            handle: draft.handle,
            text: final_text.clone(),
            timeout_ms: input.config.timeout_ms,
        })
        .await
        .is_err()
    {
        return atomic_fallback(
            channels,
            input.task_id,
            input.evidence,
            final_text,
            "stream_finalize_failed".to_owned(),
            true,
            update_count,
        )
        .await;
    }

    let delivery = record_channel_stream_finalized_delivery(
        channels,
        input.task_id,
        input.evidence,
        final_text,
        draft.adapter_payload_hash,
    )
    .await?;
    Ok(ChannelStreamSupervisorOutcome {
        terminal_state: "stream_finalized".to_owned(),
        fallback_reason: None,
        delivery,
        draft_created: true,
        update_count,
    })
}

fn assistant_deltas_for_task(
    events: &[RuntimeEventRecord],
    task_id: &TaskId,
) -> Result<Vec<AssistantDeltaForStream>> {
    let mut deltas = Vec::new();
    let task_id = task_id.0.to_string();
    for event in events {
        if event.event_kind != RuntimeEventKind::AssistantDelta {
            continue;
        }
        let payload: AssistantDeltaPayload = serde_json::from_str(&event.payload_json)?;
        if payload.task_id == task_id && !payload.delta_text.trim().is_empty() {
            deltas.push(AssistantDeltaForStream {
                text: payload.delta_text,
                recorded_at: event.recorded_at,
            });
        }
    }
    Ok(deltas)
}

fn final_text_from_events(events: &[RuntimeEventRecord], fallback: &str) -> Result<String> {
    for event in events.iter().rev() {
        if event.event_kind != RuntimeEventKind::AssistantTurnCompleted {
            continue;
        }
        let payload: AssistantTurnCompletedPayload = serde_json::from_str(&event.payload_json)?;
        return Ok(payload.assistant_text);
    }
    Ok(fallback.to_owned())
}

fn has_interrupt_or_cancel(events: &[RuntimeEventRecord], task_id: &TaskId) -> bool {
    let task_id = task_id.0.to_string();
    let first_task_sequence_no = events
        .iter()
        .filter_map(|event| task_scoped_sequence_no(event, &task_id))
        .min();
    events.iter().any(|event| match event.event_kind {
        RuntimeEventKind::SessionInterrupted => {
            first_task_sequence_no.is_some_and(|sequence_no| event.sequence_no >= sequence_no)
        }
        RuntimeEventKind::TaskStateChanged => {
            serde_json::from_str::<TaskStateChangedPayload>(&event.payload_json)
                .ok()
                .is_some_and(|payload| {
                    payload.task_id == task_id
                        && matches!(payload.to_state.as_str(), "CANCELED" | "FAILED")
                })
        }
        _ => false,
    })
}

fn task_scoped_sequence_no(event: &RuntimeEventRecord, task_id: &str) -> Option<i64> {
    match event.event_kind {
        RuntimeEventKind::AssistantDelta => {
            let payload: AssistantDeltaPayload = serde_json::from_str(&event.payload_json).ok()?;
            (payload.task_id == task_id).then_some(event.sequence_no)
        }
        RuntimeEventKind::TaskStateChanged => {
            let payload: TaskStateChangedPayload =
                serde_json::from_str(&event.payload_json).ok()?;
            (payload.task_id == task_id).then_some(event.sequence_no)
        }
        _ => None,
    }
}

fn receive_id_type_for_channel_kind(kind: ChannelKind) -> String {
    match kind {
        ChannelKind::Feishu => "chat_id".to_owned(),
        ChannelKind::Email => "thread_id".to_owned(),
    }
}

async fn atomic_fallback(
    channels: &dyn ChannelStorePort,
    task_id: TaskId,
    evidence: ChannelPromptEvidenceRecordedPayload,
    final_text: String,
    reason_code: String,
    draft_created: bool,
    update_count: usize,
) -> Result<ChannelStreamSupervisorOutcome> {
    let delivery = queue_channel_stream_fallback_delivery(
        channels,
        task_id,
        evidence,
        final_text,
        fallback_delivery_reason_code(&reason_code),
    )
    .await?;
    Ok(ChannelStreamSupervisorOutcome {
        terminal_state: "atomic_fallback".to_owned(),
        fallback_reason: Some(reason_code),
        delivery,
        draft_created,
        update_count,
    })
}

fn fallback_delivery_reason_code(reason_code: &str) -> String {
    match reason_code {
        "channel.stream.unsupported_adapter" => "stream_unsupported_adapter".to_owned(),
        "channel.registry.adapter_unsupported" => "stream_registry_unsupported".to_owned(),
        other => other.to_owned(),
    }
}
