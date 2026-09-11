use std::collections::BTreeSet;

use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, EnvironmentPolicy, GrantCoverage,
    GrantCoverageRequest, GrantScope, GrantScopeInput, MountAccess, MountRule, NetworkMode,
    ProcessOperationKind, ResourceBinding, ResourceIdentity, ResourceLimits, RiskClass,
    SecurityDigest, DEFAULT_APPROVAL_REQUEST_TTL_SECONDS, MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    MAX_SESSION_GRANT_TTL_SECONDS,
};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn snapshot(path: &str, fill: char) -> ResourceBinding {
    ResourceBinding::new(path, ResourceIdentity::snapshot(digest(fill)).unwrap()).unwrap()
}

fn limits() -> ResourceLimits {
    ResourceLimits::bounded_defaults()
}

fn readonly_root_mount() -> MountRule {
    MountRule::new(
        snapshot("/workspace", 'a'),
        "/workspace",
        MountAccess::ReadOnly,
        None,
        None,
    )
    .unwrap()
}

fn workspace_grant_input(now: OffsetDateTime) -> GrantScopeInput {
    GrantScopeInput {
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some("session-1".to_owned()),
        workspace_id: "workspace-1".to_owned(),
        allowed_tool_family: "workspace.edit".to_owned(),
        allowed_tool_family_digest: digest('b'),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        allowed_risk_classes: BTreeSet::from([RiskClass::Read, RiskClass::WorkspaceWrite]),
        approval_ceiling: ApprovalMode::Approve,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: "broker-v1".to_owned(),
        authorization_root: snapshot("/workspace", 'a'),
        mount_ceiling: vec![MountRule::new(
            snapshot("/workspace", 'a'),
            "/workspace",
            MountAccess::ReadWrite,
            Some(64 * 1024 * 1024),
            Some(10_000),
        )
        .unwrap()],
        network_ceiling: NetworkMode::None,
        environment_ceiling: EnvironmentPolicy::new(["PATH".to_owned()], []).unwrap(),
        resource_ceiling: limits(),
        brokered_writeback: false,
        normalized_action_digest: None,
        expires_at: now + Duration::seconds(MAX_SESSION_GRANT_TTL_SECONDS as i64),
    }
}

fn coverage_from(input: &GrantScopeInput, presented: SecurityDigest) -> GrantCoverageRequest {
    GrantCoverageRequest {
        presented_grant_scope_digest: presented,
        schema_revision: input.schema_revision,
        policy_revision: input.policy_revision.clone(),
        scope: input.scope,
        session_id: input.session_id.clone(),
        workspace_id: input.workspace_id.clone(),
        allowed_tool_family: input.allowed_tool_family.clone(),
        allowed_tool_family_digest: input.allowed_tool_family_digest.clone(),
        process_operation: input.process_operation,
        process_executable: input.process_executable.clone(),
        process_contract_digest: input.process_contract_digest.clone(),
        risk_classes: input.allowed_risk_classes.clone(),
        resolved_decision: input.approval_ceiling,
        backend: input.backend,
        backend_trust_revision: input.backend_trust_revision.clone(),
        authorization_root: input.authorization_root.clone(),
        requested_mounts: input.mount_ceiling.clone(),
        network: input.network_ceiling,
        environment: input.environment_ceiling.clone(),
        resources: input.resource_ceiling.clone(),
        brokered_writeback: input.brokered_writeback,
        normalized_action_digest: input.normalized_action_digest.clone(),
    }
}

#[test]
fn ttl_hard_ceilings_are_frozen_and_operator_can_only_shorten() {
    assert_eq!(DEFAULT_APPROVAL_REQUEST_TTL_SECONDS, 600);
    assert_eq!(MAX_SESSION_GRANT_TTL_SECONDS, 28_800);
    assert_eq!(MAX_EXACT_RULE_GRANT_TTL_SECONDS, 86_400);
    assert!(ApprovalTtlPolicy::new(601, 28_800, 86_400).is_err());
    assert!(ApprovalTtlPolicy::new(600, 28_801, 86_400).is_err());
    assert!(ApprovalTtlPolicy::new(600, 28_800, 86_401).is_err());
    assert!(ApprovalTtlPolicy::new(0, 1, 1).is_err());
    let tightened = ApprovalTtlPolicy::new(300, 3600, 7200).unwrap();
    assert_eq!(tightened.max_grant_ttl_seconds(ApprovalScope::Once), None);
    assert_eq!(
        tightened.max_grant_ttl_seconds(ApprovalScope::Session),
        Some(3600)
    );
}

