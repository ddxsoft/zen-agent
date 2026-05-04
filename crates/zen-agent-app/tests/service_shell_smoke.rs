use zen_agent_app::ServiceShellAppService;

#[test]
fn service_shell_reports_phase1_runtime() {
    let service = ServiceShellAppService::default();

    let health = service.health();
    assert_eq!(health.service_name, "zen-agent-service");
    assert_eq!(health.status, "SERVING");

    let version = service.version();
    assert_eq!(version.phase, "p1-m2");
    assert_eq!(version.protocol_version, "zenagent.control.v1");

    let shell = service.session_shell();
    assert!(!shell.session_store_ready);
    assert_eq!(shell.supported_rpcs, vec!["GetSessionShell".to_owned()]);
}
