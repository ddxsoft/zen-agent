use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelIdentityBinding, ChannelIdentityBindingState, ChannelIngressDiagnostic,
    ChannelIngressDiagnosticId, ChannelState, ChannelThreadBinding, ChannelThreadBindingState,
    IngressEvent, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{
    ChannelPairingStorePort, ChannelStorePort, ChannelTraceStorePort, CredentialPoolPort,
};

use crate::{
    app::{
        contracts::{ChannelControlSessionPort, ChannelSessionResolver, ChannelTaskReader},
        core_types::{ChannelPromptEvidenceInput, GatewayIngressContext},
    },
    channel::workflow::{
        pairing as pairing_workflow,
        trace::{self as trace_workflow, ChannelTraceContext},
    },
    channel::{
        api::{ChannelIngressRequest, ChannelIngressResult},
        workflow::control as control_workflow,
    },
    shared::{hashes::compute_channel_payload_hash, time::parse_optional_rfc3339},
};

#[derive(Debug, Clone)]
pub(crate) struct ChannelIngressPromptSubmit {
    pub session: SessionRecord,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
    pub gateway_ingress: GatewayIngressContext,
    pub channel_evidence: ChannelPromptEvidenceInput,
    pub trigger_adapter_id: String,
    pub trigger_external_thread_id: String,
    pub trigger_external_message_id: String,
    pub binding_decision_id: Option<String>,
    pub ingress_diagnostic_id: String,
}

#[derive(Debug, Clone)]
pub(crate) enum ChannelIngressWorkflowStep {
    Complete(ChannelIngressResult),
    SubmitPrompt(ChannelIngressPromptSubmit),
}

pub(crate) fn actor_thread_route(
    adapter_id: &str,
    external_thread_id: &str,
    actor: &zen_agent_domain::ActorContext,
) -> anyhow::Result<String> {
    Ok(serde_json::to_string(&(
        adapter_id,
        external_thread_id,
        actor.user_id().0.to_string(),
    ))?)
}

