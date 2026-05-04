use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SessionId, TaskEventId, TaskEventKind, TaskEventRecord, TaskId, TaskLifecycleState, TaskRecord,
};
use zen_agent_ports::{TaskEventStorePort, TaskStorePort};

struct NoopTaskStore;

#[async_trait]
impl TaskStorePort for NoopTaskStore {
    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        Ok(task)
    }

    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        Ok(Some(make_task_record(task_id.clone())))
    }

    async fn update_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        Ok(task)
    }

    async fn list_tasks(&self) -> Result<Vec<TaskRecord>> {
        Ok(vec![
            make_task_record(TaskId(Uuid::from_u128(9))),
            make_task_record(TaskId(Uuid::from_u128(8))),
        ])
    }

    async fn list_session_tasks(&self, session_id: &SessionId) -> Result<Vec<TaskRecord>> {
        Ok(vec![make_task_record(TaskId(Uuid::from_u128(
            session_id.0.as_u128() + 1,
        )))])
    }

    async fn get_latest_task_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<TaskRecord>> {
        Ok(self
            .list_session_tasks(session_id)
            .await?
            .into_iter()
            .last())
    }
}

#[async_trait]
impl TaskEventStorePort for NoopTaskStore {
    async fn append_task_event(&self, event: TaskEventRecord) -> Result<TaskEventRecord> {
        Ok(event)
    }

    async fn list_task_events(&self, task_id: &TaskId) -> Result<Vec<TaskEventRecord>> {
        Ok(vec![TaskEventRecord {
            event_id: TaskEventId(Uuid::nil()),
            task_id: task_id.clone(),
            sequence_no: 1,
            event_kind: TaskEventKind::TaskCreated,
            payload_json: r#"{"input_text":"hello world"}"#.to_owned(),
            recorded_at: OffsetDateTime::UNIX_EPOCH,
        }])
    }

    async fn list_task_events_after(
        &self,
        task_id: &TaskId,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventRecord>> {
        Ok(self
            .list_task_events(task_id)
            .await?
            .into_iter()
            .filter(|event| event.sequence_no > after_sequence_no)
            .collect())
    }
}

#[tokio::test]
async fn task_ports_smoke() -> Result<()> {
    let store = NoopTaskStore;
    let task_id = TaskId(Uuid::nil());
    let session_id = SessionId(Uuid::from_u128(7));

    let task = store
        .get_task(&task_id)
        .await?
        .expect("task snapshot should exist");
    let listed = store.list_tasks().await?;
    let latest = store
        .get_latest_task_for_session(&session_id)
        .await?
        .expect("latest session task should exist");
    let events = store.list_task_events(&task_id).await?;
    let delta_events = store.list_task_events_after(&task_id, 0).await?;

    assert_eq!(task.task_id, task_id);
    assert_eq!(listed.len(), 2);
    assert_eq!(task.lifecycle_state, TaskLifecycleState::Queued);
    assert_eq!(latest.session_id, session_id);
    assert_eq!(events.len(), 1);
    assert_eq!(delta_events.len(), 1);
    assert_eq!(events[0].event_kind, TaskEventKind::TaskCreated);
    Ok(())
}

fn make_task_record(task_id: TaskId) -> TaskRecord {
    TaskRecord {
        task_id,
        session_id: SessionId(Uuid::from_u128(7)),
        workspace_id: "default".to_owned(),
        input_text: "hello world".to_owned(),
        lifecycle_state: TaskLifecycleState::Queued,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}
