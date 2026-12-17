use zen_agent_client::{
    SessionSkillAttachedBySnapshot, SessionSkillMutationPostureSnapshot,
    SessionSkillNextActionSnapshot, SessionSkillProposalStatusSnapshot,
};

#[test]
fn session_skill_wire_enums_preserve_unknown_values() {
    assert_eq!(
        SessionSkillMutationPostureSnapshot::from_wire("future_posture".to_owned()).as_str(),
        "future_posture"
    );
    assert_eq!(
        SessionSkillNextActionSnapshot::from_wire("future_action".to_owned()).as_str(),
        "future_action"
    );
    assert_eq!(
        SessionSkillProposalStatusSnapshot::from_wire("future_status".to_owned()).as_str(),
        "future_status"
    );
    assert_eq!(
        SessionSkillAttachedBySnapshot::from_wire("future_actor".to_owned()).as_str(),
        "future_actor"
    );
}

#[test]
fn session_skill_wire_enums_map_known_values() {
    assert_eq!(
        SessionSkillMutationPostureSnapshot::from_wire("attached".to_owned()),
        SessionSkillMutationPostureSnapshot::Attached
    );
    assert_eq!(
        SessionSkillNextActionSnapshot::from_wire("retry_with_latest_revision".to_owned()),
        SessionSkillNextActionSnapshot::RetryWithLatestRevision
    );
    assert_eq!(
        SessionSkillProposalStatusSnapshot::from_wire("pending".to_owned()),
        SessionSkillProposalStatusSnapshot::Pending
    );
    assert_eq!(
        SessionSkillAttachedBySnapshot::from_wire("operator_cli".to_owned()),
        SessionSkillAttachedBySnapshot::OperatorCli
    );
}

fn daily_review_wire() -> zen_agent_proto::control::SkillUseReviewSnapshot {
    zen_agent_proto::control::SkillUseReviewSnapshot {
        session_id: "session".into(),
        skill_name: "skill.safe".into(),
        expected_revision: Some(0),
        outcome: "confirmation_required".into(),
        proposal_id: Some("proposal".into()),
        expires_at_unix_secs: Some(100),
        purpose: "Safe work".into(),
        source: "workspace".into(),
        version: Some("1".into()),
        content_identity_digest: Some("sha256:binding".into()),
        warnings: vec![],
        missing_requirement_names: vec![],
        reason_codes: vec![],
        primary_action: zen_agent_proto::control::SkillUsageAction::Confirm as i32,
        truncated: false,
        omitted_count: 0,
        capabilities: None,
        reasons: vec![],
    }
}

#[test]
fn daily_skill_wire_review_rejects_missing_and_unknown_critical_fields() {
    use zen_agent_client::SkillUseReviewSnapshot;
    let good = daily_review_wire();
    assert!(SkillUseReviewSnapshot::try_from(good.clone()).is_ok());
    for field in [
        "outcome", "action", "proposal", "session", "skill", "revision", "expiry", "digest",
    ] {
        let mut bad = good.clone();
        match field {
            "outcome" => bad.outcome = "future".into(),
            "action" => bad.primary_action = i32::MAX,
            "proposal" => bad.proposal_id = None,
            "session" => bad.session_id.clear(),
            "skill" => bad.skill_name.clear(),
            "revision" => bad.expected_revision = None,
            "expiry" => bad.expires_at_unix_secs = None,
            "digest" => bad.content_identity_digest = None,
            _ => unreachable!(),
        }
        assert!(SkillUseReviewSnapshot::try_from(bad).is_err(), "{field}");
    }
    assert!(
        SkillUseReviewSnapshot::try_from(zen_agent_proto::control::PrepareSkillUseReply {
            snapshot: None
        })
        .is_err()
    );
}

