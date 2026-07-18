#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptInput {
    pub session_id: String,
    pub turn_id: Option<String>,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitPromptResult {
    pub session_id: String,
    pub turn_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub assistant_text: String,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub approval_request_id: Option<String>,
    pub approval_request_state: Option<String>,
    pub background_job_id: Option<String>,
    pub background_job_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterruptSessionResult {
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub authorization_root: PathBuf,
    pub working_directory: PathBuf,
    pub runtime_event_count: usize,
    pub last_event_type: Option<String>,
}

pub type ResumeSessionResult = InterruptSessionResult;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartSessionInput {
    pub requested_working_directory: Option<PathBuf>,
}
