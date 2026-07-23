use crate::app::contracts::ChannelDeliverySourceAuthorizationPort;
use anyhow::{anyhow, Result};
use std::sync::Arc;
use zen_agent_domain::{
    AssistantDeltaPayload, AssistantTurnCompletedPayload, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ChannelKind, ChannelPromptEvidenceRecordedPayload,
    ChannelState, RuntimeEventKind, RuntimeEventRecord, SessionId, TaskId, TaskStateChangedPayload,
};
use zen_agent_domain::{
    Channel, ChannelDeliveryGovernanceDisposition, ChannelThreadBinding, DeliveryAttemptId,
    EgressEvent, FeishuChannelConfig,
};
use zen_agent_ports::ChannelStreamDeliveryPort;
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, ChannelPairingStorePort, ChannelStorePort,
    ChannelStreamAbandonRequest, ChannelStreamDraftRequest, ChannelStreamDraftResult,
    ChannelStreamFinalizeRequest, ChannelStreamHandle, ChannelStreamUpdateRequest,
    ChannelTransportRegistryPort,
};

use crate::channel::{
    snapshot::QueuedChannelDeliverySnapshot,
    workflow::governance::{
        evaluate_and_admit_channel_delivery, ChannelDeliveryGovernanceOutcome,
        ChannelDeliveryGovernanceRequest,
    },
};

