use zen_agent_proto::control::{
    health_control_server::HealthControl, runtime_control_server::RuntimeControl,
    session_control_server::SessionControl, GetSessionRequest, GetSessionShellRequest,
    GetVersionRequest, HealthCheckRequest, StartSessionRequest, SubmitPromptReply,
    SubmitPromptRequest,
};

#[test]
fn proto_exposes_phase2_turn_loop_contract() {
    let _ = std::any::type_name::<HealthCheckRequest>();
    let _ = std::any::type_name::<GetVersionRequest>();
    let _ = std::any::type_name::<GetSessionShellRequest>();
    let _ = std::any::type_name::<StartSessionRequest>();
    let _ = std::any::type_name::<GetSessionRequest>();
    let _ = std::any::type_name::<SubmitPromptRequest>();
    let _ = std::any::type_name::<SubmitPromptReply>();
    let _ = std::any::type_name::<dyn HealthControl>();
    let _ = std::any::type_name::<dyn RuntimeControl>();
    let _ = std::any::type_name::<dyn SessionControl>();
    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p2-m2-turn-loop");
}
