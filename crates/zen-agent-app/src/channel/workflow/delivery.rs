use crate::app::contracts::ChannelDeliverySourceAuthorizationPort;
use anyhow::{anyhow, Result};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    summarize_channel_delivery_tick_result, ChannelDeliveryGovernanceDisposition,
    ChannelDeliveryGovernanceReason, ChannelDeliveryPurpose, ChannelDeliverySource,
    ChannelDeliverySourceEvidence, ChannelDeliveryWorkerLeaseRecord, ChannelKind,
    ChannelPairingState, ChannelState, ChannelTaskDeliveryLink, ChannelTaskDeliveryLinkId,
    ChannelThreadBinding, ChannelThreadBindingId, ChannelThreadBindingState, ChannelTraceId,
    DeliveryAttempt, DeliveryAttemptId, EgressEvent, EgressEventId, FeishuChannelReasonCode,
    TaskId, CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY, CHANNEL_DELIVERY_WORKER_LEASE_NAME,
};
use zen_agent_ports::{
    ChannelDeliveryGovernanceStatePort, ChannelOutboundHandle, ChannelPairingStorePort,
    ChannelStorePort, ChannelTransportRegistryPort, ChannelWorkerLeaseAcquireRequest,
    ChannelWorkerLeaseTickRecordRequest, CredentialLookupRequest, CredentialPoolPort,
    FeishuSendTextRequest,
};

use crate::{
    channel::{
        snapshot::{
            ChannelDeliveryTickResult, ChannelDeliveryWorkerStatusSnapshot,
            QueuedChannelDeliverySnapshot,
        },
        workflow::governance::{
            apply_governance_outcome, evaluate_and_admit_channel_delivery,
            ChannelDeliveryGovernanceOutcome, ChannelDeliveryGovernanceRequest,
        },
    },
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

    queue_channel_assistant_response_for_binding(
        channels,
        thread,
        body_text,
        None,
        DeliveryAttemptId(Uuid::new_v4()),
    )
    .await
}

pub async fn queue_scheduled_channel_response(
    channels: &dyn ChannelStorePort,
    session_id: &str,
    workspace_id: String,
    source_reference_id: String,
    reservation_id: DeliveryAttemptId,
    body_text: String,
) -> Result<QueuedChannelDeliverySnapshot> {
    if let Some(existing) = channels.get_delivery_attempt(&reservation_id).await? {
        return Ok(QueuedChannelDeliverySnapshot {
            channel_trace_id: existing
                .channel_trace_id
                .as_ref()
                .map(|trace_id| trace_id.0.to_string()),
            egress_event_id: existing.egress_event_id.0.to_string(),
            delivery_attempt_id: existing.delivery_attempt_id.0.to_string(),
            delivery_state: existing.state.as_str().to_owned(),
        });
    }
    let queued = queue_sourced_channel_assistant_response(
        channels,
        session_id,
        workspace_id,
        source_reference_id,
        ChannelDeliveryPurpose::Scheduled,
        body_text,
        reservation_id.clone(),
    )
    .await;
    match queued {
        Ok(snapshot) => Ok(snapshot),
        Err(error) => {
            if let Some(existing) = channels.get_delivery_attempt(&reservation_id).await? {
                return Ok(QueuedChannelDeliverySnapshot {
                    channel_trace_id: existing
                        .channel_trace_id
                        .as_ref()
                        .map(|trace_id| trace_id.0.to_string()),
                    egress_event_id: existing.egress_event_id.0.to_string(),
                    delivery_attempt_id: existing.delivery_attempt_id.0.to_string(),
                    delivery_state: existing.state.as_str().to_owned(),
                });
            }
            Err(error)
        }
    }
}

pub async fn queue_delegated_channel_response(
    channels: &dyn ChannelStorePort,
    session_id: &str,
    workspace_id: String,
    source_reference_id: String,
    body_text: String,
) -> Result<QueuedChannelDeliverySnapshot> {
    queue_sourced_channel_assistant_response(
        channels,
        session_id,
        workspace_id,
        source_reference_id,
        ChannelDeliveryPurpose::Delegated,
        body_text,
        DeliveryAttemptId(Uuid::new_v4()),
    )
    .await
}