pub async fn submit_channel_ingress(
    channels: &dyn ChannelStorePort,
    pairings: &dyn ChannelPairingStorePort,
    traces: &dyn ChannelTraceStorePort,
    credentials: Option<&dyn CredentialPoolPort>,
    sessions: &dyn ChannelSessionResolver,
    tasks: &dyn ChannelTaskReader,
    control_sessions: &dyn ChannelControlSessionPort,
    request: ChannelIngressRequest,
    actor: Option<&zen_agent_domain::ActorContext>,
) -> Result<ChannelIngressWorkflowStep> {
    let Some(channel) = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
    else {
        return Err(anyhow!("channel not found: {}", request.adapter_id));
    };
    if channel.state != ChannelState::Enabled {
        return Err(anyhow!("channel disabled: {}", request.adapter_id));
    }

    let now = OffsetDateTime::now_utc();
    let cursor = request.cursor.clone().unwrap_or_default();
    let received_at = parse_optional_rfc3339(request.received_at.as_deref()).unwrap_or(now);
    let payload_hash = compute_channel_payload_hash(
        &request.adapter_id,
        &request.external_message_id,
        &request.external_thread_id,
        &request.external_user_id,
        &request.text,
        &request.attachments_json,
    );
    let attachment_skipped_reason = detect_attachment_skipped_reason(&request.attachments_json);

    let previous_event = channels
        .get_ingress_event_by_external_message_id(&channel.channel_id, &request.external_message_id)
        .await?;
    let previous_diagnostic = channels
        .get_latest_ingress_diagnostic(&channel.channel_id, &request.external_message_id)
        .await?;
    // Provider IDs are unique within an adapter. Reuse with different immutable
    // content or source scope is a conflict, never authority to read a receipt.
    if let Some(event) = previous_event.as_ref() {
        anyhow::ensure!(
            event.external_thread_id == request.external_thread_id
                && event.external_user_id == request.external_user_id
                && event.text == request.text
                && event.attachments_json == request.attachments_json,
            "channel.ingress.scope_or_payload_conflict"
        );
        anyhow::ensure!(
            previous_diagnostic.is_some(),
            "channel.ingress.recovery_required"
        );
    }
    if let Some(previous) = previous_diagnostic.as_ref() {
        anyhow::ensure!(
            previous.external_thread_id == request.external_thread_id
                && previous.external_user_id == request.external_user_id
                && previous.payload_hash == payload_hash,
            "channel.ingress.scope_or_payload_conflict"
        );
    }

    let trace = trace_workflow::create_or_recover_channel_trace(
        traces,
        channel.channel_id.clone(),
        &request.external_message_id,
        now,
    )
    .await;

    let (identity_binding, thread_binding) = if let Some(actor) = actor {
        let route = actor_thread_route(&request.adapter_id, &request.external_thread_id, actor)?;
        let thread = match channels
            .get_thread_binding(&channel.channel_id, &route)
            .await?
        {
            Some(thread) => {
                sessions
                    .get_channel_session_for_actor(actor, &thread.session_id)
                    .await?
                    .ok_or_else(|| anyhow!("team.channel.session_not_found"))?;
                thread
            }
            None => {
                let session = sessions.create_channel_session_for_actor(actor).await?;
                channels
                    .upsert_thread_binding(ChannelThreadBinding::new(
                        Uuid::new_v4(),
                        channel.channel_id.clone(),
                        route,
                        session.session_id,
                        session.workspace_id,
                        now,
                    ))
                    .await?
            }
        };
        let mut identity = ChannelIdentityBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            request.external_user_id.clone(),
            thread.workspace_id.clone(),
            now,
        );
        identity.state = ChannelIdentityBindingState::Active;
        (Some(identity), Some(thread))
    } else {
        (
            channels
                .get_identity_binding(&channel.channel_id, &request.external_user_id)
                .await?,
            channels
                .get_thread_binding(&channel.channel_id, &request.external_thread_id)
                .await?,
        )
    };

    if let Some(previous) = previous_diagnostic {
        let (session_id, task_id, task_state) = if previous.command_kind.is_some() {
            anyhow::ensure!(actor.is_none(), "team.channel.legacy_controls_disabled");
            (String::new(), String::new(), String::new())
        } else if previous.binding_decision_id.is_some() && previous_event.is_none() {
            // A review/rejection is itself a durable decision, not task execution.
            (String::new(), String::new(), String::new())
        } else {
            anyhow::ensure!(
                identity_binding.as_ref().map(|b| &b.state)
                    == Some(&ChannelIdentityBindingState::Active)
                    && thread_binding.as_ref().map(|b| &b.state)
                        == Some(&ChannelThreadBindingState::Active),
                "channel.ingress.binding_inactive"
            );
            let thread = thread_binding
                .as_ref()
                .ok_or_else(|| anyhow!("channel.ingress.recovery_required"))?;
            let session = if let Some(actor) = actor {
                sessions
                    .get_channel_session_for_actor(actor, &thread.session_id)
                    .await?
            } else {
                sessions.get_channel_session(&thread.session_id).await?
            }
            .ok_or_else(|| anyhow!("channel.ingress.recovery_required"))?;
            anyhow::ensure!(
                actor.is_some()
                    || session.owner_id == zen_agent_domain::UserId::local_single_user(),
                "team.channel.session_denied"
            );
            anyhow::ensure!(
                session.workspace_id == thread.workspace_id
                    && identity_binding.as_ref().map(|b| b.workspace_id.as_str())
                        == Some(session.workspace_id.as_str()),
                "channel.ingress.scope_changed"
            );
            let event = previous_event
                .as_ref()
                .ok_or_else(|| anyhow!("channel.ingress.recovery_required"))?;
            let task_id = channels
                .channel_task_id_for_ingress(&event.ingress_event_id, &thread.session_id)
                .await?
                .ok_or_else(|| anyhow!("channel.ingress.recovery_required"))?;
            let task = tasks
                .get_channel_task(&task_id)
                .await?
                .ok_or_else(|| anyhow!("channel.ingress.recovery_required"))?;
            anyhow::ensure!(
                task.session_id == thread.session_id && task.workspace_id == session.workspace_id,
                "channel.ingress.scope_changed"
            );
            (
                session.session_id.0.to_string(),
                task.task_id.0.to_string(),
                task.lifecycle_state.as_str().to_owned(),
            )
        };
        let mut duplicate_diagnostic = ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(Uuid::new_v4()),
            channel.channel_id.clone(),
            request.external_message_id.clone(),
            request.external_thread_id.clone(),
            request.external_user_id.clone(),
            cursor,
            payload_hash,
            received_at,
            now,
        )
        .with_duplicate_reason("external_message_id already recorded");
        duplicate_diagnostic.binding_decision_id = previous.binding_decision_id.clone();
        if let (Some(kind), Some(outcome)) = (
            previous.command_kind.as_deref(),
            previous.command_outcome.as_deref(),
        ) {
            duplicate_diagnostic = duplicate_diagnostic.with_command_outcome(kind, outcome);
        }
        let diagnostic = channels
            .record_ingress_diagnostic(attach_trace_to_diagnostic(duplicate_diagnostic, &trace))
            .await?;
        return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
            channel_trace_id: trace_id_string(&trace),
            session_id,
            task_id,
            task_lifecycle_state: task_state,
            created_session: false,
            duplicate_ingress: true,
            binding_state: derive_binding_state(identity_binding.as_ref(), thread_binding.as_ref()),
            binding_decision_id: None,
            ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
            duplicate_reason: Some("external_message_id already recorded".to_owned()),
            command_kind: previous.command_kind,
            command_outcome: previous.command_outcome,
            response_queue_failed: previous.degraded_marker.as_deref()
                == Some("control.response_queue_failed"),
        }));
    }

    if let Some(intent) = zen_agent_domain::parse_channel_control_intent(&request.text) {
        anyhow::ensure!(actor.is_none(), "team.channel.legacy_controls_disabled");
        let control = control_workflow::execute_channel_control(
            channels,
            pairings,
            credentials,
            sessions,
            tasks,
            control_sessions,
            &channel,
            identity_binding.as_ref(),
            thread_binding.as_ref(),
            trace.channel_trace_id.clone(),
            &request.adapter_id,
            &request.external_user_id,
            &request.external_thread_id,
            intent,
        )
        .await?;
        let mut diagnostic = ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(Uuid::new_v4()),
            channel.channel_id.clone(),
            request.external_message_id.clone(),
            request.external_thread_id.clone(),
            request.external_user_id.clone(),
            cursor,
            payload_hash,
            received_at,
            now,
        )
        .with_command_outcome(&control.command_kind, &control.reason_code);
        diagnostic = attach_trace_to_diagnostic(diagnostic, &trace);
        if control.response_queue_failed && diagnostic.degraded_marker.is_none() {
            diagnostic.degraded_marker = Some("control.response_queue_failed".to_owned());
        }
        let diagnostic = channels.record_ingress_diagnostic(diagnostic).await?;
        return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
            channel_trace_id: control.channel_trace_id,
            session_id: String::new(),
            task_id: String::new(),
            task_lifecycle_state: String::new(),
            created_session: false,
            duplicate_ingress: false,
            binding_state: derive_binding_state(identity_binding.as_ref(), thread_binding.as_ref()),
            binding_decision_id: None,
            ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
            duplicate_reason: None,
            command_kind: Some(control.command_kind),
            command_outcome: Some(control.reason_code),
            response_queue_failed: control.response_queue_failed,
        }));
    }

    let mut binding_decision_id = None;

    if matches!(
        identity_binding.as_ref().map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Rejected)
    ) || matches!(
        thread_binding.as_ref().map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Rejected)
    ) {
        let decision = attach_trace_to_decision(
            ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_trace_id: None,
                channel_id: channel.channel_id.clone(),
                external_user_id: request.external_user_id.clone(),
                external_thread_id: request.external_thread_id.clone(),
                identity_binding_id: identity_binding
                    .as_ref()
                    .map(|binding| binding.identity_binding_id.clone()),
                thread_binding_id: thread_binding
                    .as_ref()
                    .map(|binding| binding.thread_binding_id.clone()),
                decision_kind: ChannelBindingDecisionKind::Rejected,
                reason: "binding previously rejected".to_owned(),
                operator_id: "system".to_owned(),
                created_at: now,
            },
            &trace,
        );
        channels.record_binding_decision(decision.clone()).await?;
        binding_decision_id = Some(decision.binding_decision_id.0.to_string());
        let diagnostic = channels
            .record_ingress_diagnostic(attach_trace_to_diagnostic(
                ChannelIngressDiagnostic::new(
                    ChannelIngressDiagnosticId(Uuid::new_v4()),
                    channel.channel_id.clone(),
                    request.external_message_id,
                    request.external_thread_id,
                    request.external_user_id,
                    cursor,
                    payload_hash,
                    received_at,
                    now,
                )
                .with_binding_decision_id(decision.binding_decision_id),
                &trace,
            ))
            .await?;
        return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
            channel_trace_id: trace_id_string(&trace),
            session_id: String::new(),
            task_id: String::new(),
            task_lifecycle_state: String::new(),
            created_session: false,
            duplicate_ingress: false,
            binding_state: "REJECTED".to_owned(),
            binding_decision_id,
            ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
            duplicate_reason: None,
            command_kind: None,
            command_outcome: None,
            response_queue_failed: false,
        }));
    }

    let identity_binding = if let Some(binding) = identity_binding {
        binding
    } else {
        let mut binding = ChannelIdentityBinding::new(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            request.external_user_id.clone(),
            "default",
            now,
        );
        binding.state = ChannelIdentityBindingState::ReviewNeeded;
        channels.upsert_identity_binding(binding).await?
    };

    let active_identity = identity_binding.state == ChannelIdentityBindingState::Active;
    let active_thread = matches!(
        thread_binding.as_ref().map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Active)
    );
    if !(active_identity && active_thread) {
        let decision = attach_trace_to_decision(
            ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_trace_id: None,
                channel_id: channel.channel_id.clone(),
                external_user_id: request.external_user_id.clone(),
                external_thread_id: request.external_thread_id.clone(),
                identity_binding_id: Some(identity_binding.identity_binding_id.clone()),
                thread_binding_id: thread_binding
                    .as_ref()
                    .map(|binding| binding.thread_binding_id.clone()),
                decision_kind: ChannelBindingDecisionKind::Observed,
                reason: "binding review required before runtime task creation".to_owned(),
                operator_id: "system".to_owned(),
                created_at: now,
            },
            &trace,
        );
        channels.record_binding_decision(decision.clone()).await?;
        let pairing_degraded_marker = if channel.pairing_policy.enabled {
            match pairing_workflow::issue_or_reuse_pairing_challenge(
                channels,
                pairings,
                credentials,
                sessions,
                &channel,
                &identity_binding,
                thread_binding.as_ref(),
                &trace,
                &request.external_thread_id,
                now,
            )
            .await
            {
                Ok(result) => {
                    let _ = (result.disposition, result.snapshot);
                    None
                }
                Err(_) => Some("channel_pairing_issue_failed".to_owned()),
            }
        } else {
            None
        };
        let mut diagnostic = ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(Uuid::new_v4()),
            channel.channel_id.clone(),
            request.external_message_id,
            request.external_thread_id,
            request.external_user_id,
            cursor,
            payload_hash,
            received_at,
            now,
        )
        .with_binding_decision_id(decision.binding_decision_id.clone());
        if let Some(reason) = attachment_skipped_reason {
            diagnostic = diagnostic.with_attachment_skipped_reason(reason);
        }
        diagnostic = attach_trace_to_diagnostic(diagnostic, &trace);
        if pairing_degraded_marker.is_some() {
            diagnostic.degraded_marker = pairing_degraded_marker;
        }
        let diagnostic = channels.record_ingress_diagnostic(diagnostic).await?;
        return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
            channel_trace_id: trace_id_string(&trace),
            session_id: String::new(),
            task_id: String::new(),
            task_lifecycle_state: String::new(),
            created_session: false,
            duplicate_ingress: false,
            binding_state: "REVIEW_NEEDED".to_owned(),
            binding_decision_id: Some(decision.binding_decision_id.0.to_string()),
            ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
            duplicate_reason: None,
            command_kind: None,
            command_outcome: None,
            response_queue_failed: false,
        }));
    }

    let Some(thread) = thread_binding else {
        return Err(anyhow!("active channel thread binding missing"));
    };
    let resolved_session = if let Some(actor) = actor {
        sessions
            .get_channel_session_for_actor(actor, &thread.session_id)
            .await?
    } else {
        sessions.get_channel_session(&thread.session_id).await?
    };
    let Some(session) = resolved_session else {
        return Err(anyhow!("channel thread binding session not found"));
    };

    if session.lifecycle_state == SessionLifecycleState::Interrupted {
        return Err(anyhow!("session interrupted"));
    }

    let adapter_id = request.adapter_id.clone();
    let external_message_id = request.external_message_id.clone();
    let external_thread_id = request.external_thread_id.clone();
    let external_user_id = request.external_user_id.clone();
    let prompt_text = request.text.clone();
    let attachments_json = request.attachments_json.clone();
    let skill_names = request.skill_names.clone();

    let mut event = IngressEvent::received_text(
        Uuid::new_v4(),
        channel.channel_id.clone(),
        external_message_id.clone(),
        external_thread_id.clone(),
        external_user_id.clone(),
        prompt_text.clone(),
        now,
    );
    event.attachments_json = attachments_json;
    event.channel_trace_id = trace.channel_trace_id.clone();
    let proposed_id = event.ingress_event_id.clone();
    let recorded_ingress_event = channels.record_ingress_event(event).await?;
    // The unique stored ingress ID is the cross-request claim. Only its creator
    // may execute; a concurrent loser must retry/recover the canonical receipt.
    anyhow::ensure!(
        recorded_ingress_event.ingress_event_id == proposed_id,
        "channel.ingress.recovery_required"
    );

    let mut diagnostic = ChannelIngressDiagnostic::new(
        ChannelIngressDiagnosticId(Uuid::new_v4()),
        channel.channel_id.clone(),
        external_message_id.clone(),
        external_thread_id.clone(),
        external_user_id.clone(),
        cursor,
        payload_hash,
        received_at,
        now,
    );
    if let Some(reason) = attachment_skipped_reason.as_ref() {
        diagnostic = diagnostic.with_attachment_skipped_reason(reason.clone());
    }
    diagnostic = attach_trace_to_diagnostic(diagnostic, &trace);
    let diagnostic = channels.record_ingress_diagnostic(diagnostic).await?;
    let ingress_diagnostic_id = diagnostic.ingress_diagnostic_id.0.to_string();
    Ok(ChannelIngressWorkflowStep::SubmitPrompt(
        ChannelIngressPromptSubmit {
            session,
            prompt_text,
            skill_names,
            gateway_ingress: GatewayIngressContext {
                gateway_name: adapter_id.clone(),
                external_thread_id: external_thread_id.clone(),
                binding_state: "ACTIVE".to_owned(),
            },
            channel_evidence: ChannelPromptEvidenceInput {
                channel_trace_id: trace_id_string(&trace),
                adapter_id: adapter_id.clone(),
                channel_kind: channel.kind.as_str().to_owned(),
                risk_class: channel.risk_class.as_str().to_owned(),
                external_message_id: external_message_id.clone(),
                external_thread_id: external_thread_id.clone(),
                external_user_id,
                identity_binding_id: actor
                    .is_none()
                    .then(|| identity_binding.identity_binding_id.0.to_string()),
                thread_binding_id: Some(thread.thread_binding_id.0.to_string()),
                binding_state: "ACTIVE".to_owned(),
                attachment_skipped_reason,
                ingress_diagnostic_id: Some(ingress_diagnostic_id.clone()),
                source_ingress_event_id: Some(
                    recorded_ingress_event.ingress_event_id.0.to_string(),
                ),
            },
            trigger_adapter_id: adapter_id,
            trigger_external_thread_id: external_thread_id,
            trigger_external_message_id: external_message_id,
            binding_decision_id,
            ingress_diagnostic_id,
        },
    ))
}

