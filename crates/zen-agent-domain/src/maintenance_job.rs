use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MaintenanceJobId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaintenanceJobLifecycleState {
    Pending,
    Running,
    Succeeded,
    Failed,
}

impl MaintenanceJobLifecycleState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Running => "RUNNING",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
        }
    }

    pub fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Pending, Self::Running)
                | (Self::Running, Self::Succeeded)
                | (Self::Running, Self::Failed)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceJobRecord {
    pub maintenance_job_id: MaintenanceJobId,
    pub job_type: String,
    pub payload_json: String,
    pub due_at: OffsetDateTime,
    pub lifecycle_state: MaintenanceJobLifecycleState,
    pub output_json: Option<String>,
    pub last_error: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    pub started_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
}

impl MaintenanceJobRecord {
    pub fn pending(job_type: String, payload_json: String, now: OffsetDateTime) -> Self {
        Self {
            maintenance_job_id: MaintenanceJobId(Uuid::new_v4()),
            job_type,
            payload_json,
            due_at: now,
            lifecycle_state: MaintenanceJobLifecycleState::Pending,
            output_json: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        }
    }
}
