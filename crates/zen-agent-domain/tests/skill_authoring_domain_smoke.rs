use zen_agent_domain::{
    SkillAuthoringDiagnosticIssue, SkillAuthoringDiagnosticReasonCode,
    SkillAuthoringDiagnosticSeverity, SkillAuthoringDiagnosticStatus, SkillAuthoringDiagnostics,
};

#[test]
fn skill_authoring_reason_codes_are_stable() {
    let cases = [
        (
            SkillAuthoringDiagnosticReasonCode::SkillMdMissing,
            "skill.authoring.skill_md.missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::SkillMdFrontmatterInvalid,
            "skill.authoring.skill_md.frontmatter_invalid",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::SkillMetadataMissing,
            "skill.authoring.metadata.missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::SkillStableNameInvalid,
            "skill.authoring.metadata.stable_name_invalid",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::SkillDescriptionMissing,
            "skill.authoring.metadata.description_missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::SkillLifecycleStateInvalid,
            "skill.authoring.lifecycle.invalid",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::SkillAttachabilityUnclear,
            "skill.authoring.attachability.unclear",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::LinkedFileUnsafe,
            "skill.authoring.linked_file.unsafe",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::LinkedFileOversized,
            "skill.authoring.linked_file.oversized",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ScriptFilePresent,
            "skill.authoring.linked_file.script_present",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableManifestInvalid,
            "skill.authoring.executable.manifest_invalid",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableManifestMissingToolMetadata,
            "skill.authoring.executable.manifest_missing_tool_metadata",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableEntrypointInvalid,
            "skill.authoring.executable.entrypoint_invalid",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableEnvValuePresent,
            "skill.authoring.executable.env_value_present",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableSecretValuePresent,
            "skill.authoring.executable.secret_value_present",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableSandboxMissing,
            "skill.authoring.executable.sandbox_missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableApprovalHintMissing,
            "skill.authoring.executable.approval_hint_missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableMaxResultBytesMissing,
            "skill.authoring.executable.max_result_bytes_missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableCompactionRuleMissing,
            "skill.authoring.executable.compaction_rule_missing",
        ),
        (
            SkillAuthoringDiagnosticReasonCode::ExecutableTrustPolicyMissing,
            "skill.authoring.executable.trust_policy_missing",
        ),
    ];

    for (reason_code, expected) in cases {
        assert_eq!(reason_code.as_str(), expected);
    }
}

#[test]
fn skill_authoring_status_values_are_stable() {
    assert_eq!(SkillAuthoringDiagnosticStatus::Clean.as_str(), "clean");
    assert_eq!(
        SkillAuthoringDiagnosticStatus::Warnings.as_str(),
        "warnings"
    );
    assert_eq!(SkillAuthoringDiagnosticStatus::Blocked.as_str(), "blocked");
    assert_eq!(SkillAuthoringDiagnosticSeverity::Info.as_str(), "info");
    assert_eq!(
        SkillAuthoringDiagnosticSeverity::Warning.as_str(),
        "warning"
    );
    assert_eq!(SkillAuthoringDiagnosticSeverity::Error.as_str(), "error");
}

#[test]
fn skill_authoring_diagnostics_round_trip_through_json() {
    let diagnostics = SkillAuthoringDiagnostics::new(
        "skill.example",
        "skills/example",
        vec![SkillAuthoringDiagnosticIssue {
            severity: SkillAuthoringDiagnosticSeverity::Warning,
            reason_code: SkillAuthoringDiagnosticReasonCode::ScriptFilePresent,
            source: Some("scripts/setup.ps1".to_owned()),
            message: "Script file is present.".to_owned(),
            next_action: "Review the script before attaching the skill.".to_owned(),
        }],
    );

    let encoded = serde_json::to_string(&diagnostics).expect("encode");
    let decoded: SkillAuthoringDiagnostics = serde_json::from_str(&encoded).expect("decode");

    assert_eq!(decoded, diagnostics);
    assert_eq!(decoded.status, SkillAuthoringDiagnosticStatus::Warnings);
}

#[test]
fn skill_authoring_status_is_derived_from_issue_severity() {
    assert_eq!(
        SkillAuthoringDiagnostics::status_for_issues(&[]),
        SkillAuthoringDiagnosticStatus::Clean
    );

    let warning = SkillAuthoringDiagnosticIssue {
        severity: SkillAuthoringDiagnosticSeverity::Warning,
        reason_code: SkillAuthoringDiagnosticReasonCode::ScriptFilePresent,
        source: None,
        message: "Script file is present.".to_owned(),
        next_action: "Review the script.".to_owned(),
    };
    assert_eq!(
        SkillAuthoringDiagnostics::status_for_issues(std::slice::from_ref(&warning)),
        SkillAuthoringDiagnosticStatus::Warnings
    );

    let error = SkillAuthoringDiagnosticIssue {
        severity: SkillAuthoringDiagnosticSeverity::Error,
        reason_code: SkillAuthoringDiagnosticReasonCode::SkillMdMissing,
        source: None,
        message: "SKILL.md is missing.".to_owned(),
        next_action: "Add SKILL.md.".to_owned(),
    };
    assert_eq!(
        SkillAuthoringDiagnostics::status_for_issues(&[warning, error]),
        SkillAuthoringDiagnosticStatus::Blocked
    );
}
