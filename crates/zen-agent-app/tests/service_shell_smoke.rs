use zen_agent_app::ServiceShellAppService;

#[test]
fn service_shell_reports_phase4_tool_baseline() {
    let service = ServiceShellAppService::for_phase4_ready();

    let health = service.health();
    assert_eq!(health.service_name, "zen-agent-service");
    assert_eq!(health.status, "SERVING");

    let version = service.version();
    assert_eq!(version.phase, "p5-m5");
    assert_eq!(version.protocol_version, "zenagent.control.v1");

    let shell = service.session_shell();
    assert_eq!(shell.phase, "p5-m5");
    assert!(shell.session_store_ready);
    assert_eq!(
        shell.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "ListExtensions".to_owned(),
            "ListSkillPackages".to_owned(),
            "InspectSkillPackage".to_owned(),
            "ViewSkillPackageFile".to_owned(),
            "SetSkillPackageState".to_owned(),
            "ExplainSkillPackage".to_owned(),
            "SubmitGatewayPrompt".to_owned(),
            "ListChannels".to_owned(),
            "SetChannelEnabled".to_owned(),
            "TestChannel".to_owned(),
            "SubmitChannelIngress".to_owned(),
            "ListChannelBindings".to_owned(),
            "ApproveChannelBinding".to_owned(),
            "RejectChannelBinding".to_owned(),
            "ResetChannelBinding".to_owned(),
            "RebindChannelThread".to_owned(),
            "ListChannelBindingDecisions".to_owned(),
            "ListChannelIngressDiagnostics".to_owned(),
            "ListChannelThreadBindings".to_owned(),
            "ListChannelDeliveryAttempts".to_owned(),
            "TickChannelDelivery".to_owned(),
            "ListCompatibility".to_owned(),
            "CreateStewardshipGoal".to_owned(),
            "ListStewardshipGoals".to_owned(),
            "GetStewardshipGoal".to_owned(),
            "CloseStewardshipGoal".to_owned(),
            "CreateFollowUp".to_owned(),
            "ListFollowUps".to_owned(),
            "GetFollowUp".to_owned(),
            "CancelFollowUp".to_owned(),
            "ExplainFollowUp".to_owned(),
            "CreateWatchTrigger".to_owned(),
            "ListWatchTriggers".to_owned(),
            "CreateScheduleIntent".to_owned(),
            "ListScheduleIntents".to_owned(),
            "GetScheduleIntent".to_owned(),
            "CancelScheduleIntent".to_owned(),
            "ActivateScheduleIntent".to_owned(),
            "PauseRecurringTrigger".to_owned(),
            "ResumeRecurringTrigger".to_owned(),
            "CancelRecurringTrigger".to_owned(),
            "EvaluateFollowUpTriggers".to_owned(),
            "ExecuteScheduledAutomationRuns".to_owned(),
            "ListScheduledAutomationRuns".to_owned(),
            "ManualResumeFollowUp".to_owned(),
            "ListGoalMemoryLinks".to_owned(),
            "SetAutonomyLevel".to_owned(),
            "GetAutonomyLevel".to_owned(),
            "GrantDelegationScope".to_owned(),
            "ListDelegationScopes".to_owned(),
            "RevokeDelegationScope".to_owned(),
            "DecideAutonomy".to_owned(),
            "ListAutonomyAuditEvents".to_owned(),
            "GetProviderStatus".to_owned(),
            "ListModels".to_owned(),
            "SwitchModel".to_owned(),
            "StartSession".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
            "InterruptSession".to_owned(),
            "ResumeSession".to_owned(),
            "RespondApproval".to_owned(),
            "ListRememberedApprovals".to_owned(),
            "RevokeRememberedApproval".to_owned(),
            "ListProfileFacts".to_owned(),
            "GetProfileFact".to_owned(),
            "ExplainProfileFact".to_owned(),
            "DisableProfileFact".to_owned(),
            "ResetProfileFacts".to_owned(),
            "ListSkillCandidates".to_owned(),
            "GetSkillCandidate".to_owned(),
            "ReviewSkillCandidate".to_owned(),
            "ImportSkillCandidate".to_owned(),
            "ImportSkillPackage".to_owned(),
            "ExportSkillPackage".to_owned(),
            "ListSkillRegistryEntries".to_owned(),
            "ActivateSkillVersion".to_owned(),
            "DisableSkillRegistryEntry".to_owned(),
            "RetireSkillRegistryEntry".to_owned(),
            "RollbackSkillRegistryEntry".to_owned(),
            "ListTasks".to_owned(),
            "GetTask".to_owned(),
            "CancelTask".to_owned(),
            "WatchTaskEvents".to_owned(),
            "GetSessionDiagnostics".to_owned(),
            "GetTaskDiagnostics".to_owned(),
        ]
    );
}
