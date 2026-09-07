use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    RuntimeEventKind, SessionId, SessionSkillAttachedBy, SessionSkillAttachment,
    SessionSkillIdentityValue, SessionSkillMutationEventPayload, SessionSkillName,
    SessionSkillReasonCode, SessionSkillSourceKind, SessionSkillState,
    SkillAttachmentBudgetPosture, SkillAttachmentBudgetProjection, SkillAttachmentContentIdentity,
    SkillAttachmentProposal, SkillAttachmentProposalId, SkillAttachmentProposalStatus,
    SkillAttachmentResolutionSource, SkillDiscoveryEventPayload, SkillProposalEventPayload,
    MAX_ACTIVE_SESSION_SKILLS, MAX_PENDING_SKILL_PROPOSALS_PER_SESSION,
    MAX_SESSION_SKILL_NAME_BYTES, MAX_SESSION_SKILL_REVISION,
};

#[test]
fn proposal_identity_and_limits_are_bounded() -> Result<()> {
    assert_eq!(MAX_ACTIVE_SESSION_SKILLS, 8);
    assert_eq!(MAX_PENDING_SKILL_PROPOSALS_PER_SESSION, 5);
    assert!(SessionSkillName::new("docs-v1").is_ok());
    assert_eq!(SessionSkillName::new("DOCS-V1")?.as_str(), "docs-v1");
    assert!(SessionSkillName::new("").is_err());
    assert!(SessionSkillName::new("docs/v1").is_err());
    assert!(SessionSkillName::new("x".repeat(MAX_SESSION_SKILL_NAME_BYTES + 1)).is_err());

    let first = identity("docs-v1", "sha256:aaaa")?;
    let second = identity("docs-v1", "sha256:aaaa")?;
    let changed = identity("docs-v1", "sha256:bbbb")?;
    assert_eq!(first.binding_digest(), second.binding_digest());
    assert_ne!(first.binding_digest(), changed.binding_digest());
    assert!(first.binding_digest().starts_with("sha256:"));
    assert_eq!(first.binding_digest().len(), 71);
    Ok(())
}

#[test]
fn session_skill_event_payloads_are_minimal_and_serializable() -> Result<()> {
    assert_eq!(
        RuntimeEventKind::SkillAttachmentProposed.as_str(),
        "SkillAttachmentProposed"
    );
    let proposal = pending_proposal("docs-v1", "sha256:aaaa")?;
    let proposal_payload = SkillProposalEventPayload::from_proposal(&proposal);
    let discovery_payload = SkillDiscoveryEventPayload::new(
        proposal.session_id.clone(),
        Some(proposal.skill_identity.stable_skill_name.clone()),
        vec![SessionSkillReasonCode::PreviewReady],
        2,
        1,
        0,
        proposal.created_at,
    )?;
    let state = SessionSkillState::try_from_parts(
        proposal.session_id.clone(),
        1,
        vec![attachment("docs-v1", proposal.created_at)?],
        proposal.created_at,
    )?;
    let mutation_payload = SessionSkillMutationEventPayload::from_state(
        &state,
        &state.active_attachments[0],
        SessionSkillReasonCode::SessionAttached,
        proposal.created_at,
    );
    let encoded = serde_json::to_string(&(proposal_payload, discovery_payload, mutation_payload))?;
    for forbidden in [
        "skill_body",
        "absolute_path",
        "credential_value",
        "command_body",
    ] {
        assert!(!encoded.contains(forbidden));
    }
    assert!(encoded.contains("content_identity_digest"));
    assert!(encoded.contains("candidate_count"));
    Ok(())
}

#[test]
fn proposal_terminal_transitions_are_irreversible_and_idempotent() -> Result<()> {
    let pending = pending_proposal("docs-v1", "sha256:aaaa")?;
    let resolved_at = pending.created_at + Duration::seconds(1);
    let rejected = pending.transition(
        SkillAttachmentProposalStatus::Rejected,
        resolved_at,
        SkillAttachmentResolutionSource::OperatorCli,
        vec![SessionSkillReasonCode::ProposalRejected],
    )?;

    assert_eq!(
        rejected.transition(
            SkillAttachmentProposalStatus::Rejected,
            resolved_at,
            SkillAttachmentResolutionSource::OperatorCli,
            vec![SessionSkillReasonCode::ProposalRejected],
        )?,
        rejected
    );
    assert!(rejected
        .transition(
            SkillAttachmentProposalStatus::Accepted,
            resolved_at,
            SkillAttachmentResolutionSource::OperatorCli,
            vec![SessionSkillReasonCode::ProposalAccepted],
        )
        .is_err());
    assert_eq!(
        pending
            .transition(
                SkillAttachmentProposalStatus::Pending,
                resolved_at,
                SkillAttachmentResolutionSource::OperatorCli,
                vec![SessionSkillReasonCode::ProposalPending],
            )?
            .expires_at,
        pending.expires_at
    );
    Ok(())
}

