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
pub struct WorkbenchMemorySnapshot {
    pub memory_id: String,
    pub workspace_id: Option<String>,
    pub scope: String,
    pub session_id: Option<String>,
    pub title: String,
    pub content: String,
    pub authority_level: String,
    pub external_scope: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchMemoryList {
    pub items: Vec<WorkbenchMemorySnapshot>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListWorkbenchMemoriesInput {
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub scope: Option<String>,
    pub external_scope: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RememberWorkbenchMemoryInput {
    pub scope: String,
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub title: String,
    pub content: String,
    pub authority_level: Option<String>,
    pub external_scope: Option<String>,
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
