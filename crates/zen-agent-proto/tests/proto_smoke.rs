use zen_agent_proto::control::{
    health_control_server::HealthControl, runtime_control_server::RuntimeControl,
    GetSessionRequest, GetSessionShellRequest, GetSessionTranscriptReply,
    GetSessionTranscriptRequest, GetVersionRequest, HealthCheckRequest, InterruptSessionReply,
    InterruptSessionRequest, ResumeSessionReply, ResumeSessionRequest, StartSessionRequest,
    SubmitPromptReply, SubmitPromptRequest, WatchSessionEventsReply, WatchSessionEventsRequest,
};

#[test]
fn proto_exposes_phase2_resume_interrupt_contract() {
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
    let _ = std::any::type_name::<&'static str>();
    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(
        zen_agent_proto::PROTO_BOUNDARY_PHASE,
        "p2-m4-resume-interrupt"
    );
}