#[test]
fn proposal_pending_can_reach_every_known_terminal_status() -> Result<()> {
    let cases = [
        (
            SkillAttachmentProposalStatus::Accepted,
            SkillAttachmentResolutionSource::OperatorApi,
            SessionSkillReasonCode::ProposalAccepted,
        ),
        (
            SkillAttachmentProposalStatus::Rejected,
            SkillAttachmentResolutionSource::OperatorTui,
            SessionSkillReasonCode::ProposalRejected,
        ),
        (
            SkillAttachmentProposalStatus::Expired,
            SkillAttachmentResolutionSource::ServiceExpiry,
            SessionSkillReasonCode::ProposalExpired,
        ),
        (
            SkillAttachmentProposalStatus::Stale,
            SkillAttachmentResolutionSource::ServiceRevalidation,
            SessionSkillReasonCode::ProposalStale,
        ),
        (
            SkillAttachmentProposalStatus::Superseded,
            SkillAttachmentResolutionSource::ServiceSupersede,
            SessionSkillReasonCode::ProposalSuperseded,
        ),
    ];

    for (status, source, reason) in cases {
        let pending = pending_proposal("matrix-skill", "sha256:matrix")?;
        let terminal = pending.transition(
            status.clone(),
            pending.created_at + Duration::seconds(1),
            source,
            vec![reason],
        )?;
        assert_eq!(terminal.status, status);
        assert!(terminal.resolved_at.is_some());
        assert!(terminal.resolution_source.is_some());
    }
    Ok(())
}

#[test]
fn proposal_constructor_rejects_invalid_time_and_unknown_service_values() -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let proposal = SkillAttachmentProposal::pending(
        SkillAttachmentProposalId(Uuid::new_v4()),
        SessionId(Uuid::new_v4()),
        identity("docs-v1", "sha256:aaaa")?,
        SessionSkillIdentityValue::new("sha256:decision")?,
        budget_projection(),
        vec![SessionSkillReasonCode::ProposalPending],
        now,
        now,
    );
    assert!(proposal.is_err());

    let unknown_reason = SkillAttachmentProposal::pending(
        SkillAttachmentProposalId(Uuid::new_v4()),
        SessionId(Uuid::new_v4()),
        identity("docs-v1", "sha256:aaaa")?,
        SessionSkillIdentityValue::new("sha256:decision")?,
        budget_projection(),
        vec![SessionSkillReasonCode::Unknown(
            "skill.proposal.future".to_owned(),
        )],
        now,
        now + Duration::minutes(5),
    );
    assert!(unknown_reason.is_err());

    let too_many_reasons = vec![
        SessionSkillReasonCode::DiscoveryNoReliableMatch,
        SessionSkillReasonCode::PreviewReady,
        SessionSkillReasonCode::PreviewBlocked,
        SessionSkillReasonCode::PreviewSetupRequired,
        SessionSkillReasonCode::PreviewContentWithheld,
        SessionSkillReasonCode::ProposalPending,
        SessionSkillReasonCode::ProposalAccepted,
        SessionSkillReasonCode::ProposalRejected,
        SessionSkillReasonCode::ProposalExpired,
        SessionSkillReasonCode::ProposalStale,
        SessionSkillReasonCode::ProposalSuperseded,
        SessionSkillReasonCode::ProposalPendingLimitReached,
        SessionSkillReasonCode::SessionAttached,
        SessionSkillReasonCode::SessionDetached,
        SessionSkillReasonCode::SessionAlreadyAttached,
        SessionSkillReasonCode::SessionAttachmentStale,
        SessionSkillReasonCode::SessionRevisionConflict,
    ];
    assert!(SkillAttachmentProposal::pending(
        SkillAttachmentProposalId(Uuid::new_v4()),
        SessionId(Uuid::new_v4()),
        identity("docs-v1", "sha256:aaaa")?,
        SessionSkillIdentityValue::new("sha256:decision")?,
        budget_projection(),
        too_many_reasons,
        now,
        now + Duration::minutes(5),
    )
    .is_err());
    Ok(())
}

#[test]
fn proposal_codes_preserve_bounded_unknown_wire_values() -> Result<()> {
    let status: SkillAttachmentProposalStatus = serde_json::from_str("\"skill.proposal.future\"")?;
    let source: SessionSkillSourceKind = serde_json::from_str("\"skill.source.future\"")?;

    assert_eq!(status.as_str(), "skill.proposal.future");
    assert_eq!(source.as_str(), "skill.source.future");
    assert_eq!(serde_json::to_string(&status)?, "\"skill.proposal.future\"");
    assert!(
        serde_json::from_str::<SkillAttachmentProposalStatus>(&format!("\"{}\"", "x".repeat(129)))
            .is_err()
    );
    Ok(())
}

