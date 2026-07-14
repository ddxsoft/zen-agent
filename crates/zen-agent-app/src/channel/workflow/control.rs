use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use zen_agent_domain::{
    Channel, ChannelControlDisposition, ChannelControlIntent, ChannelControlKind,
    ChannelControlOutcome, ChannelIdentityBinding, ChannelIdentityBindingState,
    ChannelThreadBinding, ChannelThreadBindingState, ChannelTraceId, SessionLifecycleState,
    TaskLifecycleState,
};
use zen_agent_ports::{
    ChannelControlDeliveryEnqueueRequest, ChannelPairingStorePort, ChannelStorePort,
    CredentialPoolPort, LatestChannelDeliveryRecord,
};

use crate::{
    app::contracts::{ChannelControlSessionPort, ChannelSessionResolver, ChannelTaskReader},
    channel::{
        api::ConfigureChannelImControlsRequest,
        snapshot::{ChannelControlSnapshot, ChannelSnapshot},
    },
    shared::time::format_rfc3339,
};

use crate::app::services::channel::build_channel_snapshot;

pub(crate) async fn configure_channel_im_controls(
    channels: &dyn ChannelStorePort,
    request: ConfigureChannelImControlsRequest,
) -> Result<ChannelSnapshot> {
    let channel = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
        .ok_or_else(|| anyhow!("channel not found: {}", request.adapter_id))?;
    let channel = channels
        .update_channel_im_controls_enabled(&channel.channel_id, request.enabled)
        .await?
        .ok_or_else(|| anyhow!("channel not found: {}", request.adapter_id))?;
    Ok(build_channel_snapshot(channel))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_channel_control(
    channels: &dyn ChannelStorePort,
    pairings: &dyn ChannelPairingStorePort,
    credentials: Option<&dyn CredentialPoolPort>,
    sessions: &dyn ChannelSessionResolver,
    tasks: &dyn ChannelTaskReader,
    control_sessions: &dyn ChannelControlSessionPort,
    channel: &Channel,
    identity_binding: Option<&ChannelIdentityBinding>,
    thread_binding: Option<&ChannelThreadBinding>,
    trace_id: Option<ChannelTraceId>,
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
    intent: ChannelControlIntent,
) -> Result<ChannelControlSnapshot> {
    let command_kind = intent.kind();
    if !channel.im_controls_enabled {
        return outcome_snapshot(
            trace_id.as_ref(),
            ChannelControlOutcome::new(
                command_kind,
                ChannelControlDisposition::Denied,
                "control.disabled",
                "#zen control: disabled",
            )?,
        );
    }

    let active_scope = identity_binding.is_some_and(|binding| {
        binding.channel_id == channel.channel_id
            && binding.external_user_id == external_user_id
            && binding.state == ChannelIdentityBindingState::Active
    }) && thread_binding.is_some_and(|binding| {
        binding.channel_id == channel.channel_id
            && binding.external_thread_id == external_thread_id
            && binding.state == ChannelThreadBindingState::Active
    });
    let Some(thread_binding) = thread_binding.filter(|_| active_scope) else {
        return outcome_snapshot(
            trace_id.as_ref(),
            ChannelControlOutcome::new(
                command_kind,
                ChannelControlDisposition::Denied,
                "control.binding.active_required",
                "#zen control: active binding required",
            )?,
        );
    };
    let Some(session) = sessions
        .get_channel_session(&thread_binding.session_id)
        .await?
    else {
        return outcome_snapshot(
            trace_id.as_ref(),
            ChannelControlOutcome::new(
                command_kind,
                ChannelControlDisposition::Denied,
                "control.binding.active_required",
                "#zen control: active binding required",
            )?,
        );
    };

    let outcome = match intent {
        ChannelControlIntent::Stop => {
            let interrupt = control_sessions
                .interrupt_channel_session(&thread_binding.session_id)
                .await?;
            build_stop_outcome(interrupt.changed, &interrupt.lifecycle_state)?
        }
        ChannelControlIntent::Status => {
            let task_state = tasks
                .latest_channel_task_for_session(&thread_binding.session_id)
                .await?
                .map(|task| task.lifecycle_state);
            build_status_outcome(session.lifecycle_state, task_state)?
        }
        ChannelControlIntent::Delivery => {
            let latest = channels
                .get_latest_delivery_for_thread(&thread_binding.thread_binding_id)
                .await?;
            build_delivery_outcome(latest.as_ref())?
        }
        ChannelControlIntent::PairingApprove { .. }
        | ChannelControlIntent::PairingReject { .. } => {
            let _ = (pairings, credentials, adapter_id);
            ChannelControlOutcome::new(
                command_kind,
                ChannelControlDisposition::Unavailable,
                "control.unavailable",
                "#zen control: unavailable",
            )?
        }
    };

    if matches!(
        outcome.disposition,
        ChannelControlDisposition::Denied | ChannelControlDisposition::Unavailable
    ) {
        return outcome_snapshot(trace_id.as_ref(), outcome);
    }
    queue_control_outcome(
        channels,
        channel,
        thread_binding,
        trace_id.as_ref(),
        outcome,
        OffsetDateTime::now_utc(),
    )
    .await
}

fn build_stop_outcome(changed: bool, lifecycle_state: &str) -> Result<ChannelControlOutcome> {
    let (disposition, reason_code) = if changed {
        (
            ChannelControlDisposition::Succeeded,
            "control.stop.interrupted",
        )
    } else {
        (
            ChannelControlDisposition::AlreadyApplied,
            "control.stop.already_interrupted",
        )
    };
    ChannelControlOutcome::new(
        ChannelControlKind::Stop,
        disposition,
        reason_code,
        format!("#zen stop: session={lifecycle_state}"),
    )
}

fn build_status_outcome(
    session_state: SessionLifecycleState,
    task_state: Option<TaskLifecycleState>,
) -> Result<ChannelControlOutcome> {
    let task_state = task_state
        .map(|state| state.as_str().to_owned())
        .unwrap_or_else(|| "NONE".to_owned());
    ChannelControlOutcome::new(
        ChannelControlKind::Status,
        ChannelControlDisposition::Succeeded,
        "control.status.ready",
        format!(
            "#zen status: binding=ACTIVE session={} task={task_state}",
            session_state.as_str()
        ),
    )
}

fn build_delivery_outcome(
    latest: Option<&LatestChannelDeliveryRecord>,
) -> Result<ChannelControlOutcome> {
    let (purpose, state, retry, reason, updated_at) = match latest {
        Some(latest) => (
            latest.delivery_purpose.as_str().to_owned(),
            latest.delivery_attempt.state.as_str().to_owned(),
            latest.delivery_attempt.retry_count,
            stable_delivery_reason(latest.delivery_attempt.terminal_reason.as_deref()),
            format_rfc3339(latest.delivery_attempt.updated_at)?,
        ),
        None => (
            "NONE".to_owned(),
            "NONE".to_owned(),
            0,
            "none".to_owned(),
            "none".to_owned(),
        ),
    };
    ChannelControlOutcome::new(
        ChannelControlKind::Delivery,
        ChannelControlDisposition::Succeeded,
        "control.delivery.ready",
        format!(
            "#zen delivery: purpose={purpose} state={state} retry={retry} reason={reason} updated_at={updated_at}"
        ),
    )
}

fn stable_delivery_reason(reason: Option<&str>) -> String {
    reason
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 96
                && value.chars().all(|character| {
                    character.is_ascii_lowercase()
                        || character.is_ascii_digit()
                        || matches!(character, '.' | '_' | '-')
                })
        })
        .unwrap_or("none")
        .to_owned()
}

