use std::sync::Arc;

use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestRecord, BackgroundJobRecord, TaskEventRecord, TaskId, TaskRecord,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, BackgroundJobStorePort, LegacyApprovalHistoryReader,
    TaskEventStorePort, TaskStorePort,
};

use crate::latest_approval_status;

#[derive(Clone)]
pub struct TaskQueryPorts {
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub scoped_approvals: Option<Arc<dyn ApprovalAuthorityStorePort>>,
    pub policy_tool_approvals: Option<Arc<dyn ApprovalAuthorityStorePort>>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
}

#[derive(Clone)]
pub struct TaskQueries {
    ports: TaskQueryPorts,
}

impl TaskQueries {
    pub fn new(ports: TaskQueryPorts) -> Self {
        Self { ports }
    }

    pub async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(task) = self.ports.tasks.get_task(&task_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.build_runtime_snapshot(task).await?))
    }

    pub async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        let mut snapshots = Vec::new();
        for task in self.ports.tasks.list_tasks().await? {
            snapshots.push(self.build_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub async fn list_session_tasks(&self, session_id: String) -> Result<Vec<TaskRuntimeSnapshot>> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        let mut snapshots = Vec::new();
        for task in self.ports.tasks.list_session_tasks(&session_id).await? {
            snapshots.push(self.build_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub async fn build_runtime_snapshot(&self, task: TaskRecord) -> Result<TaskRuntimeSnapshot> {
        let events = self
            .ports
            .task_events
            .list_task_events(&task.task_id)
            .await?;
        let latest_approval = self
            .ports
            .approvals
            .get_latest_approval_for_task(&task.task_id)
            .await?;
        let latest_background_job = self
            .ports
            .background_jobs
            .list_task_background_jobs(&task.task_id)
            .await?
            .into_iter()
            .last();
        let mut snapshot = build_task_snapshot(
            &task,
            &events,
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        );
        if let Some(scoped) = &self.ports.scoped_approvals {
            if let Some((id, state)) =
                latest_approval_status(scoped.as_ref(), &task.task_id).await?
            {
                snapshot.latest_approval_request_id = Some(id);
                snapshot.latest_approval_request_state = Some(state);
            }
        }
        if let Some(policy) = &self.ports.policy_tool_approvals {
            if let Some((id, state)) =
                latest_approval_status(policy.as_ref(), &task.task_id).await?
            {
                snapshot.latest_approval_request_id = Some(id);
                snapshot.latest_approval_request_state = Some(state);
            }
        }
        Ok(snapshot)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRuntimeSnapshot {
    pub task_id: String,
    pub session_id: String,
    pub lifecycle_state: String,
    pub workspace_id: String,
    pub input_text: String,
    pub task_event_count: usize,
    pub last_event_type: Option<String>,
    pub latest_approval_request_id: Option<String>,
    pub latest_approval_request_state: Option<String>,
    pub latest_background_job_id: Option<String>,
    pub latest_background_job_state: Option<String>,
}

fn build_task_snapshot(
    task: &TaskRecord,
    events: &[TaskEventRecord],
    latest_approval: Option<&ApprovalRequestRecord>,
    latest_background_job: Option<&BackgroundJobRecord>,
) -> TaskRuntimeSnapshot {
    TaskRuntimeSnapshot {
        task_id: task.task_id.0.to_string(),
        session_id: task.session_id.0.to_string(),
        lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        workspace_id: task.workspace_id.clone(),
        input_text: task.input_text.clone(),
        task_event_count: events.len(),
        last_event_type: events
            .last()
            .map(|event| event.event_kind.as_str().to_owned()),
        latest_approval_request_id: latest_approval
            .map(|approval| approval.approval_request_id.0.to_string()),
        latest_approval_request_state: latest_approval
            .map(|approval| approval.approval_state.as_str().to_owned()),
        latest_background_job_id: latest_background_job
            .map(|job| job.background_job_id.0.to_string()),
        latest_background_job_state: latest_background_job
            .map(|job| job.lifecycle_state.as_str().to_owned()),
    }
}
