use zen_agent_client::snapshots::{
    ApprovalRequestSnapshot, BackgroundJobSnapshot, RuntimeEventSnapshot, SessionSnapshot,
    TaskSnapshot,
};

#[test]
fn shared_snapshot_types_are_public_from_single_module() {
    let task = TaskSnapshot {
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: "RUNNING".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: "hello".to_owned(),
        task_event_count: 1,
        last_event_type: "task.started".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: String::new(),
        latest_background_job_id: String::new(),
        latest_background_job_state: String::new(),
    };
    assert_eq!(task.task_id, "task-1");

    let _approval: Option<ApprovalRequestSnapshot> = None;
    let _background: Option<BackgroundJobSnapshot> = None;
    let _event: Option<RuntimeEventSnapshot> = None;
    let _session: Option<SessionSnapshot> = None;
}

#[test]
fn crate_root_reexports_shared_snapshot_types() {
    let snapshot = zen_agent_client::TaskSnapshot {
        task_id: "task-2".to_owned(),
        session_id: "session-2".to_owned(),
        lifecycle_state: "COMPLETED".to_owned(),
        workspace_id: "workspace-1".to_owned(),
        input_text: "done".to_owned(),
        task_event_count: 2,
        last_event_type: "task.completed".to_owned(),
        latest_approval_request_id: String::new(),
        latest_approval_request_state: String::new(),
        latest_background_job_id: String::new(),
        latest_background_job_state: String::new(),
    };
    assert_eq!(snapshot.lifecycle_state, "COMPLETED");
}
