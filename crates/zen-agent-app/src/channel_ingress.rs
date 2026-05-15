#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressRequest {
    pub adapter_id: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub text: String,
    pub attachments_json: String,
    pub cursor: Option<String>,
    pub received_at: Option<String>,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressResult {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub duplicate_ingress: bool,
    pub binding_state: String,
    pub binding_decision_id: Option<String>,
    pub ingress_diagnostic_id: Option<String>,
    pub duplicate_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelPromptEvidenceSnapshot {
    pub task_id: String,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSnapshot {
    pub adapter_id: String,
    pub kind: String,
    pub state: String,
    pub risk_class: String,
    pub capabilities: Vec<String>,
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
pub struct ChannelBindingReviewRequest {
    pub adapter_id: String,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub reason: String,
    pub operator_id: String,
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
}