fn attach_trace_to_diagnostic(
    mut diagnostic: ChannelIngressDiagnostic,
    trace: &ChannelTraceContext,
) -> ChannelIngressDiagnostic {
    diagnostic.channel_trace_id = trace.channel_trace_id.clone();
    diagnostic.degraded_marker = trace.degraded_marker.clone();
    diagnostic
}

fn attach_trace_to_decision(
    mut decision: ChannelBindingDecision,
    trace: &ChannelTraceContext,
) -> ChannelBindingDecision {
    decision.channel_trace_id = trace.channel_trace_id.clone();
    decision
}

fn trace_id_string(trace: &ChannelTraceContext) -> Option<String> {
    trace
        .channel_trace_id
        .as_ref()
        .map(|trace_id| trace_id.0.to_string())
}

fn derive_binding_state(
    identity_binding: Option<&ChannelIdentityBinding>,
    thread_binding: Option<&ChannelThreadBinding>,
) -> String {
    if matches!(
        thread_binding.map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Rejected)
    ) || matches!(
        identity_binding.map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Rejected)
    ) {
        return "REJECTED".to_owned();
    }
    if matches!(
        thread_binding.map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Active)
    ) && matches!(
        identity_binding.map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Active)
    ) {
        return "ACTIVE".to_owned();
    }
    if identity_binding.is_some() || thread_binding.is_some() {
        return "REVIEW_NEEDED".to_owned();
    }
    "UNBOUND".to_owned()
}

