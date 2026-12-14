use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    ApprovalGrantState, ApprovalMode, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy,
    AuditIncidentState, BackendKind, EnvironmentPolicy, ExecutionAuditState, ExecutionIdentity,
    ExecutionIntentRecord, ExecutionOrigin, GrantScope, GrantScopeInput, LeaseNonce,
    LeaseOwnerToken, MountAccess, MountRule, NetworkMode, PreparedEvidenceRecord,
    RedactedApprovalSummary, ResourceBinding, ResourceIdentity, ResourceLimits, RiskClass,
    ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId,
    APPROVAL_AUTHORITY_RUNTIME_EPOCH, APPROVAL_AUTHORITY_SCHEMA_REVISION,
};

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn bytes_digest(bytes: &[u8]) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{:x}", Sha256::digest(bytes))).unwrap()
}

fn workspace_grant(now: OffsetDateTime, expires_at: OffsetDateTime) -> GrantScope {
    let root = ResourceBinding::new(
        "/workspace",
        ResourceIdentity::snapshot(digest('a')).unwrap(),
    )
    .unwrap();
    GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: "policy-v1".to_owned(),
            scope: ApprovalScope::Session,
            session_id: Some("550e8400-e29b-41d4-a716-446655440002".to_owned()),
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
            authorization_root: root.clone(),
            mount_ceiling: vec![MountRule::new(
                root,
                "/workspace",
                MountAccess::ReadWrite,
                Some(1024),
                Some(10),
            )
            .unwrap()],
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::empty(),
            resource_ceiling: ResourceLimits::bounded_defaults(),
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at,
        },
        now,
        &ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap(),
    )
    .unwrap()
}

fn reusable_request(now: OffsetDateTime) -> ScopedApprovalRequestRecord {
    let grant = workspace_grant(now, now + Duration::hours(2));
    ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: ScopedApprovalRequestId::parse("550e8400-e29b-41d4-a716-446655440001").unwrap(),
        requested_execution_id: ExecutionIdentity::parse("550e8400-e29b-41d4-a716-446655440000")
            .unwrap(),
        task_id: TaskId(uuid::Uuid::parse_str("550e8400-e29b-41d4-a716-446655440003").unwrap()),
        session_id: SessionId(
            uuid::Uuid::parse_str("550e8400-e29b-41d4-a716-446655440002").unwrap(),
        ),
        turn_id: "turn-1".to_owned(),
        tool_call_id: "call-1".to_owned(),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "workspace.edit".to_owned(),
        tool_descriptor_digest: digest('b'),
        risk_classes: BTreeSet::from([RiskClass::Read, RiskClass::WorkspaceWrite]),
        reason_codes: BTreeSet::from(["approval.required".to_owned()]),
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            "workspace.edit",
            &digest('c'),
            Some(&grant),
        )
        .unwrap(),
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: digest('c'),
        candidate_grant_scope_digest: Some(grant.grant_scope_digest().clone()),
        candidate_grant_scope_json: Some(grant.to_persistence_json().unwrap()),
        requested_scope: ApprovalScope::Session,
        legal_scopes: BTreeSet::from([ApprovalScope::Once, ApprovalScope::Session]),
        effective_scope: None,
        policy_revision: "policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    }
}

#[test]
fn reusable_request_binding_rejects_every_presentation_substitution() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let policy = ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap();
    assert!(reusable_request(now).validate(&policy).is_ok());

    let mut changed = reusable_request(now);
    changed.tool_name = "workspace.read".to_owned();
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed.tool_descriptor_digest = digest('e');
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed.risk_classes = BTreeSet::from([RiskClass::Read]);
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed.backend = BackendKind::Docker;
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed.policy_revision = "policy-v2".to_owned();
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed.session_id = SessionId(uuid::Uuid::new_v4());
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed.summary.execution_summary.safe_action = "read workspace".to_owned();
    assert!(changed.validate(&policy).is_err());

    let mut changed = reusable_request(now);
    changed
        .summary
        .reusable_scope_summary
        .as_mut()
        .unwrap()
        .mount_summary_json = "[]".to_owned();
    assert!(changed.validate(&policy).is_err());
}

