use zen_agent_domain::{
    ApprovalMode, ApprovalScope, BackendKind, ElevatedOperationKind, ExecutionMode,
    ExecutionOrigin, ProcessOperationKind, RiskAssessment, RiskClass,
};

fn supervised_rule(class: RiskClass) -> ApprovalMode {
    match class {
        RiskClass::Read => ApprovalMode::Allow,
        RiskClass::WorkspaceWrite | RiskClass::ProcessExecute => ApprovalMode::Approve,
        RiskClass::Network
        | RiskClass::Install
        | RiskClass::Destructive
        | RiskClass::HostElevation => ApprovalMode::ApproveOnce,
        RiskClass::CredentialAccess => ApprovalMode::Deny,
    }
}

#[test]
fn m1_security_enums_have_stable_wire_values() {
    assert_eq!(RiskClass::CredentialAccess.as_str(), "credential_access");
    assert_eq!(ApprovalMode::ApproveOnce.as_str(), "approve_once");
    assert_eq!(ApprovalScope::ExactRule.as_str(), "exact_rule");
    assert_eq!(ExecutionOrigin::McpStdio.as_str(), "mcp_stdio");
    assert_eq!(BackendKind::WindowsNative.as_str(), "windows_native");
    assert_eq!(
        BackendKind::BrokeredInProcess.as_str(),
        "brokered_in_process"
    );
    assert_eq!(BackendKind::RemoteEgress.as_str(), "remote_egress");
    assert_eq!(ExecutionMode::ProcessSession.as_str(), "process_session");
    assert_eq!(
        ProcessOperationKind::ReadonlyGitQuery.as_str(),
        "readonly_git_query"
    );
    assert_eq!(
        ElevatedOperationKind::PrepullSandboxImage.as_str(),
        "prepull_sandbox_image"
    );
}

#[test]
fn every_security_enum_variant_has_the_frozen_wire_value() {
    let risks = [
        (RiskClass::Read, "read"),
        (RiskClass::WorkspaceWrite, "workspace_write"),
        (RiskClass::ProcessExecute, "process_execute"),
        (RiskClass::Network, "network"),
        (RiskClass::Install, "install"),
        (RiskClass::Destructive, "destructive"),
        (RiskClass::CredentialAccess, "credential_access"),
        (RiskClass::HostElevation, "host_elevation"),
    ];
    let modes = [
        (ApprovalMode::Allow, "allow"),
        (ApprovalMode::Approve, "approve"),
        (ApprovalMode::ApproveOnce, "approve_once"),
        (ApprovalMode::Deny, "deny"),
    ];
    let scopes = [
        (ApprovalScope::Once, "once"),
        (ApprovalScope::Session, "session"),
        (ApprovalScope::ExactRule, "exact_rule"),
    ];
    let origins = [
        (ExecutionOrigin::LocalInteractive, "local_interactive"),
        (ExecutionOrigin::Acp, "acp"),
        (ExecutionOrigin::Channel, "channel"),
        (ExecutionOrigin::Scheduler, "scheduler"),
        (ExecutionOrigin::LocalExecutable, "local_executable"),
        (ExecutionOrigin::McpStdio, "mcp_stdio"),
        (ExecutionOrigin::RemoteHttp, "remote_http"),
        (ExecutionOrigin::RemoteSse, "remote_sse"),
    ];
    let backends = [
        (BackendKind::BrokeredInProcess, "brokered_in_process"),
        (BackendKind::RemoteEgress, "remote_egress"),
        (BackendKind::Docker, "docker"),
        (BackendKind::WindowsNative, "windows_native"),
        (BackendKind::LinuxNative, "linux_native"),
        (BackendKind::HostElevated, "host_elevated"),
    ];
    let execution_modes = [
        (ExecutionMode::OneShot, "one_shot"),
        (ExecutionMode::ProcessSession, "process_session"),
    ];
    let process_operations = [
        (ProcessOperationKind::OpaqueShell, "opaque_shell"),
        (
            ProcessOperationKind::LocalSkillExecutable,
            "local_skill_executable",
        ),
        (
            ProcessOperationKind::LocalPluginExecutable,
            "local_plugin_executable",
        ),
        (ProcessOperationKind::McpStdioServer, "mcp_stdio_server"),
        (
            ProcessOperationKind::ManagedRuntimeVersionProbe,
            "managed_runtime_version_probe",
        ),
        (ProcessOperationKind::ReadonlyGitQuery, "readonly_git_query"),
        (
            ProcessOperationKind::ConstrainedSnapshotBuild,
            "constrained_snapshot_build",
        ),
        (
            ProcessOperationKind::ConstrainedSnapshotTest,
            "constrained_snapshot_test",
        ),
        (ProcessOperationKind::FixedProgram, "fixed_program"),
    ];
    let elevated_operations = [
        (
            ElevatedOperationKind::PrepullSandboxImage,
            "prepull_sandbox_image",
        ),
        (
            ElevatedOperationKind::InstallSandboxPrerequisite,
            "install_sandbox_prerequisite",
        ),
        (
            ElevatedOperationKind::RepairSandboxState,
            "repair_sandbox_state",
        ),
    ];

    for (value, expected) in risks {
        assert_eq!(value.as_str(), expected);
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            format!("\"{expected}\"")
        );
    }
    for (value, expected) in modes {
        assert_eq!(value.as_str(), expected);
    }
    for (value, expected) in scopes {
        assert_eq!(value.as_str(), expected);
    }
    for (value, expected) in origins {
        assert_eq!(value.as_str(), expected);
    }
    for (value, expected) in backends {
        assert_eq!(value.as_str(), expected);
    }
    for (value, expected) in execution_modes {
        assert_eq!(value.as_str(), expected);
    }
    for (value, expected) in process_operations {
        assert_eq!(value.as_str(), expected);
    }
    for (value, expected) in elevated_operations {
        assert_eq!(value.as_str(), expected);
    }
}

