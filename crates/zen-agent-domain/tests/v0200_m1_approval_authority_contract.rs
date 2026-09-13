use std::collections::BTreeSet;

use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ApprovalMode, ApprovalScope, ApprovalTtlPolicy, BackendKind, EnvironmentPolicy, GrantCoverage,
    GrantCoverageRequest, GrantScope, GrantScopeInput, MountAccess, MountRule, NetworkMode,
    ProcessOperationKind, ResourceBinding, ResourceIdentity, ResourceLimits, RiskClass,
    SecurityDigest, DEFAULT_APPROVAL_REQUEST_TTL_SECONDS, MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    MAX_SESSION_GRANT_TTL_SECONDS,
};

type CoverageMutationCase = (&'static str, Box<dyn Fn(&mut GrantCoverageRequest)>);

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn snapshot(path: &str, fill: char) -> ResourceBinding {
    ResourceBinding::new(path, ResourceIdentity::snapshot(digest(fill)).unwrap()).unwrap()
}

fn limits() -> ResourceLimits {
    ResourceLimits::bounded_defaults()
}

fn lower_limits() -> ResourceLimits {
    ResourceLimits::new(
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
    .unwrap()
}

fn changed_lower_limits(field: &str, delta: i64) -> ResourceLimits {
    let mut values = [
        500_i64,
        256 * 1024 * 1024,
        16,
        32 * 1024 * 1024,
        32 * 1024 * 1024,
        256 * 1024 * 1024,
        32 * 1024 * 1024,
        60_000,
        512 * 1024,
        32_768,
    ];
    let index = [
        "cpu_millis",
        "memory_bytes",
        "pids",
        "tmpfs_bytes",
        "writable_layer_bytes",
        "scratch_bytes",
        "output_root_bytes",
        "wall_clock_ms",
        "max_input_bytes",
        "max_output_bytes",
    ]
    .iter()
    .position(|candidate| *candidate == field)
    .unwrap();
    values[index] += delta;
    ResourceLimits::new(
        values[0] as u32,
        values[1] as u64,
        values[2] as u32,
        values[3] as u64,
        values[4] as u64,
        values[5] as u64,
        values[6] as u64,
        values[7] as u64,
        values[8] as u64,
        values[9] as u64,
    )
    .unwrap()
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
fn grant_coverage_rejects_each_identity_mismatch() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let input = workspace_grant_input(now);
    let grant = GrantScope::new(input.clone(), now, &policy).unwrap();
    let grant_digest = grant.grant_scope_digest().clone();
    let cases: Vec<CoverageMutationCase> = vec![
        ("schema_revision", Box::new(|v| v.schema_revision = 2)),
        (
            "policy_revision",
            Box::new(|v| v.policy_revision = "policy-v2".to_owned()),
        ),
        ("scope", Box::new(|v| v.scope = ApprovalScope::ExactRule)),
        (
            "session_id",
            Box::new(|v| v.session_id = Some("session-2".to_owned())),
        ),
        (
            "workspace_id",
            Box::new(|v| v.workspace_id = "workspace-2".to_owned()),
        ),
        (
            "tool_family",
            Box::new(|v| v.allowed_tool_family = "workspace.other".to_owned()),
        ),
        (
            "tool_family_digest",
            Box::new(|v| v.allowed_tool_family_digest = digest('1')),
        ),
        (
            "process_operation",
            Box::new(|v| v.process_operation = Some(ProcessOperationKind::ReadonlyGitQuery)),
        ),
        (
            "process_executable",
            Box::new(|v| v.process_executable = Some(snapshot("/usr/bin/git", '2'))),
        ),
        (
            "process_contract_digest",
            Box::new(|v| v.process_contract_digest = Some(digest('3'))),
        ),
        ("backend", Box::new(|v| v.backend = BackendKind::Docker)),
        (
            "backend_trust_revision",
            Box::new(|v| v.backend_trust_revision = "broker-v2".to_owned()),
        ),
        (
            "authorization_root",
            Box::new(|v| v.authorization_root = snapshot("/workspace", '4')),
        ),
        (
            "session_action",
            Box::new(|v| v.normalized_action_digest = Some(digest('5'))),
        ),
    ];
    for (field, mutate) in cases {
        let mut candidate = coverage_from(&input, grant_digest.clone());
        mutate(&mut candidate);
        assert_eq!(
            grant.covers(&candidate, now, false),
            GrantCoverage::StructuredScopeMismatch,
            "identity field {field} was accepted"
        );
    }
}

#[test]
fn grant_coverage_rejects_each_authority_widening_and_allows_each_narrowing() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let mut input = workspace_grant_input(now);
    input.resource_ceiling = lower_limits();
    let grant = GrantScope::new(input.clone(), now, &policy).unwrap();
    let grant_digest = grant.grant_scope_digest().clone();

    let mut widening_cases: Vec<CoverageMutationCase> = vec![
        (
            "risk_class",
            Box::new(|v| {
                v.risk_classes.insert(RiskClass::Network);
            }),
        ),
        (
            "resolved_decision",
            Box::new(|v| v.resolved_decision = ApprovalMode::ApproveOnce),
        ),
        (
            "environment_variable",
            Box::new(|v| v.environment = EnvironmentPolicy::new(["HOME".to_owned()], []).unwrap()),
        ),
        (
            "environment_secret",
            Box::new(|v| {
                v.environment = EnvironmentPolicy::new([], ["API_TOKEN".to_owned()]).unwrap()
            }),
        ),
        (
            "mount_max_bytes",
            Box::new(|v| {
                v.requested_mounts = vec![MountRule::new(
                    snapshot("/workspace", 'a'),
                    "/workspace",
                    MountAccess::ReadWrite,
                    Some(64 * 1024 * 1024 + 1),
                    Some(10_000),
                )
                .unwrap()]
            }),
        ),
        (
            "mount_max_files",
            Box::new(|v| {
                v.requested_mounts = vec![MountRule::new(
                    snapshot("/workspace", 'a'),
                    "/workspace",
                    MountAccess::ReadWrite,
                    Some(64 * 1024 * 1024),
                    Some(10_001),
                )
                .unwrap()]
            }),
        ),
        (
            "brokered_writeback",
            Box::new(|v| v.brokered_writeback = true),
        ),
    ];
    for field in [
        "cpu_millis",
        "memory_bytes",
        "pids",
        "tmpfs_bytes",
        "writable_layer_bytes",
        "scratch_bytes",
        "output_root_bytes",
        "wall_clock_ms",
        "max_input_bytes",
        "max_output_bytes",
    ] {
        widening_cases.push((
            field,
            Box::new(move |v| v.resources = changed_lower_limits(field, 1)),
        ));
    }
    for (field, mutate) in widening_cases {
        let mut candidate = coverage_from(&input, grant_digest.clone());
        mutate(&mut candidate);
        assert_eq!(
            grant.covers(&candidate, now, false),
            GrantCoverage::AuthorityWidening,
            "authority field {field} widening was accepted"
        );
    }

    let narrowing_cases: Vec<CoverageMutationCase> = vec![
        (
            "risk_subset",
            Box::new(|v| v.risk_classes = BTreeSet::from([RiskClass::Read])),
        ),
        (
            "environment_subset",
            Box::new(|v| v.environment = EnvironmentPolicy::empty()),
        ),
        (
            "mount_access",
            Box::new(|v| v.requested_mounts = vec![readonly_root_mount()]),
        ),
        (
            "resource_limits",
            Box::new(|v| v.resources = changed_lower_limits("cpu_millis", -1)),
        ),
    ];
    for (field, mutate) in narrowing_cases {
        let mut candidate = coverage_from(&input, grant_digest.clone());
        mutate(&mut candidate);
        assert_eq!(
            grant.covers(&candidate, now, false),
            GrantCoverage::Covered,
            "legal {field} narrowing was rejected"
        );
    }

    let mut readonly_input = workspace_grant_input(now);
    readonly_input.mount_ceiling = vec![readonly_root_mount()];
    let readonly_grant = GrantScope::new(readonly_input.clone(), now, &policy).unwrap();
    let mut write_request =
        coverage_from(&readonly_input, readonly_grant.grant_scope_digest().clone());
    write_request.requested_mounts = vec![MountRule::new(
        snapshot("/workspace", 'a'),
        "/workspace",
        MountAccess::ReadWrite,
        Some(1024),
        Some(1),
    )
    .unwrap()];
    assert_eq!(
        readonly_grant.covers(&write_request, now, false),
        GrantCoverage::AuthorityWidening,
        "mount access widening was accepted"
    );
}

#[test]
fn exact_rule_action_digest_is_identity_bound() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    let mut input = workspace_grant_input(now);
    input.scope = ApprovalScope::ExactRule;
    input.session_id = None;
    input.backend = BackendKind::Docker;
    input.allowed_tool_family = "git.query".to_owned();
    input.process_operation = Some(ProcessOperationKind::ReadonlyGitQuery);
    input.process_executable = Some(snapshot("/usr/bin/git", 'c'));
    input.process_contract_digest = Some(digest('d'));
    input.allowed_risk_classes = BTreeSet::from([RiskClass::Read, RiskClass::ProcessExecute]);
    input.mount_ceiling = vec![readonly_root_mount()];
    input.normalized_action_digest = Some(digest('e'));
    input.expires_at = now + Duration::seconds(MAX_EXACT_RULE_GRANT_TTL_SECONDS as i64);
    let grant = GrantScope::new(input.clone(), now, &policy).unwrap();
    let mut candidate = coverage_from(&input, grant.grant_scope_digest().clone());
    candidate.normalized_action_digest = Some(digest('f'));
    assert_eq!(
        grant.covers(&candidate, now, false),
        GrantCoverage::StructuredScopeMismatch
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
