use anyhow::{anyhow, Result};
use std::sync::Arc;
use zen_agent_domain::FeishuChannelConfig;
use zen_agent_domain::{
    AssistantDeltaPayload, AssistantTurnCompletedPayload, ChannelKind,
    ChannelPromptEvidenceRecordedPayload, ChannelState, RuntimeEventKind, RuntimeEventRecord,
    SessionId, TaskId, TaskStateChangedPayload,
};
use zen_agent_ports::ChannelStreamDeliveryPort;
use zen_agent_ports::{
    ChannelStorePort, ChannelStreamAbandonRequest, ChannelStreamDraftRequest,
    ChannelStreamDraftResult, ChannelStreamFinalizeRequest, ChannelStreamHandle,
    ChannelStreamUpdateRequest, ChannelTransportRegistryPort,
};

use crate::channel::snapshot::QueuedChannelDeliverySnapshot;

use super::delivery::{
    queue_channel_stream_fallback_delivery,
    record_channel_stream_finalized_delivery_with_provider_summary,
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

pub struct ChannelStreamSupervisorSession {
    task_id: TaskId,
    evidence: ChannelPromptEvidenceRecordedPayload,
    config: ChannelStreamSupervisorConfig,
    feishu_config: FeishuChannelConfig,
    stream: Arc<dyn ChannelStreamDeliveryPort>,
    adapter_id: String,
    thread_binding_id: String,
    external_thread_id: String,
    receive_id_type: String,
    draft: Option<ChannelStreamDraftResult>,
    accumulated: String,
    last_updated_chars: usize,
    last_update_at: Option<time::OffsetDateTime>,
    update_count: usize,
    update_failures: u32,
    fallback_reason: Option<String>,
}

pub async fn begin_channel_stream_supervisor(
    channels: &dyn ChannelStorePort,
    registry: &dyn ChannelTransportRegistryPort,
    task_id: TaskId,
    _session_id: SessionId,
    evidence: ChannelPromptEvidenceRecordedPayload,
    config: ChannelStreamSupervisorConfig,
) -> Result<Option<ChannelStreamSupervisorSession>> {
    if !config.enabled {
        return Ok(None);
    }
    let capability = registry.stream_capability(&evidence.adapter_id).await?;
    if !capability.supported {
        return Ok(None);
    }
    let Some(ChannelStreamHandle::StreamDelivery(stream)) = registry
        .resolve_stream_transport(&evidence.adapter_id)
        .await?
    else {
        return Ok(None);
    };
    let Some(thread_binding_id) = evidence.thread_binding_id.clone() else {
        return Ok(None);
    };
    let Some(channel) = channels
        .get_channel_by_adapter_id(&evidence.adapter_id)
        .await?
    else {
        return Ok(None);
    };
    if channel.state != ChannelState::Enabled {
        return Ok(None);
    }
    let Some(feishu_config) = channels
        .get_feishu_channel_config_by_adapter_id(&evidence.adapter_id)
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(ChannelStreamSupervisorSession {
        task_id,
        adapter_id: evidence.adapter_id.clone(),
        thread_binding_id,
        external_thread_id: evidence.external_thread_id.clone(),
        receive_id_type: receive_id_type_for_channel_kind(channel.kind),
        evidence,
        config,
        feishu_config,
        stream,
        draft: None,
        accumulated: String::new(),
        last_updated_chars: 0,
        last_update_at: None,
        update_count: 0,
        update_failures: 0,
        fallback_reason: None,
    }))
}

impl ChannelStreamSupervisorSession {
    pub async fn push_delta(
        &mut self,
        delta: String,
        recorded_at: time::OffsetDateTime,
    ) -> Result<()> {
        if delta.trim().is_empty() || self.fallback_reason.is_some() {
            return Ok(());
        }
        self.accumulated.push_str(&delta);
        self.send_draft_if_needed(delta, recorded_at).await?;
        if self.fallback_reason.is_some() {
            return Ok(());
        }
        self.maybe_update(recorded_at).await
    }

    pub async fn finalize(
        mut self,
        channels: &dyn ChannelStorePort,
        final_text: String,
    ) -> Result<ChannelStreamSupervisorOutcome> {
        if final_text.trim().is_empty() {
            return Ok(ChannelStreamSupervisorOutcome {
                terminal_state: "skipped_empty_final_text".to_owned(),
                fallback_reason: Some("empty_final_text".to_owned()),
                delivery: None,
                draft_created: self.draft.is_some(),
                update_count: self.update_count,
            });
        }
        if let Some(reason) = self.fallback_reason.clone() {
            return atomic_fallback(
                channels,
                self.task_id,
                self.evidence,
                final_text,
                reason,
                self.draft.is_some(),
                self.update_count,
            )
            .await;
        }
        if self.draft.is_none() {
            self.push_delta(final_text.clone(), time::OffsetDateTime::now_utc())
                .await?;
        }
        let Some(draft) = self.draft.take() else {
            return atomic_fallback(
                channels,
                self.task_id,
                self.evidence,
                final_text,
                "stream_draft_failed".to_owned(),
                false,
                self.update_count,
            )
            .await;
        };
        let provider_message_id_summary = draft.provider_message_id_summary.clone();
        if self
            .stream
            .finalize_draft(ChannelStreamFinalizeRequest {
                config: self.feishu_config,
                handle: draft.handle,
                text: final_text.clone(),
                timeout_ms: self.config.timeout_ms,
            })
            .await
            .is_err()
        {
            return atomic_fallback(
                channels,
                self.task_id,
                self.evidence,
                final_text,
                "stream_finalize_failed".to_owned(),
                true,
                self.update_count,
            )
            .await;
        }
        let delivery = record_channel_stream_finalized_delivery_with_provider_summary(
            channels,
            self.task_id,
            self.evidence,
            final_text,
            draft.adapter_payload_hash,
            provider_message_id_summary,
        )
        .await?;
        Ok(ChannelStreamSupervisorOutcome {
            terminal_state: "stream_finalized".to_owned(),
            fallback_reason: None,
            delivery,
            draft_created: true,
            update_count: self.update_count,
        })
    }