async fn queue_control_outcome(
    channels: &dyn ChannelStorePort,
    channel: &Channel,
    thread_binding: &ChannelThreadBinding,
    trace_id: Option<&ChannelTraceId>,
    outcome: ChannelControlOutcome,
    now: OffsetDateTime,
) -> Result<ChannelControlSnapshot> {
    let Some(trace_id) = trace_id else {
        return outcome_snapshot(None, outcome);
    };
    match channels
        .enqueue_control_delivery(ChannelControlDeliveryEnqueueRequest {
            channel_trace_id: trace_id.clone(),
            channel_id: channel.channel_id.clone(),
            thread_binding_id: thread_binding.thread_binding_id.clone(),
            body_text: outcome.response_text.clone(),
            now,
        })
        .await
    {
        Ok(queued) => Ok(ChannelControlSnapshot {
            channel_trace_id: Some(trace_id.0.to_string()),
            command_kind: outcome.command_kind.as_str().to_owned(),
            disposition: outcome.disposition.as_str().to_owned(),
            reason_code: outcome.reason_code,
            response_queue_failed: false,
            egress_event_id: Some(queued.egress_event.egress_event_id.0.to_string()),
            delivery_attempt_id: Some(queued.delivery_attempt.delivery_attempt_id.0.to_string()),
        }),
        Err(_) => Ok(ChannelControlSnapshot {
            channel_trace_id: Some(trace_id.0.to_string()),
            command_kind: outcome.command_kind.as_str().to_owned(),
            disposition: outcome.disposition.as_str().to_owned(),
            reason_code: outcome.reason_code,
            response_queue_failed: true,
            egress_event_id: None,
            delivery_attempt_id: None,
        }),
    }
}

