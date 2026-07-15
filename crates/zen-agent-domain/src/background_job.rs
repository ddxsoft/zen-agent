use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BackgroundJobId(pub Uuid);

/// Legacy business lifecycle for background jobs. Durable scheduler execution
/// state is added alongside this lifecycle in M2 without changing these values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackgroundJobLifecycleState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Canceled,
}

impl BackgroundJobLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
            Self::Canceled => "CANCELED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Pending, Self::Running)
                | (Self::Pending, Self::Canceled)
                | (Self::Running, Self::Succeeded)
                | (Self::Running, Self::Failed)
                | (Self::Running, Self::Canceled)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobRecord {
    pub background_job_id: BackgroundJobId,
    pub task_id: TaskId,
    pub session_id: SessionId,
    pub job_type: String,
    pub payload_json: String,
    pub due_at: OffsetDateTime,
    pub lifecycle_state: BackgroundJobLifecycleState,
    pub output_json: Option<String>,
    pub last_error: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub started_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
}