#[test]
fn session_state_is_unique_sorted_and_bounded() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let attachments = (0..MAX_ACTIVE_SESSION_SKILLS)
        .rev()
        .map(|index| attachment(&format!("skill-{index}"), now))
        .collect::<Result<Vec<_>>>()?;
    let state = SessionSkillState::try_from_parts(session_id.clone(), 4, attachments, now)?;

    assert_eq!(state.active_attachments.len(), 8);
    assert_eq!(
        state.active_attachments[0]
            .skill_identity
            .stable_skill_name
            .as_str(),
        "skill-0"
    );
    assert!(state
        .attachment(&SessionSkillName::new("skill-7")?)
        .is_some());

    let overflow = (0..=MAX_ACTIVE_SESSION_SKILLS)
        .map(|index| attachment(&format!("overflow-{index}"), now))
        .collect::<Result<Vec<_>>>()?;
    assert!(SessionSkillState::try_from_parts(session_id.clone(), 5, overflow, now).is_err());

    let duplicate = vec![attachment("same", now)?, attachment("SAME", now)?];
    assert!(SessionSkillState::try_from_parts(session_id.clone(), 5, duplicate, now).is_err());
    assert!(SessionSkillState::try_from_parts(
        session_id.clone(),
        MAX_SESSION_SKILL_REVISION + 1,
        Vec::new(),
        now,
    )
    .is_err());
    assert!(SessionSkillState::try_from_parts(
        session_id,
        1,
        vec![attachment("future", now + Duration::seconds(1))?],
        now,
    )
    .is_err());
    Ok(())
}

fn pending_proposal(name: &str, hash: &str) -> Result<SkillAttachmentProposal> {
    let now = OffsetDateTime::now_utc();
    SkillAttachmentProposal::pending(
        SkillAttachmentProposalId(Uuid::new_v4()),
        SessionId(Uuid::new_v4()),
        identity(name, hash)?,
        SessionSkillIdentityValue::new("sha256:decision")?,
        budget_projection(),
        vec![SessionSkillReasonCode::ProposalPending],
        now,
        now + Duration::minutes(5),
    )
}

fn identity(name: &str, hash: &str) -> Result<SkillAttachmentContentIdentity> {
    Ok(SkillAttachmentContentIdentity {
        identity_version: 1,
        stable_skill_name: SessionSkillName::new(name)?,
        source_kind: SessionSkillSourceKind::Workspace,
        source_root_identity: SessionSkillIdentityValue::new("workspace-root")?,
        package_version: Some(SessionSkillIdentityValue::new("1.0.0")?),
        lifecycle_version_id: None,
        content_hash: SessionSkillIdentityValue::new(hash)?,
        catalog_scope_fingerprint: SessionSkillIdentityValue::new("sha256:catalog")?,
    })
}

#[test]
fn legacy_identity_json_keeps_digest_and_v2_excludes_observation_revision() -> Result<()> {
    let legacy = identity("skill.test", "sha256:body")?;
    let mut json = serde_json::to_value(&legacy)?;
    json.as_object_mut().unwrap().remove("identity_version");
    let decoded: SkillAttachmentContentIdentity = serde_json::from_value(json)?;
    assert_eq!(decoded.identity_version, 1);
    assert_eq!(decoded.binding_digest(), legacy.binding_digest());
    let mut changed = decoded.clone();
    changed.catalog_scope_fingerprint = SessionSkillIdentityValue::new("sha256:changed")?;
    assert!(!decoded.same_binding(&changed));
    let mut v2 = decoded.clone();
    v2.identity_version = 2;
    changed.identity_version = 2;
    assert!(v2.same_binding(&changed));
    assert_ne!(v2.binding_digest(), decoded.binding_digest());
    changed.identity_version = 3;
    assert!(changed.validate_service_value().is_err());
    assert!(!changed.same_binding(&changed));
    Ok(())
}

fn budget_projection() -> SkillAttachmentBudgetProjection {
    SkillAttachmentBudgetProjection {
        estimated_context_bytes: 1_024,
        estimated_context_tokens: 256,
        context_limit_tokens: Some(4_096),
        posture: SkillAttachmentBudgetPosture::Fits,
    }
}

fn attachment(name: &str, attached_at: OffsetDateTime) -> Result<SessionSkillAttachment> {
    Ok(SessionSkillAttachment {
        skill_identity: identity(name, &format!("sha256:{name}"))?,
        proposal_id: None,
        attached_by: SessionSkillAttachedBy::OperatorCli,
        attached_at,
    })
}
