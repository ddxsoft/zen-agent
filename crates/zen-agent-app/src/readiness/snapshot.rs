#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadinessRequest {
    pub session_id: Option<String>,
    pub prompt_text: Option<String>,
    pub skill_names: Vec<String>,
    pub shell_command: Option<String>,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessCheckSnapshot {
    pub check_id: String,
    pub category: String,
    pub state: String,
    pub reason_code: String,
    pub message: String,
    pub evidence_json: String,
    pub next_action: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadinessSummarySnapshot {
    pub ready_count: u32,
    pub warning_count: u32,
    pub blocked_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadinessSnapshot {
    pub snapshot_id: String,
    pub generated_at: String,
    pub workspace_id: String,
    pub session_id: Option<String>,
    pub overall_state: String,
    pub checks: Vec<ReadinessCheckSnapshot>,
    pub summary: ReadinessSummarySnapshot,
    pub next_actions: Vec<String>,
    pub side_effects: String,
}