#[test]
fn reusable_grant_digest_is_deterministic_and_once_is_rejected() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let mut first_input = workspace_grant_input(now);
    first_input.mount_ceiling.push(
        MountRule::new(
            snapshot("/workspace/src", 'c'),
            "/workspace/src",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap(),
    );
    let first = GrantScope::new(first_input, now, &policy).unwrap();
    let mut reordered = workspace_grant_input(now);
    reordered.allowed_risk_classes = [RiskClass::WorkspaceWrite, RiskClass::Read]
        .into_iter()
        .collect();
    reordered.mount_ceiling.insert(
        0,
        MountRule::new(
            snapshot("/workspace/src", 'c'),
            "/workspace/src",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap(),
    );
    let second = GrantScope::new(reordered, now, &policy).unwrap();
    assert_eq!(first.grant_scope_digest(), second.grant_scope_digest());

    let mut duplicate_target = workspace_grant_input(now);
    duplicate_target.mount_ceiling.push(
        MountRule::new(
            snapshot("/workspace/other", 'd'),
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )
        .unwrap(),
    );
    assert!(GrantScope::new(duplicate_target, now, &policy).is_err());

    let mut once = workspace_grant_input(now);
    once.scope = ApprovalScope::Once;
    once.session_id = None;
    assert!(GrantScope::new(once, now, &policy).is_err());
}

#[test]
fn coverage_requires_digest_identity_and_monotone_authority() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let input = workspace_grant_input(now);
    let grant = GrantScope::new(input.clone(), now, &policy).unwrap();

    let mut narrower = coverage_from(&input, grant.grant_scope_digest().clone());
    narrower.risk_classes = BTreeSet::from([RiskClass::Read]);
    narrower.environment = EnvironmentPolicy::empty();
    narrower.requested_mounts = vec![readonly_root_mount()];
    narrower.resources = ResourceLimits::new(
        500,
        256 * 1024 * 1024,
        16,
        32 * 1024 * 1024,
        32 * 1024 * 1024,
        256 * 1024 * 1024,
        32 * 1024 * 1024,
        60_000,
        512 * 1024,
        32_768,
    )
    .unwrap();
    assert_eq!(grant.covers(&narrower, now, false), GrantCoverage::Covered);

    let mut wrong_digest = coverage_from(&input, digest('f'));
    assert_eq!(
        grant.covers(&wrong_digest, now, false),
        GrantCoverage::DigestMismatch
    );
    wrong_digest.presented_grant_scope_digest = grant.grant_scope_digest().clone();
    wrong_digest.policy_revision = "policy-v2".to_owned();
    assert_eq!(
        grant.covers(&wrong_digest, now, false),
        GrantCoverage::StructuredScopeMismatch
    );

    let mut widened = coverage_from(&input, grant.grant_scope_digest().clone());
    widened.risk_classes.insert(RiskClass::Network);
    assert_eq!(
        grant.covers(&widened, now, false),
        GrantCoverage::AuthorityWidening
    );
}

#[test]
fn expiry_and_revocation_are_checked_independently_before_digest() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let input = workspace_grant_input(now);
    let grant = GrantScope::new(input.clone(), now, &policy).unwrap();
    let request = coverage_from(&input, digest('f'));
    assert_eq!(
        grant.covers(
            &request,
            now + Duration::seconds(MAX_SESSION_GRANT_TTL_SECONDS as i64),
            false
        ),
        GrantCoverage::Expired
    );
    assert_eq!(grant.covers(&request, now, true), GrantCoverage::Revoked);
}

#[test]
fn session_and_exact_rule_expiry_boundaries_are_enforced() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    assert!(GrantScope::new(workspace_grant_input(now), now, &policy).is_ok());
    let mut too_long = workspace_grant_input(now);
    too_long.expires_at = now + Duration::seconds(28_801);
    assert!(GrantScope::new(too_long, now, &policy).is_err());

    let mut exact = workspace_grant_input(now);
    exact.scope = ApprovalScope::ExactRule;
    exact.session_id = None;
    exact.backend = BackendKind::Docker;
    exact.allowed_tool_family = "git.query".to_owned();
    exact.process_operation = Some(ProcessOperationKind::ReadonlyGitQuery);
    exact.process_executable = Some(snapshot("/usr/bin/git", 'c'));
    exact.process_contract_digest = Some(digest('d'));
    exact.allowed_risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
    exact.mount_ceiling = vec![readonly_root_mount()];
    exact.normalized_action_digest = Some(digest('e'));
    exact.expires_at = now + Duration::seconds(86_400);
    assert!(GrantScope::new(exact.clone(), now, &policy).is_ok());
    exact.expires_at = now + Duration::seconds(86_401);
    assert!(GrantScope::new(exact, now, &policy).is_err());
}

