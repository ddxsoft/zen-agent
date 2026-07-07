use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelDeliverySource, ChannelKind, ChannelState, ChannelTaskDeliveryLink,
    ChannelTaskDeliveryLinkId, ChannelThreadBinding, ChannelThreadBindingId,
    ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptId, EgressEvent, EgressEventId,
    FeishuChannelReasonCode, TaskId, CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
};
use zen_agent_ports::{
    ChannelOutboundHandle, ChannelStorePort, ChannelTransportRegistryPort, FeishuSendTextRequest,
};

use crate::{
    channel::snapshot::{ChannelDeliveryTickResult, QueuedChannelDeliverySnapshot},
    shared::hashes::compute_payload_hash,
};

pub async fn queue_channel_assistant_response(
    channels: &dyn ChannelStorePort,
    session_id: &str,
    body_text: String,
) -> Result<QueuedChannelDeliverySnapshot> {
    let session_id = zen_agent_domain::SessionId(Uuid::parse_str(session_id)?);
    let Some(thread) = channels
        .list_thread_bindings(None)
        .await?
        .into_iter()
        .find(|binding| binding.session_id == session_id)
    else {
        return Err(anyhow!("channel thread binding not found for session"));
    };

    queue_channel_assistant_response_for_binding(channels, thread, body_text).await
}

pub async fn queue_channel_assistant_response_for_thread(
    channels: &dyn ChannelStorePort,
    thread_binding_id: &str,
    body_text: String,
) -> Result<QueuedChannelDeliverySnapshot> {
    let thread_binding_id = ChannelThreadBindingId(Uuid::parse_str(thread_binding_id)?);
    let Some(thread) = channels
        .list_thread_bindings(None)
        .await?
        .into_iter()
        .find(|binding| binding.thread_binding_id == thread_binding_id)
    else {
        return Err(anyhow!("channel thread binding not found"));
    };

    queue_channel_assistant_response_for_binding(channels, thread, body_text).await
}

