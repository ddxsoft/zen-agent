#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySubmitPromptResult {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub applied_skills: Vec<String>,
}
