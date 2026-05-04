use zen_agent_proto::control::{
    approval_control_server::ApprovalControl, health_control_server::HealthControl,
    runtime_control_server::RuntimeControl, GetSessionReply, GetSessionRequest,
    GetSessionShellRequest, GetSessionTranscriptReply, GetSessionTranscriptRequest,
    GetVersionRequest, HealthCheckRequest, InterruptSessionReply, InterruptSessionRequest,
    RespondApprovalReply, ResumeSessionReply, ResumeSessionRequest, StartSessionRequest,
    SubmitPromptReply, SubmitPromptRequest, WatchSessionEventsReply, WatchSessionEventsRequest,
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
    let _ = std::any::type_name::<dyn HealthControl>();
    let _ = std::any::type_name::<dyn RuntimeControl>();
    let _ = std::any::type_name::<dyn ApprovalControl>();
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
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p3-m3-background-jobs"
    );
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
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p3-m3-background-jobs"
    );
}