    pub async fn abandon(mut self) -> Result<ChannelStreamSupervisorOutcome> {
        let draft_created = self.draft.is_some();
        if let Some(draft) = self.draft.take() {
            let _ = self
                .stream
                .abandon_draft(ChannelStreamAbandonRequest {
                    config: self.feishu_config,
                    handle: draft.handle,
                    timeout_ms: self.config.timeout_ms,
                })
                .await;
        }
        Ok(ChannelStreamSupervisorOutcome {
            terminal_state: "stream_abandoned".to_owned(),
            fallback_reason: Some("interrupted_or_canceled".to_owned()),
            delivery: None,
            draft_created,
            update_count: self.update_count,
        })
    }

    async fn maybe_update(&mut self, recorded_at: time::OffsetDateTime) -> Result<()> {
        let Some(draft) = self.draft.as_ref() else {
            return Ok(());
        };
        let accumulated_chars = self.accumulated.chars().count();
        let enough_new_chars = accumulated_chars.saturating_sub(self.last_updated_chars)
            >= self.config.stream_min_chars_delta;
        let interval_elapsed = self.last_update_at.is_some_and(|last_update_at| {
            (recorded_at - last_update_at).whole_milliseconds()
                >= self.config.stream_update_interval_ms as i128
        });
        if !(enough_new_chars || interval_elapsed) {
            return Ok(());
        }
        match self
            .stream
            .update_draft(ChannelStreamUpdateRequest {
                config: self.feishu_config.clone(),
                handle: draft.handle.clone(),
                text: self.accumulated.clone(),
                timeout_ms: self.config.timeout_ms,
            })
            .await
        {
            Ok(()) => {
                self.update_count += 1;
                self.last_updated_chars = accumulated_chars;
                self.last_update_at = Some(recorded_at);
            }
            Err(_) => {
                self.update_failures += 1;
                if self.update_failures >= self.config.edit_failure_threshold {
                    self.fallback_reason = Some("edit_disabled".to_owned());
                }
            }
        }
        Ok(())
    }

    async fn send_draft_if_needed(
        &mut self,
        text: String,
        recorded_at: time::OffsetDateTime,
    ) -> Result<()> {
        if self.draft.is_some() {
            return Ok(());
        }
        match self
            .stream
            .send_draft(ChannelStreamDraftRequest {
                adapter_id: self.adapter_id.clone(),
                config: self.feishu_config.clone(),
                thread_binding_id: self.thread_binding_id.clone(),
                external_thread_id: self.external_thread_id.clone(),
                receive_id_type: self.receive_id_type.clone(),
                text,
                timeout_ms: self.config.timeout_ms,
            })
            .await
        {
            Ok(draft) => {
                self.draft = Some(draft);
                self.last_update_at = Some(recorded_at);
            }
            Err(_) => {
                self.fallback_reason = Some("stream_draft_failed".to_owned());
            }
        }
        Ok(())
    }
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

    let capability = registry
        .stream_capability(&input.evidence.adapter_id)
        .await?;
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

    let mut session = ChannelStreamSupervisorSession {
        task_id: input.task_id.clone(),
        adapter_id: input.evidence.adapter_id.clone(),
        thread_binding_id,
        external_thread_id: input.evidence.external_thread_id.clone(),
        receive_id_type: receive_id_type_for_channel_kind(channel.kind),
        evidence: input.evidence,
        config: input.config,
        feishu_config: config,
        stream,
        draft: None,
        accumulated: String::new(),
        last_updated_chars: 0,
        last_update_at: None,
        update_count: 0,
        update_failures: 0,
        fallback_reason: None,
    };
    let deltas = assistant_deltas_for_task(&input.events, &input.task_id)?;
    if has_interrupt_or_cancel(&input.events, &input.task_id) {
        let (text, recorded_at) = if let Some(delta) = deltas.first() {
            (delta.text.clone(), delta.recorded_at)
        } else {
            (final_text.clone(), time::OffsetDateTime::now_utc())
        };
        session.accumulated.push_str(&text);
        session.send_draft_if_needed(text, recorded_at).await?;
        return session.abandon().await;
    }
    for delta in deltas {
        session.push_delta(delta.text, delta.recorded_at).await?;
    }
    session.finalize(channels, final_text).await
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
