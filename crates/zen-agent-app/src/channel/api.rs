#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySubmitPromptResult {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub applied_skills: Vec<String>,
}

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
    pub channel_trace_id: Option<String>,
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub duplicate_ingress: bool,
    pub binding_state: String,
    pub binding_decision_id: Option<String>,
    pub ingress_diagnostic_id: Option<String>,
    pub duplicate_reason: Option<String>,
    pub command_kind: Option<String>,
    pub command_outcome: Option<String>,
    pub response_queue_failed: bool,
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
pub struct FeishuCallbackIngressRequest {
    pub adapter_id: String,
    pub raw_body: Vec<u8>,
    pub headers: zen_agent_ports::FeishuCallbackHeaders,
    pub received_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuCallbackIngressResult {
    pub http_status_hint: u16,
    pub response_json: String,
    pub accepted: bool,
    pub duplicate: bool,
    pub reason_code: Option<String>,
    pub ingress_diagnostic_id: Option<String>,
    pub binding_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeishuTransportCheckRequest {
    pub adapter_id: String,
    pub operator_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfigureChannelDeliveryGovernanceRequest {
    pub adapter_id: String,
    pub policy: zen_agent_domain::ChannelDeliveryGovernancePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigureChannelImControlsRequest {
    pub adapter_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigureChannelPairingRequest {
    pub adapter_id: String,
    pub policy: zen_agent_domain::ChannelPairingPolicy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelPairingAction {
    Approve,
    Reject,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SubmitChannelPairingRequest {
    pub adapter_id: String,
    pub external_user_id: String,
    pub external_thread_id: String,
    pub code: zen_agent_domain::ChannelPairingCode,
    pub action: ChannelPairingAction,
}

impl std::fmt::Debug for SubmitChannelPairingRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubmitChannelPairingRequest")
            .field("adapter_id", &self.adapter_id)
            .field(
                "external_user_summary",
                &redacted_pairing_scope_summary("user", &self.external_user_id),
            )
            .field(
                "external_thread_summary",
                &redacted_pairing_scope_summary("thread", &self.external_thread_id),
            )
            .field("code", &"[REDACTED]")
            .field("action", &self.action)
            .finish()
    }
}

fn redacted_pairing_scope_summary(label: &str, value: &str) -> String {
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
