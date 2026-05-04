use zen_agent_proto::control::{
    health_control_server::HealthControl, runtime_control_server::RuntimeControl,
    session_control_server::SessionControl, GetSessionShellRequest, GetVersionRequest,
    HealthCheckRequest,
};

#[test]
fn proto_exposes_control_plane_contract() {
    let _ = std::any::type_name::<HealthCheckRequest>();
    let _ = std::any::type_name::<GetVersionRequest>();
    let _ = std::any::type_name::<GetSessionShellRequest>();
    let _ = std::any::type_name::<dyn HealthControl>();
    let _ = std::any::type_name::<dyn RuntimeControl>();
    let _ = std::any::type_name::<dyn SessionControl>();
    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p1-m2-baseline");
}
