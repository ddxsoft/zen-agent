use zen_agent_app::ServiceShellAppService;

#[test]
fn service_shell_reports_phase3_tool_activity_and_approval_baseline() {
    let service = ServiceShellAppService::for_phase3_ready();

    let health = service.health();
    assert_eq!(health.service_name, "zen-agent-service");
    assert_eq!(health.status, "SERVING");

    let version = service.version();
    assert_eq!(version.phase, "p3-m5");
    assert_eq!(version.protocol_version, "zenagent.control.v1");

    let shell = service.session_shell();
    assert_eq!(shell.phase, "p3-m5");
    assert!(shell.session_store_ready);
    assert_eq!(
        shell.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
            "InterruptSession".to_owned(),
            "ResumeSession".to_owned(),
            "RespondApproval".to_owned(),
            "ListTasks".to_owned(),
            "GetTask".to_owned(),
            "CancelTask".to_owned(),
            "WatchTaskEvents".to_owned(),
        ]
    );
}
