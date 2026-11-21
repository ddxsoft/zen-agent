use std::collections::BTreeSet;

use zen_agent_domain::{
    evaluate_role_risk_scope_matrix, ApprovalMatrixVerdict, ApprovalMode, ApprovalScope,
    ApprovalSemantics, ApprovalSubjectRole, ApproverAuthorityLevel, ApproverRoute, BackendKind,
    McpToolRiskClass, PolicyDecision, PolicyDecisionOutcome, RiskClass, ToolApprovalMode,
    ToolRiskClass,
};

#[test]
fn five_orthogonal_dimensions_and_legacy_new_semantic_mapping_preserve_invariants() {
    // 1. Legacy ToolApprovalMode -> orthogonal (PolicyDecisionOutcome, Option<ApprovalScope>, ApproverAuthorityLevel)
    let allow = ApprovalSemantics::from_tool_approval_mode(
        ToolRiskClass::ReadWorkspace,
        "WORKSPACE_READ",
        ToolApprovalMode::Allow,
    );
    assert_eq!(allow.policy_decision, PolicyDecisionOutcome::Allow);
    assert_eq!(allow.max_scope, None);
    assert_eq!(allow.approver_authority, ApproverAuthorityLevel::None);
    assert_eq!(allow.sandbox_profile_name, "WORKSPACE_READ");

    let session = ApprovalSemantics::from_tool_approval_mode(
        ToolRiskClass::ExecuteProcess,
        "LOCAL_PROCESS",
        ToolApprovalMode::ApproveSession,
    );
    assert_eq!(
        session.policy_decision,
        PolicyDecisionOutcome::RequireApproval
    );
    assert_eq!(session.max_scope, Some(ApprovalScope::Session));
    assert_eq!(
        session.approver_authority,
        ApproverAuthorityLevel::SelfOwner
    );

    let once = ApprovalSemantics::from_tool_approval_mode(
        ToolRiskClass::ExternalMutation,
        "WEB_RETRIEVAL",
        ToolApprovalMode::ApproveOnce,
    );
    assert_eq!(once.policy_decision, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(once.max_scope, Some(ApprovalScope::Once));
    assert_eq!(once.approver_authority, ApproverAuthorityLevel::SelfOwner);

    let maintainer = ApprovalSemantics::from_tool_approval_mode(
        ToolRiskClass::SensitiveShared,
        "WORKSPACE_WRITE",
        ToolApprovalMode::ApproveMaintainer,
    );
    assert_eq!(
        maintainer.policy_decision,
        PolicyDecisionOutcome::RequireApproval
    );
    assert_eq!(maintainer.max_scope, Some(ApprovalScope::Once));
    assert_eq!(
        maintainer.approver_authority,
        ApproverAuthorityLevel::ProjectMaintainer
    );

    // 2. Legacy security ApprovalMode -> orthogonal PolicyDecisionOutcome + legal max scope
    assert_eq!(
        ApprovalSemantics::from_security_mode(
            BTreeSet::from([RiskClass::Read]),
            BackendKind::BrokeredInProcess,
            ApprovalMode::Allow,
        )
        .policy_decision,
        PolicyDecisionOutcome::Allow
    );
    let approve_once = ApprovalSemantics::from_security_mode(
        BTreeSet::from([RiskClass::Network]),
        BackendKind::RemoteEgress,
        ApprovalMode::ApproveOnce,
    );
    assert_eq!(
        approve_once.policy_decision,
        PolicyDecisionOutcome::RequireApproval
    );
    assert_eq!(approve_once.max_scope, Some(ApprovalScope::Once));
    assert_eq!(
        approve_once.approver_authority,
        ApproverAuthorityLevel::SelfOwner
    );

    let denied = ApprovalSemantics::from_security_mode(
        BTreeSet::from([RiskClass::CredentialAccess]),
        BackendKind::BrokeredInProcess,
        ApprovalMode::Deny,
    );
    assert_eq!(denied.policy_decision, PolicyDecisionOutcome::Deny);
    assert_eq!(denied.max_scope, None);
    assert_eq!(denied.approver_authority, ApproverAuthorityLevel::None);

    // 3. PolicyDecision::approval_semantics() never lets Allow/RequireApproval override Deny
    let mut denied_with_mode = PolicyDecision::deny("repository.publish_branch", "policy.tool_denied");
    denied_with_mode.risk_class = Some(ToolRiskClass::SensitiveShared);
    denied_with_mode.approval_mode = Some(ToolApprovalMode::ApproveMaintainer);
    let resolved = denied_with_mode
        .approval_semantics()
        .expect("denied semantics");
    assert_eq!(resolved.policy_decision, PolicyDecisionOutcome::Deny);
    assert_eq!(resolved.max_scope, None);
    assert_eq!(resolved.approver_authority, ApproverAuthorityLevel::None);
}

#[test]
fn deny_overrides_allow_and_unknown_values_fail_closed() {
    // PolicyDecisionOutcome restrictive join: Deny > RequireApproval > Allow
    assert_eq!(
        PolicyDecisionOutcome::Allow.restrictive_join(PolicyDecisionOutcome::Deny),
        PolicyDecisionOutcome::Deny
    );
    assert_eq!(
        PolicyDecisionOutcome::Deny.restrictive_join(PolicyDecisionOutcome::Allow),
        PolicyDecisionOutcome::Deny
    );
    assert_eq!(
        PolicyDecisionOutcome::RequireApproval.restrictive_join(PolicyDecisionOutcome::Deny),
        PolicyDecisionOutcome::Deny
    );
    assert_eq!(
        PolicyDecisionOutcome::Allow.restrictive_join(PolicyDecisionOutcome::RequireApproval),
        PolicyDecisionOutcome::RequireApproval
    );

    // Canonical parsers fail closed on unknown / untrimmed / uppercase values
    for bad in ["", "unknown", "ALLOW", " allow", "super_admin", "wildcard"] {
        assert!(RiskClass::parse_canonical(bad).is_err(), "RiskClass accepted {bad:?}");
        assert!(ApprovalMode::parse_canonical(bad).is_err(), "ApprovalMode accepted {bad:?}");
        assert!(ApprovalScope::parse_canonical(bad).is_err(), "ApprovalScope accepted {bad:?}");
        assert!(ToolRiskClass::parse_canonical(bad).is_err(), "ToolRiskClass accepted {bad:?}");
        assert!(ToolApprovalMode::parse_canonical(bad).is_err(), "ToolApprovalMode accepted {bad:?}");
        assert!(McpToolRiskClass::parse_canonical(bad).is_err(), "McpToolRiskClass accepted {bad:?}");
        assert!(ApproverRoute::from_persistence(bad).is_err(), "ApproverRoute accepted {bad:?}");
    }

    // Known values round-trip cleanly
    assert_eq!(
        RiskClass::parse_canonical("credential_access").unwrap(),
        RiskClass::CredentialAccess
    );
    assert_eq!(
        RiskClass::parse_canonical("host_elevation").unwrap(),
        RiskClass::HostElevation
    );
    assert_eq!(
        ToolApprovalMode::parse_canonical("approve_maintainer").unwrap(),
        ToolApprovalMode::ApproveMaintainer
    );
    assert_eq!(
        ApprovalScope::parse_canonical("exact_rule").unwrap(),
        ApprovalScope::ExactRule
    );
}

#[test]
fn role_risk_scope_matrix_enforces_credentials_install_destructive_host_network_and_maintainer() {
    // 1. CredentialAccess and HostElevation are ALWAYS denied regardless of role or scope
    for risk in [RiskClass::CredentialAccess, RiskClass::HostElevation] {
        for role in [
            ApprovalSubjectRole::LocalSingleUser,
            ApprovalSubjectRole::OwnerMember,
            ApprovalSubjectRole::DistinctProjectMaintainer,
            ApprovalSubjectRole::OrgAdmin,
        ] {
            for scope in [
                ApprovalScope::Once,
                ApprovalScope::Session,
                ApprovalScope::ExactRule,
            ] {
                let verdict = evaluate_role_risk_scope_matrix(
                    role,
                    &BTreeSet::from([risk]),
                    Some(ToolRiskClass::ExternalMutation),
                    scope,
                    PolicyDecisionOutcome::RequireApproval,
                    ApproverRoute::SelfApproval,
                );
                assert!(
                    matches!(verdict, ApprovalMatrixVerdict::Deny(_)),
                    "risk={risk:?} role={role:?} scope={scope:?} must be denied, got {verdict:?}"
                );
            }
        }
    }

    // 2. Network, Install, Destructive are strictly Once-only (never Session or ExactRule)
    for risk in [RiskClass::Network, RiskClass::Install, RiskClass::Destructive] {
        assert_eq!(
            evaluate_role_risk_scope_matrix(
                ApprovalSubjectRole::OwnerMember,
                &BTreeSet::from([risk]),
                Some(ToolRiskClass::ExternalMutation),
                ApprovalScope::Once,
                PolicyDecisionOutcome::RequireApproval,
                ApproverRoute::SelfApproval,
            ),
            ApprovalMatrixVerdict::Authorized
        );
        for widened in [ApprovalScope::Session, ApprovalScope::ExactRule] {
            assert!(
                matches!(
                    evaluate_role_risk_scope_matrix(
                        ApprovalSubjectRole::OwnerMember,
                        &BTreeSet::from([risk]),
                        Some(ToolRiskClass::ExternalMutation),
                        widened,
                        PolicyDecisionOutcome::RequireApproval,
                        ApproverRoute::SelfApproval,
                    ),
                    ApprovalMatrixVerdict::Deny(_)
                ),
                "risk={risk:?} must reject widened scope {widened:?}"
            );
        }
    }

    // 3. SensitiveShared / ProjectMaintainer route: ONLY DistinctProjectMaintainer with Once is authorized
    assert_eq!(
        evaluate_role_risk_scope_matrix(
            ApprovalSubjectRole::DistinctProjectMaintainer,
            &BTreeSet::from([RiskClass::Network]),
            Some(ToolRiskClass::SensitiveShared),
            ApprovalScope::Once,
            PolicyDecisionOutcome::RequireApproval,
            ApproverRoute::ProjectMaintainer,
        ),
        ApprovalMatrixVerdict::Authorized
    );
    // Maintainer route cannot widen to Session or ExactRule
    for widened in [ApprovalScope::Session, ApprovalScope::ExactRule] {
        assert!(matches!(
            evaluate_role_risk_scope_matrix(
                ApprovalSubjectRole::DistinctProjectMaintainer,
                &BTreeSet::from([RiskClass::Network]),
                Some(ToolRiskClass::SensitiveShared),
                widened,
                PolicyDecisionOutcome::RequireApproval,
                ApproverRoute::ProjectMaintainer,
            ),
            ApprovalMatrixVerdict::Deny(_)
        ));
    }
    // Cross-role / self-approval / org-admin / other-project maintainer / delegated / disabled ALL denied
    for unauthorized_role in [
        ApprovalSubjectRole::LocalSingleUser,
        ApprovalSubjectRole::OwnerMember,
        ApprovalSubjectRole::NonOwnerMember,
        ApprovalSubjectRole::OwnerDeveloper,
        ApprovalSubjectRole::NonOwnerDeveloper,
        ApprovalSubjectRole::OwnerProjectMaintainer,
        ApprovalSubjectRole::OtherProjectMaintainer,
        ApprovalSubjectRole::OrgAdmin,
        ApprovalSubjectRole::DelegatedActor,
        ApprovalSubjectRole::DisabledUser,
    ] {
        assert!(
            matches!(
                evaluate_role_risk_scope_matrix(
                    unauthorized_role,
                    &BTreeSet::from([RiskClass::WorkspaceWrite]),
                    Some(ToolRiskClass::SensitiveShared),
                    ApprovalScope::Once,
                    PolicyDecisionOutcome::RequireApproval,
                    ApproverRoute::ProjectMaintainer,
                ),
                ApprovalMatrixVerdict::Deny(_)
            ),
            "role={unauthorized_role:?} must NOT approve ProjectMaintainer route"
        );
    }

    // 4. SelfApproval route: non-owner, OrgAdmin, delegated, disabled ALL denied (no cross-role escalation)
    for unauthorized_role in [
        ApprovalSubjectRole::NonOwnerMember,
        ApprovalSubjectRole::NonOwnerDeveloper,
        ApprovalSubjectRole::DistinctProjectMaintainer,
        ApprovalSubjectRole::OtherProjectMaintainer,
        ApprovalSubjectRole::OrgAdmin,
        ApprovalSubjectRole::DelegatedActor,
        ApprovalSubjectRole::DisabledUser,
    ] {
        assert!(
            matches!(
                evaluate_role_risk_scope_matrix(
                    unauthorized_role,
                    &BTreeSet::from([RiskClass::ProcessExecute]),
                    Some(ToolRiskClass::ExecuteProcess),
                    ApprovalScope::Once,
                    PolicyDecisionOutcome::RequireApproval,
                    ApproverRoute::SelfApproval,
                ),
                ApprovalMatrixVerdict::Deny(_)
            ),
            "role={unauthorized_role:?} must NOT approve another owner's SelfApproval route"
        );
    }

    // 5. ExecuteProcess allows Once or Session for Owner, never ExactRule
    assert_eq!(
        evaluate_role_risk_scope_matrix(
            ApprovalSubjectRole::OwnerDeveloper,
            &BTreeSet::from([RiskClass::ProcessExecute]),
            Some(ToolRiskClass::ExecuteProcess),
            ApprovalScope::Session,
            PolicyDecisionOutcome::RequireApproval,
            ApproverRoute::SelfApproval,
        ),
        ApprovalMatrixVerdict::Authorized
    );
    assert!(matches!(
        evaluate_role_risk_scope_matrix(
            ApprovalSubjectRole::OwnerDeveloper,
            &BTreeSet::from([RiskClass::ProcessExecute]),
            Some(ToolRiskClass::ExecuteProcess),
            ApprovalScope::ExactRule,
            PolicyDecisionOutcome::RequireApproval,
            ApproverRoute::SelfApproval,
        ),
        ApprovalMatrixVerdict::Deny(_)
    ));

    // 6. Policy Deny always beats everything, even Read + Owner + Once
    assert!(matches!(
        evaluate_role_risk_scope_matrix(
            ApprovalSubjectRole::OwnerMember,
            &BTreeSet::from([RiskClass::Read]),
            Some(ToolRiskClass::ReadWorkspace),
            ApprovalScope::Once,
            PolicyDecisionOutcome::Deny,
            ApproverRoute::SelfApproval,
        ),
        ApprovalMatrixVerdict::Deny(_)
    ));

    // 7. Empty risk set fails closed
    assert!(matches!(
        evaluate_role_risk_scope_matrix(
            ApprovalSubjectRole::OwnerMember,
            &BTreeSet::new(),
            Some(ToolRiskClass::ReadWorkspace),
            ApprovalScope::Once,
            PolicyDecisionOutcome::RequireApproval,
            ApproverRoute::SelfApproval,
        ),
        ApprovalMatrixVerdict::Deny(_)
    ));
}