#[test]
fn daily_skill_wire_usage_rejects_unknown_states_and_excessive_text() {
    use zen_agent_client::SessionSkillUsageSnapshot;
    let item = zen_agent_proto::control::SkillUsageItemSnapshot {
        skill_name: "skill.safe".into(),
        display_name: "Safe".into(),
        purpose: "Purpose".into(),
        admission: "ready".into(),
        selection: "none".into(),
        last_turn: "no_turn".into(),
        last_turn_reason_codes: vec![],
        sources: vec![],
        reason_codes: vec![],
        missing_requirement_names: vec![],
        primary_action: zen_agent_proto::control::SkillUsageAction::Use as i32,
        removal_available: false,
        truncated: false,
        omitted_count: 0,
        capabilities: None,
        reasons: vec![],
    };
    let good = zen_agent_proto::control::SessionSkillUsageSnapshot {
        session_id: "session".into(),
        revision: Some(0),
        daily_use_ui_enabled: true,
        catalog_available: true,
        selection_available: true,
        sources_available: true,
        evidence_available: true,
        last_turn_id: None,
        items: vec![item],
        next_page_token: None,
        generated_at_unix_secs: 0,
        truncated: false,
        omitted_count: 0,
    };
    assert!(SessionSkillUsageSnapshot::try_from(good.clone()).is_ok());
    let mut future_reason = good.clone();
    future_reason.items[0].reason_codes = vec!["future.reason".into()];
    let mapped = SessionSkillUsageSnapshot::try_from(future_reason).unwrap();
    assert_eq!(
        mapped.items[0].primary_action,
        zen_agent_client::SkillUsageAction::Use
    );
    assert_eq!(mapped.items[0].reason_codes[0], "future.reason");

    for field in [
        "admission",
        "selection",
        "last_turn",
        "action",
        "purpose",
        "reasons",
        "revision",
    ] {
        let mut bad = good.clone();
        match field {
            "admission" => bad.items[0].admission = "future".into(),
            "selection" => bad.items[0].selection = "future".into(),
            "last_turn" => bad.items[0].last_turn = "future".into(),
            "action" => bad.items[0].primary_action = i32::MAX,
            "purpose" => bad.items[0].purpose = "x".repeat(1025),
            "reasons" => bad.items[0].reason_codes = vec!["reason".into(); 17],
            "revision" => bad.revision = None,
            _ => unreachable!(),
        }
        assert!(SessionSkillUsageSnapshot::try_from(bad).is_err(), "{field}");
    }
}

#[test]
fn daily_skill_mutation_requires_state_bound_to_the_same_session() {
    use zen_agent_client::SkillUseMutationSnapshot;
    let good = zen_agent_proto::control::SkillUseMutationSnapshot {
        session_id: "session".into(),
        skill_name: "skill.safe".into(),
        outcome: "feature_disabled".into(),
        state: Some(zen_agent_proto::control::SessionSkillStateSnapshot {
            session_id: "session".into(),
            revision: 0,
            active: vec![],
            pending: vec![],
            active_stage: None,
            updated_at_unix_secs: 0,
        }),
        reason_codes: vec!["skill.usage.feature_disabled".into()],
        primary_action: zen_agent_proto::control::SkillUsageAction::None as i32,
        human_summary: "Disabled".into(),
    };
    assert!(SkillUseMutationSnapshot::try_from(good.clone()).is_ok());
    let mut wrong = good.clone();
    wrong.state.as_mut().unwrap().session_id = "other".into();
    assert!(SkillUseMutationSnapshot::try_from(wrong).is_err());
    let mut missing = good;
    missing.state = None;
    assert!(SkillUseMutationSnapshot::try_from(missing).is_err());
    assert!(
        SkillUseMutationSnapshot::try_from(zen_agent_proto::control::ConfirmSkillUseReply {
            snapshot: None
        })
        .is_err()
    );
    assert!(zen_agent_client::SessionSkillUsageSnapshot::try_from(
        zen_agent_proto::control::GetSkillUsageReply::default()
    )
    .is_err());
}

#[test]
fn daily_skill_source_kind_and_scope_are_closed() {
    use zen_agent_client::SkillUsageSourceSnapshot;
    let good = zen_agent_proto::control::SkillUsageSourceSnapshot {
        kind: "session".into(),
        scope: "session".into(),
        stable_name: "skill.safe".into(),
        version_id: None,
        effective: true,
    };
    assert!(SkillUsageSourceSnapshot::try_from(good.clone()).is_ok());
    let mut bad = good.clone();
    bad.kind = "future".into();
    assert!(SkillUsageSourceSnapshot::try_from(bad).is_err());
    let mut bad = good;
    bad.scope = "future".into();
    assert!(SkillUsageSourceSnapshot::try_from(bad).is_err());
}

