#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressRequest {
    pub adapter_id: String,
    pub external_message_id: String,
    pub external_thread_id: String,
    pub external_user_id: String,
    pub text: String,
    pub attachments_json: String,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelIngressResult {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub duplicate_ingress: bool,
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
