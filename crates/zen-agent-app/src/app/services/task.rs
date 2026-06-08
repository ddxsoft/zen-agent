use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    TaskCreatedPayload, TaskEventId, TaskEventKind, TaskEventRecord, TaskId, TaskLifecycleState,
    TaskRecord, TaskTransitionedPayload,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, BackgroundJobStorePort, TaskEventStorePort, TaskStorePort,
};

use crate::{
    app::{
        contracts::TaskRuntime,
        core_types::{TaskExecutionState, TaskTransitionInput},
    },
    task::snapshot::{build_task_snapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot},
};

#[derive(Clone)]
pub(crate) struct TaskServiceDeps {
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub approvals: Arc<dyn ApprovalRequestStorePort>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
}

#[derive(Clone)]
pub(crate) struct TaskService {
    deps: TaskServiceDeps,
}

impl TaskService {
    pub(crate) fn new(deps: TaskServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "task"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.tasks,
            &self.deps.task_events,
            &self.deps.approvals,
            &self.deps.background_jobs,
        );
        4
    }

    pub(crate) async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(task) = self.deps.tasks.get_task(&task_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.build_runtime_snapshot(task).await?))
    }

    pub(crate) async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        let mut snapshots = Vec::new();
        for task in self.deps.tasks.list_tasks().await? {
            snapshots.push(self.build_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn list_session_tasks(
        &self,
        session_id: String,
    ) -> Result<Vec<TaskRuntimeSnapshot>> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        let mut snapshots = Vec::new();
        for task in self.deps.tasks.list_session_tasks(&session_id).await? {
            snapshots.push(self.build_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn list_task_events(
        &self,
        task_id: String,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        self.task_event_snapshots(self.deps.task_events.list_task_events(&task_id).await?)
    }

    pub(crate) async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        self.task_event_snapshots(
            self.deps
                .task_events
                .list_task_events_after(&task_id, after_sequence_no)
                .await?,
        )
    }

    pub(crate) async fn transition_record(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
    ) -> Result<TaskRecord> {
        if !task.lifecycle_state.can_transition_to(next.clone()) {
            return Err(anyhow!("invalid task transition"));
        }
        let previous = task.lifecycle_state.as_str().to_owned();
        let task_id = task.task_id.clone();
        let mut updated = task;
        updated.lifecycle_state = next.clone();
        updated.updated_at = OffsetDateTime::now_utc();
        let updated = self.deps.tasks.update_task(updated).await?;
        let sequence_no = self
            .deps
            .task_events
            .list_task_events(&task_id)
            .await?
            .len() as i64
            + 1;
        self.deps
            .task_events
            .append_task_event(TaskEventRecord {
                event_id: TaskEventId(Uuid::new_v4()),
                task_id,
                sequence_no,
                event_kind: TaskEventKind::TaskTransitioned,
                payload_json: serde_json::to_string(&TaskTransitionedPayload {
                    from_state: previous,
                    to_state: next.as_str().to_owned(),
                    reason: reason.to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(updated)
    }

    async fn build_runtime_snapshot(&self, task: TaskRecord) -> Result<TaskRuntimeSnapshot> {
        let events = self
            .deps
            .task_events
            .list_task_events(&task.task_id)
            .await?;
        let latest_approval = self
            .deps
            .approvals
            .get_latest_approval_for_task(&task.task_id)
            .await?;
        let latest_background_job = self
            .deps
            .background_jobs
            .list_task_background_jobs(&task.task_id)
            .await?
            .into_iter()
            .last();
        Ok(build_task_snapshot(
            &task,
            &events,
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        ))
    }

    fn task_event_snapshots(
        &self,
        events: Vec<TaskEventRecord>,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        events
            .into_iter()
            .map(|event| {
                Ok(TaskEventDeltaSnapshot {
                    sequence_no: event.sequence_no,
                    event_kind: event.event_kind.as_str().to_owned(),
                    payload_json: event.payload_json,
                    recorded_at: event
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }
}

#[async_trait]
impl TaskRuntime for TaskService {
    async fn create_prompt_task(
        &self,
        session: &zen_agent_domain::SessionRecord,
        prompt_text: String,
    ) -> Result<TaskExecutionState> {
        let now = OffsetDateTime::now_utc();
        let task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                workspace_id: session.workspace_id.clone(),
                input_text: prompt_text.clone(),
                lifecycle_state: TaskLifecycleState::Queued,
                created_at: now,
                updated_at: now,
            })
            .await?;
        self.deps
            .task_events
            .append_task_event(TaskEventRecord {
                event_id: TaskEventId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                sequence_no: 1,
                event_kind: TaskEventKind::TaskCreated,
                payload_json: serde_json::to_string(&TaskCreatedPayload {
                    input_text: prompt_text,
                })?,
                recorded_at: now,
            })
            .await?;
        let task = self
            .transition_record(task, TaskLifecycleState::Planned, "prompt accepted")
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn transition(&self, input: TaskTransitionInput) -> Result<TaskExecutionState> {
        let task = self
            .transition_record(input.task, input.next, &input.reason)
            .await?;
        Ok(TaskExecutionState { task })
    }
}
