#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantDelegationScopeRequest {
    pub workspace_id: String,
    pub goal_id: String,
    pub autonomy_level: String,
    pub allowed_actions: Vec<String>,
    pub allowed_tools: Vec<String>,
    pub allowed_channels: Vec<String>,
    pub starts_at: time::OffsetDateTime,
    pub expires_at: time::OffsetDateTime,
    pub grant_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyDecisionRequest {
    pub workspace_id: String,
    pub goal_id: Option<String>,
    pub session_id: Option<String>,
    pub action_kind: String,
    pub channel_adapter_id: Option<String>,
    pub tool_name: Option<String>,
    pub reason: String,
}