async fn queue_sourced_channel_assistant_response(
    channels: &dyn ChannelStorePort,
    session_id: &str,
    workspace_id: String,
    source_reference_id: String,
    purpose: ChannelDeliveryPurpose,
    body_text: String,
    reservation_id: DeliveryAttemptId,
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
    anyhow::ensure!(
        !workspace_id.trim().is_empty() && !source_reference_id.trim().is_empty(),
        "channel delivery source evidence is required"
    );
    let evidence = ChannelDeliverySourceEvidence {
        workspace_id,
        source_reference_id: Some(source_reference_id),
        scheduler_allowed: true,
        autonomy_allowed: true,
        delegation_allowed: true,
    };
    queue_channel_assistant_response_for_binding_with_source(
        channels,
        thread,
        body_text,
        None,
        reservation_id,
        Some((purpose, evidence)),
    )
    .await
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

    queue_channel_assistant_response_for_binding(
        channels,
        thread,
        body_text,
        None,
        DeliveryAttemptId(Uuid::new_v4()),
    )
    .await
}

pub async fn queue_channel_task_completion_delivery(
    channels: &dyn ChannelStorePort,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    queue_channel_task_completion_delivery_with_reservation(
        channels,
        DeliveryAttemptId(Uuid::new_v4()),
        task_id,
        evidence,
        assistant_text,
    )
    .await
}

pub(crate) async fn queue_channel_task_completion_delivery_with_reservation(
    channels: &dyn ChannelStorePort,
    reservation_id: DeliveryAttemptId,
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
        return Ok(Some(linked_delivery_snapshot(channels, existing).await?));
    }

    let task_id_summary = format!("task:***{}", &task_id.0.to_string()[28..]);
    let source = ChannelDeliverySource::task_completion_reply(task_id_summary);
    source.validate()?;
    let trace_id = parse_evidence_trace_id(evidence.channel_trace_id.as_deref())?;
    let thread_binding_id = ChannelThreadBindingId(Uuid::parse_str(thread_binding_id)?);
    let Some(thread) = channels
        .list_thread_bindings(None)
        .await?
        .into_iter()
        .find(|binding| binding.thread_binding_id == thread_binding_id)
    else {
        return Err(anyhow!("channel thread binding not found"));
    };
    let queued = queue_channel_assistant_response_for_binding(
        channels,
        thread,
        assistant_text,
        trace_id,
        reservation_id,
    )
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

pub async fn record_channel_stream_finalized_delivery(
    channels: &dyn ChannelStorePort,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
    adapter_payload_hash: String,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    record_channel_stream_finalized_delivery_with_provider_summary(
        channels,
        task_id,
        evidence,
        assistant_text,
        adapter_payload_hash,
        None,
    )
    .await
}

pub async fn record_channel_stream_finalized_delivery_with_provider_summary(
    channels: &dyn ChannelStorePort,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
    adapter_payload_hash: String,
    provider_message_id_summary: Option<String>,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    record_channel_stream_finalized_delivery_with_reservation(
        channels,
        DeliveryAttemptId(Uuid::new_v4()),
        task_id,
        evidence,
        assistant_text,
        adapter_payload_hash,
        provider_message_id_summary,
    )
    .await
}

