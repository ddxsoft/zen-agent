use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, health_control_client::HealthControlClient,
    runtime_control_client::RuntimeControlClient, task_control_client::TaskControlClient,
    CancelTaskReply, GetSessionReply, GetSessionRequest, GetSessionShellRequest,
    GetSessionTranscriptReply, GetSessionTranscriptRequest, GetTaskReply, GetVersionRequest,
    HealthCheckRequest, InterruptSessionReply, InterruptSessionRequest, ListTasksReply,
    RespondApprovalReply, ResumeSessionReply, ResumeSessionRequest, StartSessionRequest,
    SubmitPromptReply, SubmitPromptRequest, TaskSnapshot, WatchSessionEventsReply,
    WatchSessionEventsRequest, WatchTaskEventsReply,
};

#[test]
fn proto_exposes_phase3_tool_activity_and_approval_contract() {
    let _ = std::any::type_name::<HealthCheckRequest>();
    let _ = std::any::type_name::<GetVersionRequest>();
    let _ = std::any::type_name::<GetSessionShellRequest>();
    let _ = std::any::type_name::<StartSessionRequest>();
    let _ = std::any::type_name::<GetSessionRequest>();
    let _ = std::any::type_name::<SubmitPromptRequest>();
    let _ = std::any::type_name::<SubmitPromptReply>();
    let _ = std::any::type_name::<GetSessionTranscriptRequest>();
    let _ = std::any::type_name::<GetSessionTranscriptReply>();
    let _ = std::any::type_name::<WatchSessionEventsRequest>();
    let _ = std::any::type_name::<WatchSessionEventsReply>();
    let _ = std::any::type_name::<InterruptSessionRequest>();
    let _ = std::any::type_name::<InterruptSessionReply>();
    let _ = std::any::type_name::<ResumeSessionRequest>();
    let _ = std::any::type_name::<ResumeSessionReply>();
    let _ = std::any::type_name::<HealthControlClient<tonic::transport::Channel>>();
    let _ = std::any::type_name::<RuntimeControlClient<tonic::transport::Channel>>();
    let _ = std::any::type_name::<ApprovalControlClient<tonic::transport::Channel>>();
    let submit = SubmitPromptReply {
        approval_request_id: "approval-1".to_owned(),
        approval_request_state: "PENDING".to_owned(),
        task_lifecycle_state: "WAITING_APPROVAL".to_owned(),
        ..Default::default()
    };
    let approval = RespondApprovalReply {
        approval_request_id: "approval-1".to_owned(),
        approval_state: "APPROVED".to_owned(),
        task_lifecycle_state: "COMPLETED".to_owned(),
        ..Default::default()
    };
    let session = GetSessionReply {
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        ..Default::default()
    };

    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(submit.approval_request_state, "PENDING");
    assert_eq!(approval.approval_state, "APPROVED");
    assert_eq!(session.latest_approval_request_state, "PENDING");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m4-task-control");
}

#[test]
fn proto_exposes_phase3_background_job_contract() {
    let submit = SubmitPromptReply {
        background_job_id: "job-1".to_owned(),
        background_job_state: "PENDING".to_owned(),
        task_lifecycle_state: "PLANNED".to_owned(),
        ..Default::default()
    };
    let session = GetSessionReply {
        latest_background_job_id: "job-1".to_owned(),
        latest_background_job_state: "SUCCEEDED".to_owned(),
        ..Default::default()
    };

    assert_eq!(submit.background_job_state, "PENDING");
    assert_eq!(session.latest_background_job_state, "SUCCEEDED");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m4-task-control");
}

#[test]
fn proto_exposes_phase3_task_control_contract() {
    let _ = std::any::type_name::<TaskControlClient<tonic::transport::Channel>>();
    let task = TaskSnapshot {
        task_id: "task-1".to_owned(),
        session_id: "session-1".to_owned(),
        lifecycle_state: "WAITING_APPROVAL".to_owned(),
        latest_approval_request_id: "approval-1".to_owned(),
        latest_approval_request_state: "PENDING".to_owned(),
        ..Default::default()
    };
    let listed = ListTasksReply {
        tasks: vec![task.clone()],
    };
    let fetched = GetTaskReply {
        task: Some(task.clone()),
    };
    let canceled = CancelTaskReply {
        task: Some(TaskSnapshot {
            lifecycle_state: "CANCELED".to_owned(),
            ..task.clone()
        }),
    };
    let watched = WatchTaskEventsReply {
        task_id: "task-1".to_owned(),
        sequence_no: 2,
        event_type: "TaskTransitioned".to_owned(),
        payload_json: "{\"to_state\":\"CANCELED\"}".to_owned(),
        recorded_at: "2026-05-04T00:00:00Z".to_owned(),
    };

    assert_eq!(listed.tasks[0].latest_approval_request_state, "PENDING");
    assert_eq!(fetched.task.as_ref().expect("task").task_id, "task-1");
    assert_eq!(
        canceled.task.as_ref().expect("task").lifecycle_state,
        "CANCELED"
    );
    assert_eq!(watched.event_type, "TaskTransitioned");
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p3-m4-task-control");
}