#[test]
fn authority_version_and_stable_serde_labels_are_frozen() {
    assert_eq!(APPROVAL_AUTHORITY_SCHEMA_REVISION, 1);
    assert_eq!(APPROVAL_AUTHORITY_RUNTIME_EPOCH, "v0.20.0-m6");
    assert_eq!(
        serde_json::to_string(&ExecutionAuditState::StartAmbiguous).unwrap(),
        "\"start_ambiguous\""
    );
    assert_eq!(
        serde_json::from_str::<ApprovalRequestLifecycle>("\"pending\"").unwrap(),
        ApprovalRequestLifecycle::Pending
    );
}

#[test]
fn lifecycle_state_machines_allow_only_normative_edges() {
    for next in [
        ApprovalRequestLifecycle::Approved,
        ApprovalRequestLifecycle::Denied,
        ApprovalRequestLifecycle::Expired,
        ApprovalRequestLifecycle::Stale,
        ApprovalRequestLifecycle::Orphaned,
    ] {
        assert!(ApprovalRequestLifecycle::Pending.can_transition_to(next));
    }
    for next in [
        ApprovalRequestLifecycle::Consumed,
        ApprovalRequestLifecycle::Expired,
        ApprovalRequestLifecycle::Stale,
        ApprovalRequestLifecycle::Orphaned,
    ] {
        assert!(ApprovalRequestLifecycle::Approved.can_transition_to(next));
    }
    assert!(
        !ApprovalRequestLifecycle::Pending.can_transition_to(ApprovalRequestLifecycle::Consumed)
    );
    assert!(!ApprovalRequestLifecycle::Denied.can_transition_to(ApprovalRequestLifecycle::Pending));

    assert!(ApprovalGrantState::Active.can_transition_to(ApprovalGrantState::Revoked));
    assert!(ApprovalGrantState::Active.can_transition_to(ApprovalGrantState::Expired));
    assert!(!ApprovalGrantState::Revoked.can_transition_to(ApprovalGrantState::Active));

    let legal_execution_edges = [
        (ExecutionAuditState::Intent, ExecutionAuditState::Prepared),
        (ExecutionAuditState::Intent, ExecutionAuditState::Aborted),
        (ExecutionAuditState::Prepared, ExecutionAuditState::Starting),
        (ExecutionAuditState::Prepared, ExecutionAuditState::Aborted),
        (ExecutionAuditState::Starting, ExecutionAuditState::Running),
        (ExecutionAuditState::Starting, ExecutionAuditState::Failed),
        (ExecutionAuditState::Starting, ExecutionAuditState::Aborted),
        (
            ExecutionAuditState::Starting,
            ExecutionAuditState::StartAmbiguous,
        ),
        (ExecutionAuditState::Running, ExecutionAuditState::Succeeded),
        (ExecutionAuditState::Running, ExecutionAuditState::Failed),
        (ExecutionAuditState::Running, ExecutionAuditState::Aborted),
    ];
    for (current, next) in legal_execution_edges {
        assert!(current.can_transition_to(next));
    }
    for terminal in [
        ExecutionAuditState::Succeeded,
        ExecutionAuditState::Failed,
        ExecutionAuditState::Aborted,
        ExecutionAuditState::StartAmbiguous,
    ] {
        assert!(!terminal.can_transition_to(ExecutionAuditState::Intent));
    }
    assert!(AuditIncidentState::Unresolved.can_transition_to(AuditIncidentState::Resolved));
    assert!(!AuditIncidentState::Resolved.can_transition_to(AuditIncidentState::Unresolved));
}

#[test]
fn authority_ids_require_canonical_lowercase_hyphenated_uuids() {
    let canonical = "550e8400-e29b-41d4-a716-446655440000";
    assert_eq!(
        ScopedApprovalRequestId::parse(canonical)
            .unwrap()
            .to_string(),
        canonical
    );
    assert!(ScopedApprovalRequestId::parse("550E8400-E29B-41D4-A716-446655440000").is_err());
    assert!(ScopedApprovalRequestId::parse("550e8400e29b41d4a716446655440000").is_err());
}