use super::delivery::{
    queue_channel_stream_fallback_delivery_with_reservation,
    record_channel_stream_finalized_delivery_with_reservation,
    record_channel_stream_governance_outcome,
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
    channels: Arc<dyn ChannelStorePort>,
    governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pairings: Arc<dyn ChannelPairingStorePort>,
    source_authorization: Arc<dyn ChannelDeliverySourceAuthorizationPort>,
    channel: Channel,
    thread: ChannelThreadBinding,
    reservation_id: DeliveryAttemptId,
    governance_egress: EgressEvent,
    governance_outcome: Option<ChannelDeliveryGovernanceOutcome>,
    stream: Option<Arc<dyn ChannelStreamDeliveryPort>>,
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
    channels: Arc<dyn ChannelStorePort>,
    governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pairings: Arc<dyn ChannelPairingStorePort>,
    source_authorization: Arc<dyn ChannelDeliverySourceAuthorizationPort>,
    registry: &dyn ChannelTransportRegistryPort,
    task_id: TaskId,
    _session_id: SessionId,
    evidence: ChannelPromptEvidenceRecordedPayload,
    config: ChannelStreamSupervisorConfig,
) -> Result<Option<ChannelStreamSupervisorSession>> {
    if !config.enabled {
        return Ok(None);
    }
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
    let thread_id =
        zen_agent_domain::ChannelThreadBindingId(uuid::Uuid::parse_str(&thread_binding_id)?);
    let Some(thread) = channels
        .list_thread_bindings(Some(&channel.channel_id))
        .await?
        .into_iter()
        .find(|candidate| candidate.thread_binding_id == thread_id)
    else {
        return Ok(None);
    };
    let Some(feishu_config) = channels
        .get_feishu_channel_config_by_adapter_id(&evidence.adapter_id)
        .await?
    else {
        return Ok(None);
    };
    let reservation_id = DeliveryAttemptId(uuid::Uuid::new_v4());
    let governance_egress = EgressEvent::assistant_response(
        uuid::Uuid::new_v4(),
        channel.channel_id.clone(),
        thread.thread_binding_id.clone(),
        "stream_reservation",
        time::OffsetDateTime::now_utc(),
    );
    let initial_outcome = evaluate_and_admit_channel_delivery(
        channels.as_ref(),
        pairings.as_ref(),
        governance.as_ref(),
        source_authorization.as_ref(),
        ChannelDeliveryGovernanceRequest {
            channel: &channel,
            thread: &thread,
            egress: &governance_egress,
            delivery_attempt_id: reservation_id.clone(),
            body_bytes: 0,
            now: time::OffsetDateTime::now_utc(),
        },
    )
    .await;
    let governance_outcome = (initial_outcome.disposition
        != ChannelDeliveryGovernanceDisposition::Allow)
        .then_some(initial_outcome);
    let stream = if governance_outcome.is_none() {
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
        Some(stream)
    } else {
        None
    };
    Ok(Some(ChannelStreamSupervisorSession {
        task_id,
        adapter_id: evidence.adapter_id.clone(),
        thread_binding_id,
        external_thread_id: evidence.external_thread_id.clone(),
        receive_id_type: receive_id_type_for_channel_kind(channel.kind.clone()),
        evidence,
        config,
        feishu_config,
        channels,
        governance,
        pairings,
        source_authorization,
        channel,
        thread,
        reservation_id,
        governance_egress,
        governance_outcome,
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
    async fn admit_text(&mut self, text: &str) -> bool {
        let outcome = evaluate_and_admit_channel_delivery(
            self.channels.as_ref(),
            self.pairings.as_ref(),
            self.governance.as_ref(),
            self.source_authorization.as_ref(),
            ChannelDeliveryGovernanceRequest {
                channel: &self.channel,
                thread: &self.thread,
                egress: &self.governance_egress,
                delivery_attempt_id: self.reservation_id.clone(),
                body_bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
                now: time::OffsetDateTime::now_utc(),
            },
        )
        .await;
        if outcome.disposition == ChannelDeliveryGovernanceDisposition::Allow {
            true
        } else {
            self.governance_outcome = Some(outcome);
            false
        }
    }

    async fn governance_terminal_outcome(
        &self,
        final_text: String,
    ) -> Result<ChannelStreamSupervisorOutcome> {
        let outcome = self
            .governance_outcome
            .as_ref()
            .ok_or_else(|| anyhow!("stream governance outcome missing"))?;
        let mut terminal =
            stream_governance_terminal_outcome(outcome, self.draft.is_some(), self.update_count);
        terminal.delivery = record_channel_stream_governance_outcome(
            self.channels.as_ref(),
            self.reservation_id.clone(),
            self.task_id.clone(),
            self.evidence.clone(),
            final_text,
            outcome,
        )
        .await?;
        Ok(terminal)
    }
    pub async fn push_delta(
        &mut self,
        delta: String,
        recorded_at: time::OffsetDateTime,
    ) -> Result<()> {
        if delta.trim().is_empty()
            || self.fallback_reason.is_some()
            || self.governance_outcome.is_some()
        {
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
        if self.governance_outcome.is_some() || !self.admit_text(&final_text).await {
            return self.governance_terminal_outcome(final_text).await;
        }
        if let Some(reason) = self.fallback_reason.clone() {
            return atomic_fallback_with_reservation(
                channels,
                self.reservation_id.clone(),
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
            return atomic_fallback_with_reservation(
                channels,
                self.reservation_id.clone(),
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
        let Some(stream) = self.stream.as_ref() else {
            return self.governance_terminal_outcome(final_text).await;
        };
        if stream
            .finalize_draft(ChannelStreamFinalizeRequest {
                config: self.feishu_config,
                handle: draft.handle,
                text: final_text.clone(),
                timeout_ms: self.config.timeout_ms,
            })
            .await
            .is_err()
        {
            return atomic_fallback_with_reservation(
                channels,
                self.reservation_id.clone(),
                self.task_id,
                self.evidence,
                final_text,
                "stream_finalize_failed".to_owned(),
                true,
                self.update_count,
            )
            .await;
        }
        let delivery = record_channel_stream_finalized_delivery_with_reservation(
            channels,
            self.reservation_id.clone(),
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
            if let Some(stream) = self.stream.as_ref() {
                let _ = stream
                    .abandon_draft(ChannelStreamAbandonRequest {
                        config: self.feishu_config,
                        handle: draft.handle,
                        timeout_ms: self.config.timeout_ms,
                    })
                    .await;
            }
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
        let Some(draft_handle) = self.draft.as_ref().map(|draft| draft.handle.clone()) else {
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
        let accumulated = self.accumulated.clone();
        if !self.admit_text(&accumulated).await {
            return Ok(());
        }
        let Some(stream) = self.stream.as_ref() else {
            return Ok(());
        };
        match stream
            .update_draft(ChannelStreamUpdateRequest {
                config: self.feishu_config.clone(),
                handle: draft_handle,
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
        if !self.admit_text(&text).await {
            return Ok(());
        }
        let Some(stream) = self.stream.as_ref() else {
            return Ok(());
        };
        match stream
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
    channels: Arc<dyn ChannelStorePort>,
    governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pairings: Arc<dyn ChannelPairingStorePort>,
    registry: &dyn ChannelTransportRegistryPort,
    input: ChannelStreamSupervisorInput,
) -> Result<ChannelStreamSupervisorOutcome> {
    run_channel_stream_supervisor_with_source_authorization(
        channels,
        governance,
        pairings,
        Arc::new(TaskCompletionSourceAuthorization),
        registry,
        input,
    )
    .await
}

struct TaskCompletionSourceAuthorization;

#[async_trait::async_trait]
impl ChannelDeliverySourceAuthorizationPort for TaskCompletionSourceAuthorization {
    async fn inspect_channel_delivery_source(
        &self,
        _evidence: &zen_agent_domain::ChannelDeliverySourceEvidence,
        _now: time::OffsetDateTime,
    ) -> Result<crate::app::contracts::ChannelDeliverySourceAuthorization> {
        Ok(crate::app::contracts::ChannelDeliverySourceAuthorization {
            scheduler_allowed: true,
            autonomy_allowed: true,
            delegation_allowed: true,
        })
    }
}
pub(crate) async fn run_channel_stream_supervisor_with_source_authorization(
    channels: Arc<dyn ChannelStorePort>,
    governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pairings: Arc<dyn ChannelPairingStorePort>,
    source_authorization: Arc<dyn ChannelDeliverySourceAuthorizationPort>,
    registry: &dyn ChannelTransportRegistryPort,
    input: ChannelStreamSupervisorInput,
) -> Result<ChannelStreamSupervisorOutcome> {
    let final_text =
        final_text_from_events(&input.events, &input.final_assistant_text, &input.task_id)?;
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
            channels.as_ref(),
            input.task_id,
            input.evidence,
            final_text,
            "stream_disabled".to_owned(),
            false,
            0,
        )
        .await;
    }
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
    let thread_id =
        zen_agent_domain::ChannelThreadBindingId(uuid::Uuid::parse_str(&thread_binding_id)?);
    let Some(thread) = channels
        .list_thread_bindings(Some(&channel.channel_id))
        .await?
        .into_iter()
        .find(|candidate| candidate.thread_binding_id == thread_id)
    else {
        return Ok(ChannelStreamSupervisorOutcome {
            terminal_state: "skipped_missing_thread_binding".to_owned(),
            fallback_reason: None,
            delivery: None,
            draft_created: false,
            update_count: 0,
        });
    };
    let reservation_id = DeliveryAttemptId(uuid::Uuid::new_v4());
    let governance_egress = EgressEvent::assistant_response(
        uuid::Uuid::new_v4(),
        channel.channel_id.clone(),
        thread.thread_binding_id.clone(),
        "stream_reservation",
        time::OffsetDateTime::now_utc(),
    );
    let governance_outcome = evaluate_and_admit_channel_delivery(
        channels.as_ref(),
        pairings.as_ref(),
        governance.as_ref(),
        source_authorization.as_ref(),
        ChannelDeliveryGovernanceRequest {
            channel: &channel,
            thread: &thread,
            egress: &governance_egress,
            delivery_attempt_id: reservation_id.clone(),
            body_bytes: u64::try_from(final_text.len())?,
            now: time::OffsetDateTime::now_utc(),
        },
    )
    .await;
    if governance_outcome.disposition != ChannelDeliveryGovernanceDisposition::Allow {
        let mut terminal = stream_governance_terminal_outcome(&governance_outcome, false, 0);
        terminal.delivery = record_channel_stream_governance_outcome(
            channels.as_ref(),
            reservation_id,
            input.task_id,
            input.evidence,
            final_text,
            &governance_outcome,
        )
        .await?;
        return Ok(terminal);
    }
    let capability = registry
        .stream_capability(&input.evidence.adapter_id)
        .await?;
    if !capability.supported {
        return atomic_fallback_with_reservation(
            channels.as_ref(),
            reservation_id.clone(),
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
        return atomic_fallback_with_reservation(
            channels.as_ref(),
            reservation_id.clone(),
            input.task_id,
            input.evidence,
            final_text,
            "stream_transport_missing".to_owned(),
            false,
            0,
        )
        .await;
    };
    let Some(config) = channels
        .get_feishu_channel_config_by_adapter_id(&input.evidence.adapter_id)
        .await?
    else {
        return atomic_fallback_with_reservation(
            channels.as_ref(),
            reservation_id.clone(),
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
        receive_id_type: receive_id_type_for_channel_kind(channel.kind.clone()),
        evidence: input.evidence,
        config: input.config,
        feishu_config: config,
        channels: channels.clone(),
        governance,
        pairings,
        source_authorization,
        channel,
        thread,
        reservation_id,
        governance_egress,
        governance_outcome: None,
        stream: Some(stream),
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
    session.finalize(channels.as_ref(), final_text).await
}

fn stream_governance_terminal_outcome(
    outcome: &ChannelDeliveryGovernanceOutcome,
    draft_created: bool,
    update_count: usize,
) -> ChannelStreamSupervisorOutcome {
    let terminal_state = match outcome.disposition {
        ChannelDeliveryGovernanceDisposition::Paused => "governance_paused",
        ChannelDeliveryGovernanceDisposition::Retry => "governance_retry",
        ChannelDeliveryGovernanceDisposition::DeadLetter => "governance_dead_letter",
        ChannelDeliveryGovernanceDisposition::Allow => "governance_allow",
    };
    ChannelStreamSupervisorOutcome {
        terminal_state: terminal_state.to_owned(),
        fallback_reason: outcome.reason_code.clone(),
        delivery: None,
        draft_created,
        update_count,
    }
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

fn final_text_from_events(
    events: &[RuntimeEventRecord],
    fallback: &str,
    task_id: &TaskId,
) -> Result<String> {
    let task_id = task_id.0.to_string();
    for event in events.iter().rev() {
        match event.event_kind {
            RuntimeEventKind::AssistantTurnCompleted => {
                let payload: AssistantTurnCompletedPayload =
                    serde_json::from_str(&event.payload_json)?;
                if payload.task_id.is_empty() || payload.task_id == task_id {
                    return Ok(payload.assistant_text);
                }
            }
            RuntimeEventKind::AssistantTurnFailed => {
                let payload: AssistantTurnFailedPayload =
                    serde_json::from_str(&event.payload_json)?;
                if payload.task_id.is_empty() || payload.task_id == task_id {
                    return Ok(safe_model_terminal_message(&payload.category).to_owned());
                }
            }
            RuntimeEventKind::AssistantTurnInterrupted => {
                let payload: AssistantTurnInterruptedPayload =
                    serde_json::from_str(&event.payload_json)?;
                if payload.task_id.is_empty() || payload.task_id == task_id {
                    if payload.partial_output_preserved && !payload.partial_text.trim().is_empty() {
                        return Ok(bounded_channel_terminal_text(&payload.partial_text));
                    }
                    return Ok(safe_model_terminal_message(&payload.category).to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(fallback.to_owned())
}

fn safe_model_terminal_message(category: &str) -> &'static str {
    match category {
        "timeout" => "The model request timed out. Please try again.",
        "rate_limited" => "The model request was rate limited. Please try again later.",
        "unavailable" => "The model service is temporarily unavailable. Please try again later.",
        "authentication" => "The model service could not authenticate the request.",
        "invalid_request" => "The model could not process this request.",
        _ => "The model call failed. Please try again.",
    }
}

fn bounded_channel_terminal_text(text: &str) -> String {
    const MAX_CHARS: usize = 4_000;
    let mut chars = text.chars();
    let bounded = chars.by_ref().take(MAX_CHARS).collect::<String>();
    if chars.next().is_some() {
        format!("{bounded}\n[partial output truncated]")
    } else {
        bounded
    }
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
    atomic_fallback_with_reservation(
        channels,
        DeliveryAttemptId(uuid::Uuid::new_v4()),
        task_id,
        evidence,
        final_text,
        reason_code,
        draft_created,
        update_count,
    )
    .await
}

async fn atomic_fallback_with_reservation(
    channels: &dyn ChannelStorePort,
    reservation_id: DeliveryAttemptId,
    task_id: TaskId,
    evidence: ChannelPromptEvidenceRecordedPayload,
    final_text: String,
    reason_code: String,
    draft_created: bool,
    update_count: usize,
) -> Result<ChannelStreamSupervisorOutcome> {
    let delivery = queue_channel_stream_fallback_delivery_with_reservation(
        channels,
        reservation_id,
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
