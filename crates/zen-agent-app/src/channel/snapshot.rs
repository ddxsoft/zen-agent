#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPromptEvidenceSnapshot {
    pub task_id: String,
    pub channel_trace_id: Option<String>,
    pub adapter_id: String,
    pub channel_kind: String,
    pub risk_class: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub identity_binding_id: Option<String>,
    pub thread_binding_id: Option<String>,
    pub binding_state: String,
    pub attachment_skipped_reason: Option<String>,
    pub ingress_diagnostic_id: Option<String>,
    pub source_ingress_event_id: Option<String>,
    pub delivery_target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceSnapshot {
    pub trace_state: String,
    pub channel_trace_id: Option<String>,
    pub adapter_id: Option<String>,
    pub channel_kind: Option<String>,
    pub ingress_disposition: Option<String>,
    pub binding_decision_kind: Option<String>,
    pub binding_reason_summary: Option<String>,
    pub session_id_summary: Option<String>,
    pub task_id_summary: Option<String>,
    pub command_outcome: Option<String>,
    pub pairing_outcome: Option<String>,
    pub egress_event_id: Option<String>,
    pub delivery_attempt_id: Option<String>,
    pub delivery_state: Option<String>,
    pub governance_reason_code: Option<String>,
    pub provider_message_id_summary: Option<String>,
    pub adapter_payload_hash: Option<String>,
    pub created_at: Option<String>,
    pub ingress_recorded_at: Option<String>,
    pub binding_decided_at: Option<String>,
    pub egress_created_at: Option<String>,
    pub delivery_updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceListItemSnapshot {
    pub channel_trace_id: String,
    pub adapter_id: String,
    pub channel_kind: String,
    pub ingress_disposition: Option<String>,
    pub delivery_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportTestSnapshot {
    pub adapter_id: String,
    pub status: String,
    pub details: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTransportPollSnapshot {
    pub adapter_id: String,
    pub cursor: Option<String>,
    pub next_cursor: Option<String>,
    pub polled_messages: usize,
    pub accepted_messages: usize,
    pub review_needed: usize,
    pub duplicate_messages: usize,
    pub degraded_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FeishuTransportCheckSnapshot {
    pub adapter_id: String,
    pub state: String,
    pub reason_code: String,
    pub transport: String,
    pub endpoint_host_summary: String,
    pub credential_ref_summary: Vec<String>,
    pub trust_posture: String,
    pub network_egress_posture: String,
    pub redaction_marker: String,
    pub message: Option<String>,
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSnapshot {
    pub adapter_id: String,
    pub kind: String,
    pub state: String,
    pub risk_class: String,
    pub capabilities: Vec<String>,
    pub im_controls_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelControlSnapshot {
    pub channel_trace_id: Option<String>,
    pub command_kind: String,
    pub disposition: String,
    pub reason_code: String,
    pub response_queue_failed: bool,
    pub egress_event_id: Option<String>,
    pub delivery_attempt_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeishuProductionConfigSnapshot {
    pub adapter_id: String,
    pub config_present: bool,
    pub event_mode: Option<String>,
    pub enabled_event_types: Vec<String>,
    pub allowed_chat_types: Vec<String>,
    pub callback_public_url_summary: Option<String>,
    pub base_url_host_summary: Option<String>,
    pub credential_refs_present: bool,
    pub encrypted_callback_enabled: bool,
    pub network_egress_policy_ref: Option<String>,
    pub trust_policy_ref: Option<String>,
    pub outbound_text_enabled: bool,
    pub latest_channel_check_reason_code: Option<String>,
    pub latest_callback_reason_code: Option<String>,
    pub readiness_state: String,
    pub reason_codes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelThreadBindingSnapshot {
    pub thread_binding_id: String,
    pub adapter_id: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIdentityBindingSnapshot {
    pub identity_binding_id: String,
    pub adapter_id: String,
    pub external_user_id: String,
    pub workspace_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelBindingDecisionSnapshot {
    pub binding_decision_id: String,
    pub adapter_id: String,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub decision_kind: String,
    pub reason: String,
    pub operator_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressDiagnosticSnapshot {
    pub ingress_diagnostic_id: String,
    pub channel_trace_id: Option<String>,
    pub adapter_id: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub binding_state: String,
    pub duplicate_reason: Option<String>,
    pub out_of_order_reason: Option<String>,
    pub attachment_skipped_reason: Option<String>,
    pub payload_hash: String,
    pub cursor: String,
    pub received_at: String,
    pub normalized_at: String,
    pub binding_decision_id: Option<String>,
    pub degraded_marker: Option<String>,
    pub command_kind: Option<String>,
    pub command_outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryAttemptSnapshot {
    pub delivery_attempt_id: String,
    pub channel_trace_id: Option<String>,
    pub egress_event_id: String,
    pub thread_binding_id: String,
    pub state: String,
    pub details: String,
    pub retry_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: String,
    pub last_error: String,
    pub terminal_reason: String,
    pub adapter_payload_hash: String,
    pub provider_message_id_summary: Option<String>,
    pub governance_decision: Option<String>,
    pub governance_reason_code: Option<String>,
    pub next_eligible_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedChannelDeliverySnapshot {
    pub channel_trace_id: Option<String>,
    pub egress_event_id: String,
    pub delivery_attempt_id: String,
    pub delivery_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryTickResult {
    pub processed_attempts: usize,
    pub sent: usize,
    pub retry_scheduled: usize,
    pub degraded: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDeliveryWorkerStatusSnapshot {
    pub enabled: bool,
    pub lease_name: String,
    pub lease_acquired: bool,
    pub holder_summary: Option<String>,
    pub held_by_current_process: bool,
    pub heartbeat_at: Option<String>,
    pub expires_at: Option<String>,
    pub last_tick_started_at: Option<String>,
    pub last_tick_finished_at: Option<String>,
    pub last_tick_result_summary: Option<String>,
    pub contention_state: String,
    pub backoff_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ChannelPairingSnapshot {
    pub pairing_challenge_id: String,
    pub channel_trace_id: Option<String>,
    pub adapter_id: String,
    pub external_user_summary: String,
    pub external_thread_summary: String,
    pub state: String,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub expires_at: String,
    pub created_at: String,
    pub consumed_at: Option<String>,
    pub binding_decision_id: Option<String>,
    pub egress_event_id: Option<String>,
    pub delivery_attempt_id: Option<String>,
    pub disposition: String,
    pub reason_code: String,
    pub response_queue_failed: bool,
}

pub fn build_channel_pairing_snapshot(
    adapter_id: &str,
    challenge: &zen_agent_domain::ChannelPairingChallenge,
    binding_decision_id: Option<&str>,
    egress_event_id: Option<&str>,
    delivery_attempt_id: Option<&str>,
) -> anyhow::Result<ChannelPairingSnapshot> {
    use time::format_description::well_known::Rfc3339;

    challenge.validate()?;
    Ok(ChannelPairingSnapshot {
        pairing_challenge_id: challenge.pairing_challenge_id.0.to_string(),
        channel_trace_id: Some(challenge.channel_trace_id.0.to_string()),
        adapter_id: adapter_id.to_owned(),
        external_user_summary: pairing_scope_summary("user", &challenge.external_user_id),
        external_thread_summary: pairing_scope_summary("thread", &challenge.external_thread_id),
        state: challenge.state.as_str().to_owned(),
        attempt_count: challenge.attempt_count,
        max_attempts: challenge.max_attempts,
        expires_at: challenge.expires_at.format(&Rfc3339)?,
        created_at: challenge.created_at.format(&Rfc3339)?,
        consumed_at: challenge
            .consumed_at
            .map(|value| value.format(&Rfc3339))
            .transpose()?,
        binding_decision_id: binding_decision_id.map(str::to_owned),
        egress_event_id: egress_event_id.map(str::to_owned),
        delivery_attempt_id: delivery_attempt_id.map(str::to_owned),
        disposition: challenge.state.as_str().to_ascii_lowercase(),
        reason_code: format!("pairing.{}", challenge.state.as_str().to_ascii_lowercase()),
        response_queue_failed: false,
    })
}

pub(crate) fn build_unavailable_channel_pairing_snapshot(
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
    reason_code: &str,
) -> ChannelPairingSnapshot {
    ChannelPairingSnapshot {
        pairing_challenge_id: String::new(),
        channel_trace_id: None,
        adapter_id: adapter_id.to_owned(),
        external_user_summary: pairing_scope_summary("user", external_user_id),
        external_thread_summary: pairing_scope_summary("thread", external_thread_id),
        state: "UNAVAILABLE".to_owned(),
        attempt_count: 0,
        max_attempts: 0,
        expires_at: String::new(),
        created_at: String::new(),
        consumed_at: None,
        binding_decision_id: None,
        egress_event_id: None,
        delivery_attempt_id: None,
        disposition: "unavailable".to_owned(),
        reason_code: reason_code.to_owned(),
        response_queue_failed: false,
    }
}

fn pairing_scope_summary(label: &str, value: &str) -> String {
    let suffix: String = value
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{label}:***{suffix}")
}
