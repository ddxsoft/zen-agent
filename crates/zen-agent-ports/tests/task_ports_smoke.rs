use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanId, DelegatedTaskPlanRecord, DelegatedTaskScope, SessionId, TaskEventId,
    TaskEventKind, TaskEventRecord, TaskGraphEdge, TaskGraphEdgeId, TaskGraphPropagationPolicy,
    TaskId, TaskLifecycleState, TaskRecord, TaskRelationshipKind,
};
use zen_agent_ports::{
    TaskDelegationPlanStorePort, TaskEventStorePort, TaskGraphStorePort, TaskStorePort,
};

struct NoopTaskStore;

#[async_trait]
impl TaskStorePort for NoopTaskStore {
    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        Ok(task)
    }

    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        Ok(Some(make_task_record(task_id.clone())))
    }

    async fn get_task_for_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
    ) -> Result<Option<TaskRecord>> {
        let mut task = make_task_record(TaskId(Uuid::from_u128(10)));
        task.session_id = session_id.clone();
        task.turn_id = turn_id.to_owned();
        Ok(Some(task))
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

#[async_trait]
impl TaskGraphStorePort for NoopTaskStore {
    async fn upsert_task_graph_edge(&self, edge: TaskGraphEdge) -> Result<TaskGraphEdge> {
        Ok(edge)
    }

    async fn get_task_graph_edge_by_child(
        &self,
        child_task_id: &TaskId,
    ) -> Result<Option<TaskGraphEdge>> {
        Ok(Some(make_task_graph_edge(
            TaskId(Uuid::from_u128(1)),
            child_task_id.clone(),
        )?))
    }

    async fn list_child_task_graph_edges(
        &self,
        parent_task_id: &TaskId,
    ) -> Result<Vec<TaskGraphEdge>> {
        Ok(vec![make_task_graph_edge(
            parent_task_id.clone(),
            TaskId(Uuid::from_u128(2)),
        )?])
    }
}

#[async_trait]
impl TaskDelegationPlanStorePort for NoopTaskStore {
    async fn upsert_delegated_task_plan(
        &self,
        plan: DelegatedTaskPlanRecord,
    ) -> Result<DelegatedTaskPlanRecord> {
        Ok(plan)
    }

    async fn get_delegated_task_plan(
        &self,
        plan_id: &DelegatedTaskPlanId,
    ) -> Result<Option<DelegatedTaskPlanRecord>> {
        Ok(Some(make_delegated_task_plan(TaskId(Uuid::from_u128(
            plan_id.0.as_u128() + 1,
        )))?))
    }

    async fn list_delegated_task_plans_for_parent(
        &self,
        parent_task_id: &TaskId,
    ) -> Result<Vec<DelegatedTaskPlanRecord>> {
        Ok(vec![make_delegated_task_plan(parent_task_id.clone())?])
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
    let graph_edge = store
        .upsert_task_graph_edge(make_task_graph_edge(
            TaskId(Uuid::from_u128(1)),
            TaskId(Uuid::from_u128(2)),
        )?)
        .await?;
    let incoming_edge = store
        .get_task_graph_edge_by_child(&graph_edge.child_task_id)
        .await?
        .expect("incoming task graph edge should exist");
    let child_edges = store
        .list_child_task_graph_edges(&graph_edge.parent_task_id)
        .await?;

    assert_eq!(task.task_id, task_id);
    assert_eq!(listed.len(), 2);
    assert_eq!(task.lifecycle_state, TaskLifecycleState::Queued);
    assert_eq!(latest.session_id, session_id);
    assert_eq!(events.len(), 1);
    assert_eq!(delta_events.len(), 1);
    assert_eq!(events[0].event_kind, TaskEventKind::TaskCreated);
    assert_eq!(
        graph_edge.relationship_kind,
        TaskRelationshipKind::DelegatedSubtask
    );
    assert_eq!(incoming_edge.child_task_id, graph_edge.child_task_id);
    assert_eq!(child_edges.len(), 1);
    Ok(())
}

#[tokio::test]
async fn task_ports_smoke_exposes_delegated_plan_store_contract() -> Result<()> {
    let store = NoopTaskStore;
    let parent_task_id = TaskId(Uuid::from_u128(1));
    let plan = make_delegated_task_plan(parent_task_id.clone())?;

    let stored = store.upsert_delegated_task_plan(plan.clone()).await?;
    let fetched = store
        .get_delegated_task_plan(&stored.plan_id)
        .await?
        .expect("plan should exist");
    let listed = store
        .list_delegated_task_plans_for_parent(&parent_task_id)
        .await?;

    assert_eq!(fetched.plan_id, stored.plan_id);
    assert_eq!(listed[0].parent_task_id, parent_task_id);
    Ok(())
}

fn make_task_record(task_id: TaskId) -> TaskRecord {
    TaskRecord {
        task_id,
        session_id: SessionId(Uuid::from_u128(7)),
        turn_id: String::new(),
        workspace_id: "default".to_owned(),
        input_text: "hello world".to_owned(),
        lifecycle_state: TaskLifecycleState::Queued,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn make_delegated_task_plan(parent_task_id: TaskId) -> Result<DelegatedTaskPlanRecord> {
    DelegatedTaskPlanRecord::new_draft(
        DelegatedTaskPlanId(Uuid::from_u128(20)),
        parent_task_id,
        make_task_graph_edge(TaskId(Uuid::from_u128(1)), TaskId(Uuid::from_u128(2)))?.scope,
        TaskGraphPropagationPolicy::NoAutoCancel,
        OffsetDateTime::UNIX_EPOCH,
    )
}

fn make_task_graph_edge(parent_task_id: TaskId, child_task_id: TaskId) -> Result<TaskGraphEdge> {
    TaskGraphEdge::new(
        TaskGraphEdgeId(Uuid::from_u128(4)),
        parent_task_id,
        child_task_id,
        TaskRelationshipKind::DelegatedSubtask,
        TaskGraphPropagationPolicy::NoAutoCancel,
        DelegatedTaskScope {
            preset: Default::default(),
            workspace_id: "default".to_owned(),
            session_id: SessionId(Uuid::from_u128(7)),
            goal: "Summarize focused task output".to_owned(),
            input_summary: "bounded input summary".to_owned(),
            allowed_toolsets: vec!["core".to_owned()],
            denied_toolsets: vec!["shell".to_owned()],
            allowed_tools: vec!["native.echo".to_owned()],
            sandbox_capabilities: vec!["workspace_read".to_owned()],
            budget_cap_units: 10,
            approval_posture: "parent_or_stricter".to_owned(),
            skill_attachment_policy: "inherit_bounded".to_owned(),
            memory_context_policy: "projected_only".to_owned(),
            operator_reason: "operator requested bounded subtask".to_owned(),
            redaction_marker: "names_only".to_owned(),
        },
        OffsetDateTime::UNIX_EPOCH,
    )
}