#[test]
fn high_risk_and_open_process_operations_never_create_reusable_grants() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    for risk in [
        RiskClass::Network,
        RiskClass::Install,
        RiskClass::Destructive,
        RiskClass::CredentialAccess,
        RiskClass::HostElevation,
    ] {
        let mut input = workspace_grant_input(now);
        input.allowed_risk_classes.insert(risk);
        assert!(GrantScope::new(input, now, &policy).is_err());
    }
    for operation in [
        ProcessOperationKind::OpaqueShell,
        ProcessOperationKind::LocalSkillExecutable,
        ProcessOperationKind::LocalPluginExecutable,
        ProcessOperationKind::McpStdioServer,
    ] {
        let mut input = workspace_grant_input(now);
        input.backend = BackendKind::Docker;
        input.process_operation = Some(operation);
        input.process_executable = Some(snapshot("/usr/bin/tool", 'c'));
        input.process_contract_digest = Some(digest('d'));
        input.allowed_risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
        input.mount_ceiling = vec![readonly_root_mount()];
        assert!(GrantScope::new(input, now, &policy).is_err());
    }
}

fn constrained_build_input(now: OffsetDateTime) -> GrantScopeInput {
    let mut input = workspace_grant_input(now);
    input.allowed_tool_family = "snapshot.build".to_owned();
    input.allowed_tool_family_digest = digest('2');
    input.backend = BackendKind::Docker;
    input.backend_trust_revision = "docker-policy-v1".to_owned();
    input.process_operation = Some(ProcessOperationKind::ConstrainedSnapshotBuild);
    input.process_executable = Some(snapshot("/usr/bin/cargo", '3'));
    input.process_contract_digest = Some(digest('4'));
    input.allowed_risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
    input.mount_ceiling = vec![
        readonly_root_mount(),
        MountRule::new(
            snapshot("/scratch-seed", '5'),
            "/scratch",
            MountAccess::ReadWrite,
            Some(512 * 1024 * 1024),
            Some(100_000),
        )
        .unwrap(),
        MountRule::new(
            snapshot("/output-seed", '6'),
            "/output",
            MountAccess::ReadWrite,
            Some(64 * 1024 * 1024),
            Some(10_000),
        )
        .unwrap(),
    ];
    input.environment_ceiling = EnvironmentPolicy::empty();
    input.brokered_writeback = true;
    input
}

#[test]
fn constrained_snapshot_build_is_reusable_only_with_bounded_scratch_output_and_writeback() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let input = constrained_build_input(now);
    let grant = GrantScope::new(input.clone(), now, &policy).unwrap();
    let mut candidate = coverage_from(&input, grant.grant_scope_digest().clone());
    candidate.requested_mounts.pop();
    assert_eq!(grant.covers(&candidate, now, false), GrantCoverage::Covered);

    let mut no_writeback = constrained_build_input(now);
    no_writeback.brokered_writeback = false;
    assert!(GrantScope::new(no_writeback, now, &policy).is_err());

    let mut real_workspace_write = constrained_build_input(now);
    real_workspace_write.mount_ceiling.push(
        MountRule::new(
            snapshot("/workspace", 'a'),
            "/workspace",
            MountAccess::ReadWrite,
            Some(1024),
            Some(1),
        )
        .unwrap(),
    );
    assert!(GrantScope::new(real_workspace_write, now, &policy).is_err());
}

#[test]
fn two_narrow_grants_cover_repeated_safe_work_without_covering_high_risk_actions() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let edit_input = workspace_grant_input(now);
    let edit_grant = GrantScope::new(edit_input.clone(), now, &policy).unwrap();
    let build_input = constrained_build_input(now);
    let build_grant = GrantScope::new(build_input.clone(), now, &policy).unwrap();

    let edit = coverage_from(&edit_input, edit_grant.grant_scope_digest().clone());
    let build = coverage_from(&build_input, build_grant.grant_scope_digest().clone());
    assert_eq!(edit_grant.covers(&edit, now, false), GrantCoverage::Covered);
    assert_eq!(
        build_grant.covers(&build, now, false),
        GrantCoverage::Covered
    );

    for high_risk in [
        RiskClass::Network,
        RiskClass::Install,
        RiskClass::Destructive,
        RiskClass::CredentialAccess,
        RiskClass::HostElevation,
    ] {
        let mut candidate = coverage_from(&edit_input, edit_grant.grant_scope_digest().clone());
        candidate.risk_classes.insert(high_risk);
        assert_eq!(
            edit_grant.covers(&candidate, now, false),
            GrantCoverage::AuthorityWidening
        );
    }
}