pub(crate) async fn record_channel_stream_finalized_delivery_with_reservation(
    channels: &dyn ChannelStorePort,
    reservation_id: DeliveryAttemptId,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
    adapter_payload_hash: String,
    provider_message_id_summary: Option<String>,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    if assistant_text.trim().is_empty() {
        return Ok(None);
    }
    let Some(thread_binding_id) = evidence.thread_binding_id.as_deref() else {
        return Ok(None);
    };
    let purpose = CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY;
    if let Some(existing) = channels.get_task_delivery_link(&task_id, purpose).await? {
        return Ok(Some(linked_delivery_snapshot(channels, existing).await?));
    }

    let thread_binding_id = ChannelThreadBindingId(Uuid::parse_str(thread_binding_id)?);
    let Some(thread) = channels
        .list_thread_bindings(None)
        .await?
        .into_iter()
        .find(|binding| binding.thread_binding_id == thread_binding_id)
    else {
        return Err(anyhow!("channel thread binding not found"));
    };

    let task_id_summary = format!("task:***{}", &task_id.0.to_string()[28..]);
    ChannelDeliverySource::stream_finalized_reply(task_id_summary).validate()?;

    let now = OffsetDateTime::now_utc();
    let trace_id = parse_evidence_trace_id(evidence.channel_trace_id.as_deref())?;
    let mut egress_record = EgressEvent::assistant_response(
        Uuid::new_v4(),
        thread.channel_id,
        thread.thread_binding_id,
        assistant_text,
        now,
    );
    egress_record.channel_trace_id = trace_id.clone();
    let egress = channels.record_egress_event(egress_record).await?;
    let mut attempt_record =
        DeliveryAttempt::queued(reservation_id.0, egress.egress_event_id.clone(), now);
    attempt_record.channel_trace_id = trace_id;
    let attempt = channels
        .enqueue_delivery_attempt(attempt_record.sent_with_provider_summary(
            adapter_payload_hash,
            provider_message_id_summary,
            now,
        ))
        .await?;
    channels
        .record_task_delivery_link(ChannelTaskDeliveryLink {
            task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
            task_id,
            delivery_purpose: purpose.to_owned(),
            egress_event_id: egress.egress_event_id.clone(),
            delivery_attempt_id: attempt.delivery_attempt_id.clone(),
            created_at: now,
        })
        .await?;
    Ok(Some(QueuedChannelDeliverySnapshot {
        channel_trace_id: attempt
            .channel_trace_id
            .as_ref()
            .map(|trace_id| trace_id.0.to_string()),
        egress_event_id: egress.egress_event_id.0.to_string(),
        delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
        delivery_state: attempt.state.as_str().to_owned(),
    }))
}

pub async fn queue_channel_stream_fallback_delivery(
    channels: &dyn ChannelStorePort,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
    reason_code: String,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    queue_channel_stream_fallback_delivery_with_reservation(
        channels,
        DeliveryAttemptId(Uuid::new_v4()),
        task_id,
        evidence,
        assistant_text,
        reason_code,
    )
    .await
}

pub(crate) async fn queue_channel_stream_fallback_delivery_with_reservation(
    channels: &dyn ChannelStorePort,
    reservation_id: DeliveryAttemptId,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
    reason_code: String,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    if assistant_text.trim().is_empty() {
        return Ok(None);
    }
    let source = ChannelDeliverySource::stream_fallback_reply(
        format!("task:***{}", &task_id.0.to_string()[28..]),
        reason_code,
    );
    source.validate()?;
    queue_channel_task_completion_delivery_with_reservation(
        channels,
        reservation_id,
        task_id,
        evidence,
        assistant_text,
    )
    .await
}

pub(crate) async fn record_channel_stream_governance_outcome(
    channels: &dyn ChannelStorePort,
    reservation_id: DeliveryAttemptId,
    task_id: TaskId,
    evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
    assistant_text: String,
    outcome: &ChannelDeliveryGovernanceOutcome,
) -> Result<Option<QueuedChannelDeliverySnapshot>> {
    let Some(mut snapshot) = queue_channel_task_completion_delivery_with_reservation(
        channels,
        reservation_id,
        task_id,
        evidence,
        assistant_text,
    )
    .await?
    else {
        return Ok(None);
    };
    let attempt_id = DeliveryAttemptId(Uuid::parse_str(&snapshot.delivery_attempt_id)?);
    let Some(attempt) = channels.get_delivery_attempt(&attempt_id).await? else {
        return Err(anyhow!("stream governance delivery attempt missing"));
    };
    let audited = apply_governance_outcome(attempt, outcome, OffsetDateTime::now_utc());
    let audited = channels.update_delivery_attempt(audited).await?;
    snapshot.delivery_state = audited.state.as_str().to_owned();
    Ok(Some(snapshot))
}
async fn queue_channel_assistant_response_for_binding(
    channels: &dyn ChannelStorePort,
    thread: ChannelThreadBinding,
    body_text: String,
    channel_trace_id: Option<ChannelTraceId>,
    reservation_id: DeliveryAttemptId,
) -> Result<QueuedChannelDeliverySnapshot> {
    queue_channel_assistant_response_for_binding_with_source(
        channels,
        thread,
        body_text,
        channel_trace_id,
        reservation_id,
        None,
    )
    .await
}