#[tokio::test]
async fn daily_skill_unknown_review_reason_preserves_server_projected_capabilities() {
    let mut wire = daily_review_wire();
    wire.reason_codes = vec!["future.reason".into()];
    wire.capabilities = Some(zen_agent_proto::control::SkillActionCapabilities {
        can_use: false,
        can_confirm: true,
        can_remove: false,
        can_inspect: true,
        primary_action: zen_agent_proto::control::SkillUsageAction::Confirm as i32,
        blocked_summary_code: None,
    });
    wire.reasons = vec![zen_agent_proto::control::SkillReasonDescriptor {
        code: "future.reason".into(),
        severity: zen_agent_proto::control::SkillReasonSeverity::Info as i32,
        safe_message: "future hint".into(),
    }];
    let review = zen_agent_client::SkillUseReviewSnapshot::try_from(wire).unwrap();
    assert!(review.confirmation_available());
    assert_eq!(
        review.primary_action,
        zen_agent_client::SkillUsageAction::Confirm
    );
    assert_eq!(review.reason_codes[0], "future.reason");
    assert_eq!(review.reasons[0].safe_message, "future hint");

    let lazy = zen_agent_client::ZenAgentClient::connect_lazy("http://127.0.0.1:50051").unwrap();
    let _skills = lazy.skills();
}

#[test]
fn daily_skill_client_maps_all_new_io_diagnostics() {
    for code in [
        "skill.io.file_too_large",
        "skill.io.non_regular_file",
        "skill.io.package_budget_exceeded",
        "skill.io.catalog_budget_exceeded",
        "skill.io.package_unreadable",
        "skill.io.invalid_descriptor",
        "skill.io.source_coverage_unknown",
    ] {
        assert!(!matches!(
            zen_agent_client::SkillAuthoringIssueCode::from_wire(code.into()),
            zen_agent_client::SkillAuthoringIssueCode::Unknown(_)
        ));
        assert!(!matches!(
            zen_agent_client::SkillAuthoringReasonCode::from_wire(code.into()),
            zen_agent_client::SkillAuthoringReasonCode::Unknown(_)
        ));
    }
}

#[test]
fn daily_skill_removal_capability_requires_known_persistent_selection_and_state() {
    use zen_agent_client::{SessionSkillUsageSnapshot, SkillUsageItemSnapshot};
    use zen_agent_proto::control as wire;
    let item = wire::SkillUsageItemSnapshot {
        skill_name: "skill.safe".into(),
        admission: "ready".into(),
        selection: "stale".into(),
        last_turn: "no_turn".into(),
        primary_action: zen_agent_proto::control::SkillUsageAction::Use as i32,
        removal_available: true,
        ..Default::default()
    };
    assert!(
        SkillUsageItemSnapshot::try_from(item.clone())
            .unwrap()
            .removal_available
    );
    let mut absent = item.clone();
    absent.removal_available = false;
    assert!(
        !SkillUsageItemSnapshot::try_from(absent)
            .unwrap()
            .removal_available
    );
    let mut future_code = item.clone();
    future_code.reason_codes = vec!["future.reason".into()];
    assert!(
        SkillUsageItemSnapshot::try_from(future_code)
            .unwrap()
            .removal_available
    );
    for selection in ["none", "unavailable", "future"] {
        let mut invalid = item.clone();
        invalid.selection = selection.into();
        assert!(SkillUsageItemSnapshot::try_from(invalid).is_err());
    }
    let mut known_skip = item.clone();
    known_skip.last_turn_reason_codes = vec!["budget_blocked".into()];
    assert!(
        SkillUsageItemSnapshot::try_from(known_skip)
            .unwrap()
            .removal_available
    );
    let page = wire::SessionSkillUsageSnapshot {
        session_id: "session".into(),
        revision: Some(1),
        catalog_available: true,
        selection_available: true,
        sources_available: true,
        items: vec![item],
        ..Default::default()
    };
    assert!(SessionSkillUsageSnapshot::try_from(page.clone()).is_ok());
    for missing in ["catalog", "selection", "sources", "revision"] {
        let mut invalid = page.clone();
        match missing {
            "catalog" => invalid.catalog_available = false,
            "selection" => invalid.selection_available = false,
            "sources" => invalid.sources_available = false,
            _ => invalid.revision = None,
        }
        assert!(
            SessionSkillUsageSnapshot::try_from(invalid).is_err(),
            "{missing}"
        );
    }
}
