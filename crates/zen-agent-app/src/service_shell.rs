#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSnapshot {
    pub service_name: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionSnapshot {
    pub service_name: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionShellSnapshot {
    pub service_name: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ServiceShellAppService;

impl ServiceShellAppService {
    pub fn for_phase2_ready() -> Self {
        Self
    }

    pub fn for_phase3_ready() -> Self {
        Self::for_phase4_ready()
    }

    pub fn for_phase4_ready() -> Self {
        Self
    }

    pub fn health(&self) -> HealthSnapshot {
        HealthSnapshot {
            service_name: "zen-agent-service".to_owned(),
            status: "SERVING".to_owned(),
        }
    }

    pub fn version(&self) -> VersionSnapshot {
        VersionSnapshot {
            service_name: "zen-agent-service".to_owned(),
            crate_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_version: "zenagent.control.v1".to_owned(),
            phase: "p5-m5".to_owned(),
        }
    }

    pub fn session_shell(&self) -> SessionShellSnapshot {
        SessionShellSnapshot {
            service_name: "zen-agent-service".to_owned(),
            phase: "p5-m5".to_owned(),
            session_store_ready: true,
            supported_rpcs: vec![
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
                "PreviewSchedule".to_owned(),
                "ApproveScheduleIntent".to_owned(),
                "CancelScheduleIntent".to_owned(),
                "RejectScheduleIntent".to_owned(),
                "ActivateScheduleIntent".to_owned(),
                "PauseRecurringTrigger".to_owned(),
                "ResumeRecurringTrigger".to_owned(),
                "CancelRecurringTrigger".to_owned(),
                "ListUpcomingSchedules".to_owned(),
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
                "ValidateSessionResourcePath".to_owned(),
                "GetSession".to_owned(),
                "SubmitPrompt".to_owned(),
                "GetSessionTranscript".to_owned(),
                "WatchSessionEvents".to_owned(),
                "InterruptSession".to_owned(),
                "CancelTurn".to_owned(),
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
                "ListTaskGraphs".to_owned(),
                "GetTaskGraph".to_owned(),
                "CreateDelegatedTaskPlan".to_owned(),
                "ReviewDelegatedTaskPlan".to_owned(),
                "CancelChildTask".to_owned(),
                "CancelTaskGraph".to_owned(),
                "ResumeParentFromTaskGraph".to_owned(),
                "WatchTaskEvents".to_owned(),
                "ListKnowledgeBackends".to_owned(),
                "InspectKnowledgeBackend".to_owned(),
                "CheckKnowledgeBackend".to_owned(),
                "SearchKnowledge".to_owned(),
                "GetSessionDiagnostics".to_owned(),
                "GetTaskDiagnostics".to_owned(),
            ],
        }
    }
}