async fn queue_channel_assistant_response_for_binding_with_source(
    channels: &dyn ChannelStorePort,
    thread: ChannelThreadBinding,
    body_text: String,
    channel_trace_id: Option<ChannelTraceId>,
    reservation_id: DeliveryAttemptId,
    source: Option<(ChannelDeliveryPurpose, ChannelDeliverySourceEvidence)>,
) -> Result<QueuedChannelDeliverySnapshot> {
    let now = OffsetDateTime::now_utc();
    let mut egress_record = EgressEvent::assistant_response(
        Uuid::new_v4(),
        thread.channel_id,
        thread.thread_binding_id,
        body_text,
        now,
    );
    egress_record.channel_trace_id = channel_trace_id.clone();
    if let Some((purpose, evidence)) = source {
        egress_record.delivery_purpose = purpose;
        egress_record.delivery_reference_id = evidence.source_reference_id.clone();
        egress_record.source_evidence = Some(evidence);
    }
    let egress = channels.record_egress_event(egress_record).await?;
    let mut attempt_record =
        DeliveryAttempt::queued(reservation_id.0, egress.egress_event_id.clone(), now);
    attempt_record.channel_trace_id = channel_trace_id;
    let attempt = channels.enqueue_delivery_attempt(attempt_record).await?;
    Ok(QueuedChannelDeliverySnapshot {
        channel_trace_id: attempt
            .channel_trace_id
            .as_ref()
            .map(|trace_id| trace_id.0.to_string()),
        egress_event_id: egress.egress_event_id.0.to_string(),
        delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
        delivery_state: attempt.state.as_str().to_owned(),
    })
}

async fn linked_delivery_snapshot(
    channels: &dyn ChannelStorePort,
    link: ChannelTaskDeliveryLink,
) -> Result<QueuedChannelDeliverySnapshot> {
    let attempt = channels
        .get_delivery_attempt(&link.delivery_attempt_id)
        .await?;
    Ok(QueuedChannelDeliverySnapshot {
        channel_trace_id: attempt
            .as_ref()
            .and_then(|attempt| attempt.channel_trace_id.as_ref())
            .map(|trace_id| trace_id.0.to_string()),
        egress_event_id: link.egress_event_id.0.to_string(),
        delivery_attempt_id: link.delivery_attempt_id.0.to_string(),
        delivery_state: "LINKED".to_owned(),
    })
}

fn parse_evidence_trace_id(value: Option<&str>) -> Result<Option<ChannelTraceId>> {
    value
        .map(|value| Uuid::parse_str(value).map(ChannelTraceId))
        .transpose()
        .map_err(Into::into)
}

fn summarize_provider_message_id(value: Option<&str>) -> Option<String> {
    value.filter(|value| !value.is_empty()).map(|value| {
        let suffix = value
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect::<String>();
        format!("provider:***{suffix}")
    })
}
struct PreparedDeliveryEgress {
    persisted: EgressEvent,
    ephemeral_body_text: String,
}

impl PreparedDeliveryEgress {
    fn ephemeral(&self) -> EgressEvent {
        let mut event = self.persisted.clone();
        event.body_text = self.ephemeral_body_text.clone();
        event
    }
}

