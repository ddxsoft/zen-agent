//! Phase 0 probe for the proposed zen-personal workspace_write/session grant.
//!
//! This test intentionally uses only the public domain API. It proves that the
//! existing `GrantScope`/`GrantCoverageRequest` types can express a bounded
//! BrokeredInProcess workspace-write session grant before any production code is
//! changed.

use std::collections::BTreeSet;

use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, EnvironmentPolicy, GrantCoverage,
    GrantCoverageRequest, GrantScope, GrantScopeInput, NetworkMode, ResourceBinding,
    ResourceIdentity, ResourceLimits, RiskClass, SecurityDigest,
};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn ttl() -> ApprovalTtlPolicy {
    ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap()
}

fn workspace_root() -> ResourceBinding {
    let path = std::env::temp_dir().join("zen-agent-phase0-probe-workspace");
    std::fs::create_dir_all(&path).unwrap();
    ResourceBinding::new(
        path.to_string_lossy().into_owned(),
        ResourceIdentity::linux(1, 1, 1, 1, None).unwrap(),
    )
    .unwrap()
}

fn limits() -> ResourceLimits {
    ResourceLimits::new(
        2000,
        4 * 1024 * 1024 * 1024,
        256,
        512 * 1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        60_000,
        1024 * 1024,
        1024 * 1024,
    )
    .unwrap()
}

fn grant(now: OffsetDateTime) -> GrantScope {
    GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: "personal-workspace-session-v1".to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some("session-1".to_owned()),
            workspace_id: "workspace-1".to_owned(),
            allowed_tool_family: "native.fs.write".to_owned(),
            allowed_tool_family_digest: digest('a'),
            process_operation: None,
            process_executable: None,
            process_contract_digest: None,
            allowed_risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
            approval_ceiling: ApprovalMode::Approve,
            backend: BackendKind::BrokeredInProcess,
            backend_trust_revision: "personal-workspace-v1".to_owned(),
            authorization_root: workspace_root(),
            mount_ceiling: vec![],
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::empty(),
            resource_ceiling: limits(),
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at: now + Duration::hours(1),
        },
        now,
        &ttl(),
    )
    .unwrap()
}

fn coverage(grant: &GrantScope, _now: OffsetDateTime) -> GrantCoverageRequest {
    GrantCoverageRequest {
        presented_grant_scope_digest: grant.grant_scope_digest().clone(),
        schema_revision: 1,
        policy_revision: "personal-workspace-session-v1".to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some("session-1".to_owned()),
        workspace_id: "workspace-1".to_owned(),
        allowed_tool_family: "native.fs.write".to_owned(),
        allowed_tool_family_digest: digest('a'),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
        resolved_decision: ApprovalMode::Approve,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: "personal-workspace-v1".to_owned(),
        authorization_root: workspace_root(),
        requested_mounts: vec![],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources: limits(),
        brokered_writeback: false,
        normalized_action_digest: None,
    }
}

#[test]
fn workspace_write_session_grant_covers_a_second_write() {
    let now = OffsetDateTime::now_utc();
    let grant = grant(now);
    let covered = coverage(&grant, now);
    assert_eq!(grant.scope(), ApprovalScope::Session);
    assert_eq!(grant.covers(&covered, now, false), GrantCoverage::Covered);
}

#[test]
fn workspace_write_session_grant_rejects_widened_or_substituted_coverage() {
    let now = OffsetDateTime::now_utc();
    let grant = grant(now);

    let mut different_workspace = coverage(&grant, now);
    different_workspace.workspace_id = "workspace-2".to_owned();
    assert_ne!(
        grant.covers(&different_workspace, now, false),
        GrantCoverage::Covered
    );

    let mut extra_risk = coverage(&grant, now);
    extra_risk.risk_classes.insert(RiskClass::Network);
    assert_ne!(
        grant.covers(&extra_risk, now, false),
        GrantCoverage::Covered
    );

    let mut wrong_digest = coverage(&grant, now);
    wrong_digest.presented_grant_scope_digest = digest('b');
    assert_ne!(
        grant.covers(&wrong_digest, now, false),
        GrantCoverage::Covered
    );

    let mut changed_policy = coverage(&grant, now);
    changed_policy.policy_revision = "policy-tool-workspace-session-v2".to_owned();
    assert_ne!(
        grant.covers(&changed_policy, now, false),
        GrantCoverage::Covered
    );
}

#[test]
fn workspace_write_session_grant_requires_approve_ceiling_and_rejects_allow() {
    let now = OffsetDateTime::now_utc();
    let mut input = GrantScopeInput {
        schema_revision: 1,
        policy_revision: "personal-workspace-session-v1".to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some("session-1".to_owned()),
        workspace_id: "workspace-1".to_owned(),
        allowed_tool_family: "native.fs.write".to_owned(),
        allowed_tool_family_digest: digest('a'),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        allowed_risk_classes: BTreeSet::from([RiskClass::WorkspaceWrite]),
        approval_ceiling: ApprovalMode::Allow,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: "personal-workspace-v1".to_owned(),
        authorization_root: workspace_root(),
        mount_ceiling: vec![],
        network_ceiling: NetworkMode::None,
        environment_ceiling: EnvironmentPolicy::empty(),
        resource_ceiling: limits(),
        brokered_writeback: false,
        normalized_action_digest: None,
        expires_at: now + Duration::hours(1),
    };
    let error = GrantScope::new(input.clone(), now, &ttl())
        .expect_err("allow ceiling must not create a reusable grant");
    assert!(error.to_string().contains("approve ceiling"));

    input.approval_ceiling = ApprovalMode::Approve;
    input
        .allowed_risk_classes
        .insert(RiskClass::CredentialAccess);
    let error =
        GrantScope::new(input, now, &ttl()).expect_err("credential access must remain once-only");
    assert!(error.to_string().contains("high-risk"));
}

#[test]
fn workspace_write_session_grant_digest_is_stable_across_creation_time() {
    let now = OffsetDateTime::now_utc();
    let first = grant(now);
    let second = grant(now + Duration::minutes(5));
    // Expiry is validated separately and is deliberately excluded from the
    // grant-scope digest, so a later admission can query the same grant.
    assert_eq!(
        first.grant_scope_digest(),
        second.grant_scope_digest(),
        "grant scope digest must not depend on creation time"
    );
}