pub async fn queue_channel_task_completion_delivery(
    channels: &dyn ChannelStorePort,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    if assistant_text.trim().is_empty() {
        return Ok(None);
    }
    let Some(thread_binding_id) = evidence.thread_binding_id.as_deref() else {
        return Ok(None);
    };
    let purpose = CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY;
    if let Some(existing) = channels.get_task_delivery_link(&task_id, purpose).await? {
        return Ok(Some(QueuedChannelDeliverySnapshot {
            egress_event_id: existing.egress_event_id.0.to_string(),
            delivery_attempt_id: existing.delivery_attempt_id.0.to_string(),
            delivery_state: "LINKED".to_owned(),
        }));
    }

    let task_id_summary = format!("task:***{}", &task_id.0.to_string()[28..]);
    let source = ChannelDeliverySource::task_completion_reply(task_id_summary);
    source.validate()?;
    let queued =
        queue_channel_assistant_response_for_thread(channels, thread_binding_id, assistant_text)
            .await?;
    channels
        .record_task_delivery_link(ChannelTaskDeliveryLink {
            task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
            task_id,
            delivery_purpose: source.delivery_purpose().to_owned(),
            egress_event_id: EgressEventId(Uuid::parse_str(&queued.egress_event_id)?),
            delivery_attempt_id: DeliveryAttemptId(Uuid::parse_str(&queued.delivery_attempt_id)?),
            created_at: OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(Some(queued))
}

async fn queue_channel_assistant_response_for_binding(
    channels: &dyn ChannelStorePort,
    thread: ChannelThreadBinding,
    body_text: String,
) -> Result<QueuedChannelDeliverySnapshot> {
    let now = OffsetDateTime::now_utc();
    let egress = channels
        .record_egress_event(EgressEvent::assistant_response(
            Uuid::new_v4(),
            thread.channel_id,
            thread.thread_binding_id,
            body_text,
            now,
        ))
        .await?;
    let attempt = channels
        .enqueue_delivery_attempt(DeliveryAttempt::queued(
            Uuid::new_v4(),
            egress.egress_event_id.clone(),
            now,
        ))
        .await?;
    Ok(QueuedChannelDeliverySnapshot {
        egress_event_id: egress.egress_event_id.0.to_string(),
        delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
        delivery_state: attempt.state.as_str().to_owned(),
    })
}

pub async fn tick_channel_delivery(
    channels: &dyn ChannelStorePort,
    registry: &dyn ChannelTransportRegistryPort,
    limit: usize,
) -> Result<ChannelDeliveryTickResult> {
    let now = OffsetDateTime::now_utc();
    let attempts = channels.list_due_delivery_attempts(now, limit).await?;
    let mut result = ChannelDeliveryTickResult {
        processed_attempts: 0,
        sent: 0,
        retry_scheduled: 0,
        degraded: 0,
        failed: 0,
    };

    for attempt in attempts {
        result.processed_attempts += 1;
        let in_progress = channels
            .update_delivery_attempt(attempt.clone().in_progress(now))
            .await?;
        let Some(egress) = channels
            .get_egress_event(&in_progress.egress_event_id)
            .await?
        else {
            let _ = channels
                .update_delivery_attempt(in_progress.failed("egress event missing", now))
                .await?;
            result.failed += 1;
            continue;
        };
        let Some(channel) = channels.get_channel(&egress.channel_id).await? else {
            let _ = channels
                .update_delivery_attempt(in_progress.failed("channel missing", now))
                .await?;
            result.failed += 1;
            continue;
        };

        let adapter = registry.resolve_adapter(&channel.adapter_id).await?;
        match adapter.render_outbound(&egress).await {
            Ok(outbound) => {
                let payload_hash = compute_payload_hash(&outbound.payload_json);
                let _ = channels
                    .update_delivery_attempt(in_progress.sent(payload_hash, now))
                    .await?;
                result.sent += 1;
            }
            Err(error) => {
                apply_delivery_failure(channels, in_progress, error.to_string(), now, &mut result)
                    .await?;
            }
        }
    }

    Ok(result)
}

pub async fn tick_channel_transport_delivery(
    channels: &dyn ChannelStorePort,
    registry: &dyn ChannelTransportRegistryPort,
    adapter_id: &str,
    limit: usize,
) -> Result<ChannelDeliveryTickResult> {
    let now = OffsetDateTime::now_utc();
    let attempts = channels.list_due_delivery_attempts(now, limit).await?;
    let mut result = ChannelDeliveryTickResult {
        processed_attempts: 0,
        sent: 0,
        retry_scheduled: 0,
        degraded: 0,
        failed: 0,
    };

    for attempt in attempts {
        let Some(egress) = channels.get_egress_event(&attempt.egress_event_id).await? else {
            result.processed_attempts += 1;
            let _ = channels
                .update_delivery_attempt(attempt.failed("egress event missing", now))
                .await?;
            result.failed += 1;
            continue;
        };
        let Some(channel) = channels.get_channel(&egress.channel_id).await? else {
            result.processed_attempts += 1;
            let _ = channels
                .update_delivery_attempt(attempt.failed("channel missing", now))
                .await?;
            result.failed += 1;
            continue;
        };
        if channel.adapter_id != adapter_id {
            continue;
        }

        result.processed_attempts += 1;
        let in_progress = channels
            .update_delivery_attempt(attempt.clone().in_progress(now))
            .await?;
        let adapter = registry.resolve_adapter(&channel.adapter_id).await?;
        let outbound = match adapter.render_outbound(&egress).await {
            Ok(outbound) => outbound,
            Err(error) => {
                apply_delivery_failure(channels, in_progress, error.to_string(), now, &mut result)
                    .await?;
                continue;
            }
        };
        let Some(handle) = registry
            .resolve_outbound_transport(&channel.adapter_id)
            .await?
        else {
            apply_delivery_failure(
                channels,
                in_progress,
                format!(
                    "channel.registry.outbound_unsupported: {}",
                    channel.adapter_id
                ),
                now,
                &mut result,
            )
            .await?;
            continue;
        };
        match handle {
            ChannelOutboundHandle::ChannelTransport(transport) => {
                match transport.send_outbound(outbound.clone()).await {
                    Ok(outcome) => {
                        let payload_hash = compute_payload_hash(&format!(
                            "{}:{}",
                            outbound.payload_json,
                            outcome.provider_message_id.unwrap_or_default()
                        ));
                        let _ = channels
                            .update_delivery_attempt(in_progress.sent(payload_hash, now))
                            .await?;
                        result.sent += 1;
                    }
                    Err(error) => {
                        apply_delivery_failure(
                            channels,
                            in_progress,
                            error.to_string(),
                            now,
                            &mut result,
                        )
                        .await?;
                    }
                }
            }
            ChannelOutboundHandle::Feishu(_) => {
                apply_delivery_failure(
                    channels,
                    in_progress,
                    "channel.registry.outbound_requires_feishu_tick".to_owned(),
                    now,
                    &mut result,
                )
                .await?;
            }
        }
    }

    Ok(result)
}

pub async fn tick_feishu_delivery(
    channels: &dyn ChannelStorePort,
    registry: &dyn ChannelTransportRegistryPort,
    adapter_id: &str,
    limit: usize,
) -> Result<ChannelDeliveryTickResult> {
    let now = OffsetDateTime::now_utc();
    let attempts = channels.list_due_delivery_attempts(now, limit).await?;
    let mut result = ChannelDeliveryTickResult {
        processed_attempts: 0,
        sent: 0,
        retry_scheduled: 0,
        degraded: 0,
        failed: 0,
    };

    for attempt in attempts {
        let Some(egress) = channels.get_egress_event(&attempt.egress_event_id).await? else {
            continue;
        };
        let Some(channel) = channels.get_channel(&egress.channel_id).await? else {
            continue;
        };
        if channel.adapter_id != adapter_id || channel.kind != ChannelKind::Feishu {
            continue;
        }

        result.processed_attempts += 1;
        let in_progress = channels
            .update_delivery_attempt(attempt.in_progress(now))
            .await?;

        if channel.state != ChannelState::Enabled {
            mark_feishu_degraded(
                channels,
                in_progress,
                FeishuChannelReasonCode::DeliveryConfigMissing,
                now,
                &mut result,
            )
            .await?;
            continue;
        }

        let Some(config) = channels
            .get_feishu_channel_config_by_adapter_id(adapter_id)
            .await?
        else {
            mark_feishu_degraded(
                channels,
                in_progress,
                FeishuChannelReasonCode::DeliveryConfigMissing,
                now,
                &mut result,
            )
            .await?;
            continue;
        };

        if config
            .network_egress_policy_ref
            .as_deref()
            .is_none_or(str::is_empty)
        {
            mark_feishu_degraded(
                channels,
                in_progress,
                FeishuChannelReasonCode::DeliveryNetworkEgressDenied,
                now,
                &mut result,
            )
            .await?;
            continue;
        }

        let Some(thread) = channels
            .list_thread_bindings(Some(&channel.channel_id))
            .await?
            .into_iter()
            .find(|binding| binding.thread_binding_id == egress.thread_binding_id)
        else {
            mark_feishu_degraded(
                channels,
                in_progress,
                FeishuChannelReasonCode::DeliveryBindingUnapproved,
                now,
                &mut result,
            )
            .await?;
            continue;
        };
        if thread.state != ChannelThreadBindingState::Active {
            mark_feishu_degraded(
                channels,
                in_progress,
                FeishuChannelReasonCode::DeliveryBindingUnapproved,
                now,
                &mut result,
            )
            .await?;
            continue;
        }

        let Some(ChannelOutboundHandle::Feishu(transport)) =
            registry.resolve_outbound_transport(adapter_id).await?
        else {
            mark_feishu_degraded(
                channels,
                in_progress,
                FeishuChannelReasonCode::DeliveryConfigMissing,
                now,
                &mut result,
            )
            .await?;
            continue;
        };
        let send = transport
            .send_text(FeishuSendTextRequest {
                adapter_id: adapter_id.to_owned(),
                config,
                receive_id_type: "chat_id".to_owned(),
                receive_id: thread.external_thread_id,
                text: egress.body_text,
                timeout_ms: 1_000,
            })
            .await?;
        if send.reason_code == FeishuChannelReasonCode::DeliveryReady {
            let _ = channels
                .update_delivery_attempt(in_progress.sent(send.adapter_payload_hash, now))
                .await?;
            result.sent += 1;
        } else if send.retryable && in_progress.retry_count + 1 < in_progress.max_attempts {
            let _ = channels
                .update_delivery_attempt(in_progress.retry_scheduled(
                    send.reason_code.as_str(),
                    now,
                    now,
                ))
                .await?;
            result.retry_scheduled += 1;
        } else {
            mark_feishu_degraded(channels, in_progress, send.reason_code, now, &mut result).await?;
        }
    }

    Ok(result)
}

async fn apply_delivery_failure<G: ChannelStorePort + ?Sized>(
    channel_store: &G,
    in_progress: DeliveryAttempt,
    message: String,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<()> {
    let max_attempts = in_progress.max_attempts;
    if in_progress.retry_count + 1 < max_attempts {
        let _ = channel_store
            .update_delivery_attempt(in_progress.retry_scheduled(message, now, now))
            .await?;
        result.retry_scheduled += 1;
    } else {
        let _ = channel_store
            .update_delivery_attempt(in_progress.degraded(
                format!(
                    "retry exhausted after {} attempts: {}",
                    max_attempts, message
                ),
                now,
            ))
            .await?;
        result.degraded += 1;
    }
    Ok(())
}

async fn mark_feishu_degraded<G: ChannelStorePort + ?Sized>(
    channel_store: &G,
    in_progress: DeliveryAttempt,
    reason_code: FeishuChannelReasonCode,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<()> {
    let _ = channel_store
        .update_delivery_attempt(in_progress.degraded(reason_code.as_str(), now))
        .await?;
    result.degraded += 1;
    Ok(())
}