async fn prepare_delivery_egress(
    channels: &dyn ChannelStorePort,
    pairings: &dyn ChannelPairingStorePort,
    credential_pool: Option<&dyn CredentialPoolPort>,
    channel: &zen_agent_domain::Channel,
    egress: EgressEvent,
    now: OffsetDateTime,
) -> Result<PreparedDeliveryEgress> {
    let thread = channels
        .list_thread_bindings(Some(&channel.channel_id))
        .await?
        .into_iter()
        .find(|binding| binding.thread_binding_id == egress.thread_binding_id)
        .ok_or_else(|| anyhow!("channel delivery thread binding missing"))?;

    let ephemeral_body_text = match egress.delivery_purpose {
        ChannelDeliveryPurpose::PairingChallenge => {
            anyhow::ensure!(channel.state == ChannelState::Enabled, "channel disabled");
            anyhow::ensure!(channel.pairing_policy.enabled, "channel pairing disabled");
            anyhow::ensure!(
                thread.state == ChannelThreadBindingState::ReviewNeeded,
                "pairing challenge binding is not review needed"
            );
            let challenge = referenced_pairing_challenge(pairings, &egress).await?;
            validate_pairing_delivery_scope(&egress, &challenge)?;
            anyhow::ensure!(
                challenge.state == ChannelPairingState::Pending && challenge.expires_at > now,
                "pairing challenge is not pending"
            );
            let credentials = credential_pool
                .ok_or_else(|| anyhow!("channel pairing credential pool unavailable"))?;
            let secret = credentials
                .resolve_secret(CredentialLookupRequest {
                    credential_ref: zen_agent_domain::CredentialReference::new(
                        challenge.code_derivation_key_ref.clone(),
                    )?,
                })
                .await?;
            let material = crate::channel::workflow::pairing::derive_pairing_material(
                secret.expose().as_bytes(),
                &challenge.pairing_challenge_id,
                &challenge.channel_id,
                &challenge.external_user_id,
                &challenge.external_thread_id,
            )?;
            anyhow::ensure!(
                pairing_digest_matches(&material.code_digest, &challenge.code_digest),
                "pairing derivation key no longer matches challenge"
            );
            format!(
                "Use pairing code {} to approve or reject this channel connection.",
                material.code.expose_for_verification()
            )
        }
        ChannelDeliveryPurpose::PairingResult => {
            let challenge = referenced_pairing_challenge(pairings, &egress).await?;
            validate_pairing_delivery_scope(&egress, &challenge)?;
            match challenge.state {
                ChannelPairingState::Approved => "Channel pairing approved.".to_owned(),
                ChannelPairingState::Rejected => "Channel pairing rejected.".to_owned(),
                ChannelPairingState::Expired => "Channel pairing expired.".to_owned(),
                ChannelPairingState::Locked => "Channel pairing locked.".to_owned(),
                ChannelPairingState::Pending => {
                    return Err(anyhow!("pairing result challenge is not terminal"));
                }
            }
        }
        _ => {
            anyhow::ensure!(
                thread.state == ChannelThreadBindingState::Active,
                "channel delivery binding is not active"
            );
            egress.body_text.clone()
        }
    };

    Ok(PreparedDeliveryEgress {
        persisted: egress,
        ephemeral_body_text,
    })
}

async fn referenced_pairing_challenge(
    pairings: &dyn ChannelPairingStorePort,
    egress: &EgressEvent,
) -> Result<zen_agent_domain::ChannelPairingChallenge> {
    let reference = egress
        .delivery_reference_id
        .as_deref()
        .ok_or_else(|| anyhow!("pairing delivery reference missing"))?;
    pairings
        .list_pairing_challenges(Some(&egress.channel_id), 100)
        .await?
        .into_iter()
        .find(|challenge| challenge.pairing_challenge_id.0.to_string() == reference)
        .ok_or_else(|| anyhow!("pairing delivery challenge missing"))
}

fn validate_pairing_delivery_scope(
    egress: &EgressEvent,
    challenge: &zen_agent_domain::ChannelPairingChallenge,
) -> Result<()> {
    anyhow::ensure!(
        challenge.channel_id == egress.channel_id,
        "pairing channel mismatch"
    );
    anyhow::ensure!(
        challenge.thread_binding_id.as_ref() == Some(&egress.thread_binding_id),
        "pairing thread mismatch"
    );
    anyhow::ensure!(
        egress.channel_trace_id.as_ref() == Some(&challenge.channel_trace_id),
        "pairing trace mismatch"
    );
    Ok(())
}

fn pairing_digest_matches(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.as_bytes()
        .iter()
        .zip(right.as_bytes())
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        })
        == 0
}