#[test]
fn risk_composition_uses_explicit_decision_precedence() {
    let assessment = RiskAssessment::new(
        [
            RiskClass::Read,
            RiskClass::Network,
            RiskClass::WorkspaceWrite,
        ],
        [
            "sandbox.network_requested",
            "sandbox.workspace_write_requested",
        ],
    )
    .expect("valid assessment");
    assert_eq!(assessment.classes().len(), 3);
    assert_eq!(
        assessment.resolve(supervised_rule),
        ApprovalMode::ApproveOnce
    );

    let denied = RiskAssessment::new(
        [RiskClass::CredentialAccess, RiskClass::HostElevation],
        ["sandbox.credential_and_elevation"],
    )
    .expect("valid assessment");
    assert_eq!(denied.resolve(supervised_rule), ApprovalMode::Deny);
    assert!(RiskAssessment::new(Vec::<RiskClass>::new(), ["sandbox.empty"]).is_err());
}

#[test]
fn risk_assessment_deduplicates_and_validates_reason_codes() {
    let assessment = RiskAssessment::new(
        [RiskClass::Read, RiskClass::Read],
        ["sandbox.z", "sandbox.a", "sandbox.a"],
    )
    .unwrap();
    assert_eq!(assessment.classes().len(), 1);
    assert_eq!(assessment.reason_codes(), &["sandbox.a", "sandbox.z"]);

    assert!(RiskAssessment::new([RiskClass::Read], [""]).is_err());
    assert!(RiskAssessment::new([RiskClass::Read], [" sandbox.read "]).is_err());
    assert!(RiskAssessment::new([RiskClass::Read], ["sandbox.\nread"]).is_err());
    assert!(RiskAssessment::new([RiskClass::Read], ["x".repeat(129)]).is_err());
}

#[test]
fn approval_mode_bounds_legal_scopes() {
    assert_eq!(
        ApprovalMode::Approve.legal_scopes(),
        &[
            ApprovalScope::Once,
            ApprovalScope::Session,
            ApprovalScope::ExactRule
        ]
    );
    assert_eq!(
        ApprovalMode::ApproveOnce.legal_scopes(),
        &[ApprovalScope::Once]
    );
    assert!(ApprovalMode::Deny.legal_scopes().is_empty());
}

#[test]
fn restrictive_join_is_exhaustive_commutative_and_associative() {
    let modes = [
        ApprovalMode::Allow,
        ApprovalMode::Approve,
        ApprovalMode::ApproveOnce,
        ApprovalMode::Deny,
    ];
    for left in modes {
        for right in modes {
            assert_eq!(left.restrictive_join(right), right.restrictive_join(left));
            for third in modes {
                assert_eq!(
                    left.restrictive_join(right).restrictive_join(third),
                    left.restrictive_join(right.restrictive_join(third))
                );
            }
        }
    }
    for mode in modes {
        assert_eq!(
            mode.restrictive_join(ApprovalMode::Deny),
            ApprovalMode::Deny
        );
    }
}

#[test]
fn risk_resolution_is_independent_of_class_insertion_order() {
    let forward = RiskAssessment::new(
        [
            RiskClass::Read,
            RiskClass::WorkspaceWrite,
            RiskClass::Network,
            RiskClass::CredentialAccess,
        ],
        ["sandbox.mixed"],
    )
    .unwrap();
    let reverse = RiskAssessment::new(
        [
            RiskClass::CredentialAccess,
            RiskClass::Network,
            RiskClass::WorkspaceWrite,
            RiskClass::Read,
        ],
        ["sandbox.mixed"],
    )
    .unwrap();
    assert_eq!(forward.classes(), reverse.classes());
    assert_eq!(forward.resolve(supervised_rule), ApprovalMode::Deny);
    assert_eq!(reverse.resolve(supervised_rule), ApprovalMode::Deny);
}

#[test]
fn persisted_risk_assessment_cannot_bypass_constructor_validation() {
    assert!(serde_json::from_value::<RiskAssessment>(serde_json::json!({
        "classes": [],
        "reason_codes": ["sandbox.empty"]
    }))
    .is_err());
    assert!(serde_json::from_value::<RiskAssessment>(serde_json::json!({
        "classes": ["read"],
        "reason_codes": [" sandbox.read "]
    }))
    .is_err());
}