fn detect_attachment_skipped_reason(attachments_json: &str) -> Option<String> {
    let attachments = serde_json::from_str::<serde_json::Value>(attachments_json).ok()?;
    let array = attachments.as_array()?;
    for attachment in array {
        let content_type = attachment
            .get("content_type")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if matches!(
            content_type,
            "application/octet-stream" | "image/png" | "image/jpeg"
        ) {
            return Some(format!("unsupported attachment: {content_type}"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_domain::{ChannelId, ChannelTraceId};

    #[test]
    fn ingress_trace_failure_marker_is_attached_without_inventing_an_id() {
        let now = OffsetDateTime::now_utc();
        let diagnostic = ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(Uuid::new_v4()),
            ChannelId(Uuid::new_v4()),
            "message-1",
            "thread-1",
            "user-1",
            "cursor-1",
            "hash-1",
            now,
            now,
        );
        let degraded = ChannelTraceContext {
            channel_trace_id: None,
            degraded_marker: Some("channel_trace_record_failed".to_owned()),
        };

        let attached = attach_trace_to_diagnostic(diagnostic, &degraded);

        assert_eq!(attached.channel_trace_id, None::<ChannelTraceId>);
        assert_eq!(
            attached.degraded_marker.as_deref(),
            Some("channel_trace_record_failed")
        );
    }
}