async fn govern_before_adapter(
    channels: &dyn ChannelStorePort,
    governance: &dyn ChannelDeliveryGovernanceStatePort,
    pairings: &dyn ChannelPairingStorePort,
    source_authorization: &dyn ChannelDeliverySourceAuthorizationPort,
    channel: &zen_agent_domain::Channel,
    egress: &EgressEvent,
    attempt: DeliveryAttempt,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<Option<DeliveryAttempt>> {
    let Some(thread) = channels
        .list_thread_bindings(Some(&channel.channel_id))
        .await?
        .into_iter()
        .find(|binding| binding.thread_binding_id == egress.thread_binding_id)
    else {
        channels
            .update_delivery_attempt(
                attempt.governance_rejected(ChannelDeliveryGovernanceReason::BindingNotActive, now),
            )
            .await?;
        result.failed += 1;
        return Ok(None);
    };
    let outcome = evaluate_and_admit_channel_delivery(
        channels,
        pairings,
        governance,
        source_authorization,
        ChannelDeliveryGovernanceRequest {
            channel,
            thread: &thread,
            egress,
            delivery_attempt_id: attempt.delivery_attempt_id.clone(),
            body_bytes: u64::try_from(egress.body_text.len())?,
            now,
        },
    )
    .await;
    let audited = apply_governance_outcome(attempt, &outcome, now);
    if outcome.disposition == ChannelDeliveryGovernanceDisposition::Allow {
        return Ok(Some(
            channels
                .update_delivery_attempt(audited.in_progress(now))
                .await?,
        ));
    }
    channels.update_delivery_attempt(audited).await?;
    match outcome.disposition {
        ChannelDeliveryGovernanceDisposition::Paused
        | ChannelDeliveryGovernanceDisposition::Retry => result.retry_scheduled += 1,
        ChannelDeliveryGovernanceDisposition::DeadLetter => result.failed += 1,
        ChannelDeliveryGovernanceDisposition::Allow => unreachable!(),
    }
    Ok(None)
}

pub async fn tick_channel_delivery(
    channels: &dyn ChannelStorePort,
    governance: &dyn ChannelDeliveryGovernanceStatePort,
    pairings: &dyn ChannelPairingStorePort,
    source_authorization: &dyn ChannelDeliverySourceAuthorizationPort,
    credential_pool: Option<&dyn CredentialPoolPort>,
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
        let Some(egress) = channels.get_egress_event(&attempt.egress_event_id).await? else {
            channels
                .update_delivery_attempt(attempt.governance_deferred(
                    ChannelDeliveryGovernanceDisposition::Paused,
                    ChannelDeliveryGovernanceReason::DependencyUnavailable,
                    now + Duration::seconds(60),
                    now,
                ))
                .await?;
            result.retry_scheduled += 1;
            continue;
        };
        let Some(channel) = channels.get_channel(&egress.channel_id).await? else {
            channels
                .update_delivery_attempt(
                    attempt
                        .governance_rejected(ChannelDeliveryGovernanceReason::ChannelMissing, now),
                )
                .await?;
            result.failed += 1;
            continue;
        };
        let Some(in_progress) = govern_before_adapter(
            channels,
            governance,
            pairings,
            source_authorization,
            &channel,
            &egress,
            attempt,
            now,
            &mut result,
        )
        .await?
        else {
            continue;
        };

        let prepared = match prepare_delivery_egress(
            channels,
            pairings,
            credential_pool,
            &channel,
            egress,
            now,
        )
        .await
        {
            Ok(prepared) => prepared,
            Err(_) => {
                apply_delivery_failure(
                    channels,
                    in_progress,
                    "channel.delivery.preparation_failed".to_owned(),
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }
        };
        let ephemeral = prepared.ephemeral();
        let adapter = registry.resolve_adapter(&channel.adapter_id).await?;
        match adapter.render_outbound(&ephemeral).await {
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

pub async fn tick_channel_delivery_under_worker_lease(
    channels: &dyn ChannelStorePort,
    governance: &dyn ChannelDeliveryGovernanceStatePort,
    pairings: &dyn ChannelPairingStorePort,
    source_authorization: &dyn ChannelDeliverySourceAuthorizationPort,
    credential_pool: Option<&dyn CredentialPoolPort>,
    registry: &dyn ChannelTransportRegistryPort,
    holder_id: String,
    ttl: Duration,
    limit: usize,
    adapter_ids: Vec<String>,
) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
    let now = OffsetDateTime::now_utc();
    let lease = channels
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: holder_id.clone(),
            now,
            ttl,
        })
        .await?;
    if !lease.acquired {
        return channel_delivery_worker_status_from_record(
            true,
            false,
            &holder_id,
            lease.record,
            lease.contention_state,
            lease.backoff_reason,
        );
    }

    let started_at = OffsetDateTime::now_utc();
    let tick_future = async {
        let mut aggregate = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };
        if adapter_ids.is_empty() {
            aggregate = tick_channel_delivery(
                channels,
                governance,
                pairings,
                source_authorization,
                credential_pool,
                registry,
                limit,
            )
            .await?;
        } else {
            for adapter_id in adapter_ids {
                let is_feishu_adapter =
                    adapter_id == "feishu.default" || adapter_id.starts_with("feishu.");
                let result = if is_feishu_adapter {
                    tick_feishu_delivery(
                        channels,
                        governance,
                        pairings,
                        source_authorization,
                        credential_pool,
                        registry,
                        &adapter_id,
                        limit,
                    )
                    .await?
                } else {
                    tick_channel_transport_delivery(
                        channels,
                        governance,
                        pairings,
                        source_authorization,
                        credential_pool,
                        registry,
                        &adapter_id,
                        limit,
                    )
                    .await?
                };
                aggregate.processed_attempts += result.processed_attempts;
                aggregate.sent += result.sent;
                aggregate.retry_scheduled += result.retry_scheduled;
                aggregate.degraded += result.degraded;
                aggregate.failed += result.failed;
            }
        }
        Ok::<ChannelDeliveryTickResult, anyhow::Error>(aggregate)
    };
    tokio::pin!(tick_future);
    let heartbeat_interval = worker_lease_heartbeat_interval(ttl)?;
    let aggregate = loop {
        tokio::select! {
            result = &mut tick_future => break result?,
            _ = tokio::time::sleep(heartbeat_interval) => {
                let renewed = channels
                    .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
                        lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
                        holder_id: holder_id.clone(),
                        now: OffsetDateTime::now_utc(),
                        ttl,
                    })
                    .await?;
                if !renewed.acquired {
                    return Err(anyhow!(
                        "channel delivery worker lease lost during tick: {}",
                        renewed.contention_state
                    ));
                }
            }
        }
    };
    let finished_at = OffsetDateTime::now_utc();
    let summary = summarize_channel_delivery_tick_result(
        aggregate.processed_attempts,
        aggregate.sent,
        aggregate.retry_scheduled,
        aggregate.degraded,
        aggregate.failed,
    )?;
    let record = channels
        .record_channel_delivery_worker_tick(ChannelWorkerLeaseTickRecordRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: holder_id.clone(),
            started_at,
            finished_at,
            result_summary: summary,
        })
        .await?;
    let Some(record) = record else {
        return Err(anyhow!(
            "channel delivery worker lease tick record missing after lease acquisition"
        ));
    };

    channel_delivery_worker_status_from_record(
        true,
        true,
        &holder_id,
        Some(record),
        normalize_worker_contention_state(lease.contention_state, lease.record.as_ref()),
        None,
    )
}