#[test]
fn redacted_summary_is_bounded_and_debug_does_not_reveal_values() {
    let summary = RedactedApprovalSummary::new(
        "edit workspace files",
        r#"{"paths":2}"#,
        r#"{"read_write":1}"#,
        r#"{"mode":"none"}"#,
        r#"{"profile":"bounded"}"#,
        r#"["PATH"]"#,
    )
    .unwrap();
    let debug = format!("{summary:?}");
    assert!(!debug.contains("edit workspace files"));
    assert!(RedactedApprovalSummary::new(
        "x".repeat(zen_agent_domain::MAX_APPROVAL_SUMMARY_FIELD_BYTES + 1),
        "{}",
        "{}",
        "{}",
        "{}",
        "[]",
    )
    .is_err());
}

#[test]
fn grant_persistence_codec_round_trips_and_revalidates_current_ttl() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let grant = workspace_grant(now, now + Duration::hours(2));
    let json = grant.to_persistence_json().unwrap();
    let restored = GrantScope::from_persistence_json(
        &json,
        now,
        &ApprovalTtlPolicy::new(600, 7200, 7200).unwrap(),
    )
    .unwrap();
    assert_eq!(restored.grant_scope_digest(), grant.grant_scope_digest());

    let mut value = serde_json::from_str::<serde_json::Value>(&json).unwrap();
    value["unknown"] = serde_json::json!(true);
    assert!(GrantScope::from_persistence_json(
        &serde_json::to_string(&value).unwrap(),
        now,
        &ApprovalTtlPolicy::new(600, 7200, 7200).unwrap(),
    )
    .is_err());
    assert!(GrantScope::from_persistence_json(
        &json,
        now,
        &ApprovalTtlPolicy::new(600, 3600, 7200).unwrap(),
    )
    .is_err());
    assert!(GrantScope::from_persistence_json(
        &" ".repeat(65_537),
        now,
        &ApprovalTtlPolicy::new(600, 7200, 7200).unwrap(),
    )
    .is_err());
}

#[test]
fn opaque_prepared_evidence_restore_checks_only_bound_and_digest() {
    let bytes = b"{}".to_vec();
    let expected_digest = SecurityDigest::parse(
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
    )
    .unwrap();
    let record =
        PreparedEvidenceRecord::from_persisted_parts(bytes.clone(), &expected_digest).unwrap();
    assert_eq!(record.bytes(), bytes);
    assert_eq!(record.persistence_digest(), &expected_digest);
    assert!(PreparedEvidenceRecord::from_persisted_parts(bytes, &digest('f')).is_err());
    assert!(PreparedEvidenceRecord::from_persisted_parts(vec![0; 65_537], &digest('f')).is_err());
}

#[test]
fn execution_intent_debug_redacts_owner_token() {
    let owner_secret = "abcdef0123456789abcdef0123456789";
    let owner_token = LeaseOwnerToken::parse(owner_secret).unwrap();
    let prepared_bytes = owner_secret.as_bytes().to_vec();
    let prepared_evidence = PreparedEvidenceRecord::from_persisted_parts(
        prepared_bytes.clone(),
        &bytes_digest(&prepared_bytes),
    )
    .unwrap();
    let record = ExecutionIntentRecord {
        execution_id: ExecutionIdentity::parse("550e8400-e29b-41d4-a716-446655440000").unwrap(),
        effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
        request_id: ScopedApprovalRequestId::parse("550e8400-e29b-41d4-a716-446655440001").unwrap(),
        grant_id: None,
        execution_plan_digest: digest('a'),
        grant_scope_digest: None,
        state: ExecutionAuditState::Intent,
        state_revision: 1,
        lease_nonce: LeaseNonce::parse("0123456789abcdef0123456789abcdef").unwrap(),
        owner_token: owner_token.clone(),
        prepared_evidence: Some(prepared_evidence.clone()),
        activation_attempted_at: None,
        final_reason_code: None,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    };
    let raw_bytes_debug = format!("{prepared_bytes:?}");
    for debug in [
        format!("{owner_token:?}"),
        format!("{prepared_evidence:?}"),
        format!("{record:?}"),
    ] {
        assert!(!debug.contains(owner_secret));
        assert!(!debug.contains(&raw_bytes_debug));
    }
}
