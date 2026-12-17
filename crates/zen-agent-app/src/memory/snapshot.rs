#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub memory_id: String,
    pub scope: String,
    pub authority_level: String,
    pub external_scope: Option<String>,
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub source_task_id: Option<String>,
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryEvidenceSnapshot {
    pub chunk_id: String,
    pub workspace_id: String,
    pub normalized_content: String,
    pub chunk_index: u32,
    pub score: u8,
    pub lifecycle_state: String,
    pub review_state: String,
    pub source_kind: String,
    pub source_identity: String,
    pub source_session_id: Option<String>,
    pub source_task_id: Option<String>,
    pub source_goal_id: Option<String>,
}