fn worker_lease_heartbeat_interval(ttl: Duration) -> Result<std::time::Duration> {
    let ttl_ms = ttl.whole_milliseconds();
    anyhow::ensure!(
        ttl_ms >= 1000,
        "channel delivery worker lease ttl must be at least 1000ms"
    );
    let heartbeat_ms = (ttl_ms / 3).clamp(250, 5_000) as u64;
    Ok(std::time::Duration::from_millis(heartbeat_ms))
}

pub async fn tick_channel_transport_delivery(
    channels: &dyn ChannelStorePort,
    governance: &dyn ChannelDeliveryGovernanceStatePort,
    pairings: &dyn ChannelPairingStorePort,
    source_authorization: &dyn ChannelDeliverySourceAuthorizationPort,
    credential_pool: Option<&dyn CredentialPoolPort>,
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
        let Some(in_progress) = govern_before_adapter(
            channels,
            governance,
            pairings,
            source_authorization,
            &channel,
            &egress,
            attempt,
            now,
            &mut result,
        )
        .await?
        else {
            continue;
        };
        let prepared = match prepare_delivery_egress(
            channels,
            pairings,
            credential_pool,
            &channel,
            egress,
            now,
        )
        .await
        {
            Ok(prepared) => prepared,
            Err(_) => {
                apply_delivery_failure(
                    channels,
                    in_progress,
                    "channel.delivery.preparation_failed".to_owned(),
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }
        };
        let ephemeral = prepared.ephemeral();
        let adapter = registry.resolve_adapter(&channel.adapter_id).await?;
        let outbound = match adapter.render_outbound(&ephemeral).await {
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
                        let payload_hash = compute_payload_hash(&outbound.payload_json);
                        let provider_summary =
                            summarize_provider_message_id(outcome.provider_message_id.as_deref());
                        let _ = channels
                            .update_delivery_attempt(in_progress.sent_with_provider_summary(
                                payload_hash,
                                provider_summary,
                                now,
                            ))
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
    governance: &dyn ChannelDeliveryGovernanceStatePort,
    pairings: &dyn ChannelPairingStorePort,
    source_authorization: &dyn ChannelDeliverySourceAuthorizationPort,
    credential_pool: Option<&dyn CredentialPoolPort>,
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
        let Some(in_progress) = govern_before_adapter(
            channels,
            governance,
            pairings,
            source_authorization,
            &channel,
            &egress,
            attempt,
            now,
            &mut result,
        )
        .await?
        else {
            continue;
        };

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

        let prepared = match prepare_delivery_egress(
            channels,
            pairings,
            credential_pool,
            &channel,
            egress,
            now,
        )
        .await
        {
            Ok(prepared) => prepared,
            Err(_) => {
                apply_delivery_failure(
                    channels,
                    in_progress,
                    "channel.delivery.preparation_failed".to_owned(),
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }
        };
        let Some(thread) = channels
            .list_thread_bindings(Some(&channel.channel_id))
            .await?
            .into_iter()
            .find(|binding| binding.thread_binding_id == prepared.persisted.thread_binding_id)
        else {
            apply_delivery_failure(
                channels,
                in_progress,
                "channel.delivery.preparation_failed".to_owned(),
                now,
                &mut result,
            )
            .await?;
            continue;
        };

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
        let receive_id = if config.app_id.is_some() {
            let (route_adapter, chat_id, _user_id): (String, String, zen_agent_domain::UserId) =
                serde_json::from_str(&thread.external_thread_id)
                    .map_err(|_| anyhow::anyhow!("team.channel.invalid_route"))?;
            anyhow::ensure!(route_adapter == adapter_id, "team.channel.invalid_route");
            chat_id
        } else {
            thread.external_thread_id
        };
        let send = transport
            .send_text(FeishuSendTextRequest {
                adapter_id: adapter_id.to_owned(),
                config,
                receive_id_type: "chat_id".to_owned(),
                receive_id,
                text: prepared.ephemeral_body_text,
                timeout_ms: 1_000,
            })
            .await?;
        if send.reason_code == FeishuChannelReasonCode::DeliveryReady {
            let _ = channels
                .update_delivery_attempt(in_progress.sent_with_provider_summary(
                    send.adapter_payload_hash,
                    send.provider_message_id_summary,
                    now,
                ))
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

pub(crate) fn channel_delivery_worker_status_from_record(
    enabled: bool,
    lease_acquired: bool,
    holder_id: &str,
    record: Option<ChannelDeliveryWorkerLeaseRecord>,
    contention_state: String,
    backoff_reason: Option<String>,
) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
    let held_by_current_process = record
        .as_ref()
        .is_some_and(|record| record.holder_id == holder_id);
    let holder_summary = record
        .as_ref()
        .map(ChannelDeliveryWorkerLeaseRecord::holder_summary)
        .transpose()?;
    let heartbeat_at = record
        .as_ref()
        .map(|record| record.heartbeat_at.to_string());
    let expires_at = record.as_ref().map(|record| record.expires_at.to_string());
    let last_tick_started_at = record
        .as_ref()
        .and_then(|record| record.last_tick_started_at.map(|value| value.to_string()));
    let last_tick_finished_at = record
        .as_ref()
        .and_then(|record| record.last_tick_finished_at.map(|value| value.to_string()));
    let last_tick_result_summary = record
        .as_ref()
        .and_then(|record| record.last_tick_result_summary.clone());

    Ok(ChannelDeliveryWorkerStatusSnapshot {
        enabled,
        lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
        lease_acquired,
        holder_summary,
        held_by_current_process,
        heartbeat_at,
        expires_at,
        last_tick_started_at,
        last_tick_finished_at,
        last_tick_result_summary,
        contention_state,
        backoff_reason,
    })
}

fn normalize_worker_contention_state(
    contention_state: String,
    record: Option<&ChannelDeliveryWorkerLeaseRecord>,
) -> String {
    if contention_state == "held_by_current_process"
        && record.is_some_and(|record| {
            record.last_tick_started_at.is_none()
                && record.last_tick_finished_at.is_none()
                && record.acquired_at == record.heartbeat_at
        })
    {
        return "created".to_owned();
    }
    contention_state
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
