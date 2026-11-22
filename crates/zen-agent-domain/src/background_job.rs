use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SessionId, TaskId, TaskLifecycleState, TaskRecord};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BackgroundJobId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BackgroundJobExecutionClass {
    UserTask,
    Sidecar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJobExecutionIdentity {
    pub background_job_id: BackgroundJobId,
    pub job_type: String,
    pub execution_class: BackgroundJobExecutionClass,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub anchor_task_id: TaskId,
    pub drives_task_lifecycle: bool,
}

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

impl BackgroundJobRecord {
    pub fn execution_class(&self) -> BackgroundJobExecutionClass {
        if self.job_type.starts_with("memory_evidence.")
            || self.job_type.starts_with("memory_deposition.")
        {
            BackgroundJobExecutionClass::Sidecar
        } else {
            BackgroundJobExecutionClass::UserTask
        }
    }

    pub fn is_sidecar(&self) -> bool {
        self.execution_class() == BackgroundJobExecutionClass::Sidecar
    }

    pub fn is_legacy_sidecar_pseudo_task(task: &TaskRecord) -> bool {
        task.turn_id.is_empty() && task.input_text.starts_with("memory archivist ")
    }

    pub fn drives_task_lifecycle(&self, task: &TaskRecord) -> bool {
        !self.is_sidecar()
            && !Self::is_legacy_sidecar_pseudo_task(task)
            && matches!(task.lifecycle_state, TaskLifecycleState::Planned)
    }

    pub fn can_fail_task(&self, task: &TaskRecord) -> bool {
        !self.is_sidecar()
            && !Self::is_legacy_sidecar_pseudo_task(task)
            && matches!(
                task.lifecycle_state,
                TaskLifecycleState::Planned | TaskLifecycleState::Executing
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_task(input_text: &str, lifecycle_state: TaskLifecycleState) -> TaskRecord {
        let now = OffsetDateTime::UNIX_EPOCH;
        TaskRecord {
            task_id: TaskId(Uuid::new_v4()),
            session_id: SessionId(Uuid::new_v4()),
            turn_id: String::new(),
            workspace_id: "default".to_owned(),
            input_text: input_text.to_owned(),
            lifecycle_state,
            created_at: now,
            updated_at: now,
        }
    }

    fn sample_job(job_type: &str, task: &TaskRecord) -> BackgroundJobRecord {
        let now = OffsetDateTime::UNIX_EPOCH;
        BackgroundJobRecord {
            background_job_id: BackgroundJobId(Uuid::new_v4()),
            task_id: task.task_id.clone(),
            session_id: task.session_id.clone(),
            job_type: job_type.to_owned(),
            payload_json: "{}".to_owned(),
            due_at: now,
            lifecycle_state: BackgroundJobLifecycleState::Pending,
            output_json: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        }
    }

    #[test]
    fn sidecar_and_legacy_pseudo_tasks_never_drive_or_fail_user_task_lifecycle() {
        let planned_user_task = sample_task("background:echo hi", TaskLifecycleState::Planned);
        let waiting_user_task =
            sample_task("tool:legacy.echo hi", TaskLifecycleState::WaitingApproval);
        let legacy_pseudo_task = sample_task(
            "memory archivist threshold evaluation",
            TaskLifecycleState::Planned,
        );

        let user_job = sample_job("background:echo", &planned_user_task);
        assert_eq!(
            user_job.execution_class(),
            BackgroundJobExecutionClass::UserTask
        );
        assert!(user_job.drives_task_lifecycle(&planned_user_task));
        assert!(user_job.can_fail_task(&planned_user_task));
        assert!(!user_job.drives_task_lifecycle(&waiting_user_task));
        assert!(!user_job.can_fail_task(&waiting_user_task));
        assert!(!user_job.drives_task_lifecycle(&legacy_pseudo_task));
        assert!(!user_job.can_fail_task(&legacy_pseudo_task));

        for sidecar_type in [
            "memory_evidence.summary",
            "memory_evidence.rescore",
            "memory_deposition.threshold_check",
            "memory_deposition.archivist",
        ] {
            let sidecar_job = sample_job(sidecar_type, &planned_user_task);
            assert_eq!(
                sidecar_job.execution_class(),
                BackgroundJobExecutionClass::Sidecar
            );
            assert!(!sidecar_job.drives_task_lifecycle(&planned_user_task));
            assert!(!sidecar_job.can_fail_task(&planned_user_task));
            assert!(!sidecar_job.drives_task_lifecycle(&waiting_user_task));
            assert!(!sidecar_job.can_fail_task(&waiting_user_task));
            assert!(!sidecar_job.drives_task_lifecycle(&legacy_pseudo_task));
            assert!(!sidecar_job.can_fail_task(&legacy_pseudo_task));
        }
    }
}
