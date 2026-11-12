use crate::SessionId;

/// Internal trusted composition metadata. Never deserialize from model input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetrievalOwner {
    pub user_id: crate::UserId,
    pub project_id: Option<crate::ProjectId>,
    pub workspace_id: String,
    pub session_id: SessionId,
    pub task_id: String,
    pub turn_id: String,
    pub authorization_digest: String,
}