fn outcome_snapshot(
    trace_id: Option<&ChannelTraceId>,
    outcome: ChannelControlOutcome,
) -> Result<ChannelControlSnapshot> {
    Ok(ChannelControlSnapshot {
        channel_trace_id: trace_id.map(|value| value.0.to_string()),
        command_kind: outcome.command_kind.as_str().to_owned(),
        disposition: outcome.disposition.as_str().to_owned(),
        reason_code: outcome.reason_code,
        response_queue_failed: false,
        egress_event_id: None,
        delivery_attempt_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{build_delivery_outcome, build_status_outcome, build_stop_outcome};
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        ChannelControlDisposition, ChannelDeliveryPurpose, DeliveryAttempt, EgressEventId,
        SessionLifecycleState,
    };
    use zen_agent_ports::LatestChannelDeliveryRecord;

    #[test]
    fn stop_outcome_distinguishes_first_and_repeated_interrupt() {
        let first = build_stop_outcome(true, "INTERRUPTED").expect("first stop");
        let repeated = build_stop_outcome(false, "INTERRUPTED").expect("repeated stop");
        assert_eq!(first.reason_code, "control.stop.interrupted");
        assert_eq!(first.disposition, ChannelControlDisposition::Succeeded);
        assert_eq!(repeated.reason_code, "control.stop.already_interrupted");
        assert_eq!(
            repeated.disposition,
            ChannelControlDisposition::AlreadyApplied
        );
        assert_eq!(first.response_text, "#zen stop: session=INTERRUPTED");
        assert_eq!(first.response_text, repeated.response_text);
    }

    #[test]
    fn status_outcome_contains_only_allowlisted_lifecycle_states() {
        let outcome =
            build_status_outcome(SessionLifecycleState::Idle, None).expect("status outcome");
        assert_eq!(outcome.reason_code, "control.status.ready");
        assert_eq!(
            outcome.response_text,
            "#zen status: binding=ACTIVE session=IDLE task=NONE"
        );
        assert!(!outcome.response_text.contains("session_id"));
        assert!(!outcome.response_text.contains("prompt"));
        assert!(outcome.response_text.len() <= 512);
    }

    #[test]
    fn delivery_outcome_contains_only_allowlisted_delivery_fields() {
        let now = OffsetDateTime::now_utc();
        let latest = LatestChannelDeliveryRecord {
            delivery_attempt: DeliveryAttempt::queued(
                Uuid::new_v4(),
                EgressEventId(Uuid::new_v4()),
                now,
            ),
            delivery_purpose: ChannelDeliveryPurpose::TaskCompletionReply,
        };
        let outcome = build_delivery_outcome(Some(&latest)).expect("delivery outcome");
        assert_eq!(outcome.reason_code, "control.delivery.ready");
        assert!(outcome
            .response_text
            .starts_with("#zen delivery: purpose=task_completion_reply state=QUEUED retry=0"));
        assert!(outcome.response_text.contains("reason=none"));
        assert!(outcome.response_text.contains("updated_at="));
        assert!(!outcome.response_text.contains("provider_message_id"));
        assert!(!outcome.response_text.contains("body_text"));
        assert!(outcome.response_text.len() <= 512);
    }
}
