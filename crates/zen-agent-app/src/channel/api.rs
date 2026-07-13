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
