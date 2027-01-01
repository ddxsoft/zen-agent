use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::{
    DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierCandidateDraft,
    FrontierCheckpointDelta, FrontierDecisionEvidence, FrontierFact, FrontierFactSection,
    FrontierFactSeed, FrontierFactSourceKind, FrontierMaterializationIdentity,
    FrontierPlanDecision, FrontierPlanningPolicy, FrontierProjectionInput,
    FrontierProjectionPayloadV1, FrontierSkipReason, FrontierTerminalReason, ModelMessage,
    SessionContextProjectionId, SessionId, SourceSequenceRange, FRONTIER_SUMMARY_SCHEMA_VERSION,
};

#[test]
fn frontier_policy_defaults_and_checked_targets_are_stable() -> Result<()> {
    let policy = FrontierPlanningPolicy::v0191_default();
    assert_eq!(policy.max_fold_delta_bytes(), 2_048);
    assert_eq!(policy.max_fold_delta_units(), 512);
    assert_eq!(policy.max_projection_bytes(), 4_096);
    assert_eq!(policy.max_projection_units(), 1_024);
    assert_eq!(policy.keep_recent_target(10_000)?, 2_000);
    assert_eq!(policy.frontier_high_water(10_000)?, 3_000);
    assert!(policy.keep_recent_target(u32::MAX).is_ok());
    assert!(FrontierPlanningPolicy::new(0, 512, 4_096, 1_024, 20, 150).is_err());
    Ok(())
}

#[test]
fn frontier_reason_codes_are_canonical() {
    assert_eq!(FrontierSkipReason::NotTriggered.as_str(), "not_triggered");
    assert_eq!(
        FrontierSkipReason::ProjectionBudgetExceeded.as_str(),
        "projection_budget_exceeded"
    );
    assert_eq!(
        FrontierTerminalReason::ProtectedFloorBeforeTarget.as_str(),
        "protected_floor_before_target"
    );
    assert_eq!(
        FrontierTerminalReason::CheckpointDeltaMismatch.as_str(),
        "checkpoint_delta_mismatch"
    );
}

fn fact(key: &str, value: &str, start: i64, end: i64) -> Result<FrontierFact> {
    Ok(FrontierFact {
        stable_key: key.to_owned(),
        value: value.to_owned(),
        source_range: SourceSequenceRange::new(start, end)?,
    })
}

fn summary() -> Result<DeterministicFoldSummaryV1> {
    let mut summary = DeterministicFoldSummaryV1::empty();
    summary.goal.push(fact("goal", "ship m2", 1, 1)?);
    summary.constraints.push(fact("scope", "pure", 2, 2)?);
    summary.decisions.push(fact("storage", "none", 3, 3)?);
    summary.completed_work.push(fact("m1", "complete", 4, 4)?);
    summary.remaining_work.push(fact("m3", "cas", 5, 5)?);
    summary
        .material_tool_outcomes
        .push(fact("tests", "passed", 6, 6)?);
    summary
        .errors_and_risks
        .push(fact("risk", "protected", 7, 7)?);
    summary
        .durable_references
        .push(fact("plan", "v0191", 8, 8)?);
    Ok(summary)
}

fn evidence() -> Result<FrontierDecisionEvidence> {
    Ok(FrontierDecisionEvidence {
        policy_revision: 1,
        persisted_frontier: None,
        candidate_frontier: Some(8),
        selected_range: Some(SourceSequenceRange::new(1, 8)?),
        protected_floor: Some(SourceSequenceRange::new(9, 10)?),
        selected_frame_count: 2,
        selected_input_bytes: 500,
        selected_input_units: 125,
        before_request_bytes: 1_000,
        before_request_units: 250,
        after_request_bytes: None,
        after_request_units: None,
        remaining_replay_units: 100,
        summary_bytes: 200,
        summary_units: 50,
        projection_bytes: 400,
        projection_units: 100,
    })
}

#[test]
fn summary_schema_validates_and_serializes_in_frozen_section_order() -> Result<()> {
    let summary = summary()?;
    summary.validate()?;
    let encoded = serde_json::to_string(&summary)?;
    let ordered_keys = [
        "\"schema_version\"",
        "\"goal\"",
        "\"constraints\"",
        "\"decisions\"",
        "\"completed_work\"",
        "\"remaining_work\"",
        "\"material_tool_outcomes\"",
        "\"errors_and_risks\"",
        "\"durable_references\"",
    ];
    let positions =
        ordered_keys.map(|key| encoded.find(key).expect("frozen summary key must exist"));
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));

    let mut invalid = summary;
    invalid.decisions.push(fact("alpha", "out of order", 9, 9)?);
    assert!(invalid.validate().is_err());
    Ok(())
}

#[test]
fn fact_seed_and_public_contracts_reject_invalid_construction() -> Result<()> {
    let valid_seed = FrontierFactSeed {
        section: FrontierFactSection::Goal,
        stable_key: "goal".to_owned(),
        value: "ship".to_owned(),
        source_range: SourceSequenceRange::new(1, 1)?,
        source_kind: FrontierFactSourceKind::UserMessage,
    };
    valid_seed.validate()?;
    assert!(FrontierFactSeed {
        stable_key: " ".to_owned(),
        ..valid_seed.clone()
    }
    .validate()
    .is_err());
    assert!(FrontierFact {
        stable_key: "bad".to_owned(),
        value: "value".to_owned(),
        source_range: SourceSequenceRange { start: 0, end: 1 },
    }
    .validate()
    .is_err());

    let session_id = SessionId(Uuid::nil());
    assert!(FrontierBaseIdentity::Absent {
        session_id: session_id.clone(),
        workspace_id: " ".to_owned(),
        bootstrap_start_sequence_no: 1,
    }
    .validate()
    .is_err());
    assert!(FrontierBaseIdentity::Present {
        session_id,
        workspace_id: "workspace".to_owned(),
        projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
        through_sequence_no: 8,
        source_first_sequence_no: 1,
        source_event_count: 7,
    }
    .validate()
    .is_err());
    Ok(())
}

#[test]
fn payload_delta_candidate_and_evidence_cross_validate() -> Result<()> {
    let base = FrontierBaseIdentity::Absent {
        session_id: SessionId(Uuid::nil()),
        workspace_id: "workspace".to_owned(),
        bootstrap_start_sequence_no: 1,
    };
    let payload = FrontierProjectionPayloadV1 {
        schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        summary: summary()?,
    };
    payload.validate()?;
    let delta = FrontierCheckpointDelta {
        source_range: SourceSequenceRange::new(1, 8)?,
        source_event_count: 8,
    };
    delta.validate_for_candidate(8)?;
    let encoded_projection = serde_json::to_string(&payload)?;
    let draft = FrontierCandidateDraft {
        base,
        projection_payload: payload,
        encoded_projection,
        checkpoint_delta: delta,
        candidate_messages: vec![ModelMessage::system("frontier")],
        evidence: evidence()?,
    };
    draft.validate()?;

    let mut invalid = draft.clone();
    invalid.evidence.candidate_frontier = Some(7);
    assert!(invalid.validate().is_err());
    let mut invalid = draft;
    invalid.encoded_projection.clear();
    assert!(invalid.validate().is_err());
    Ok(())
}

#[test]
fn evidence_is_typed_and_contains_no_free_form_payload_fields() -> Result<()> {
    let encoded = serde_json::to_string(&evidence()?)?;
    let value: serde_json::Value = serde_json::from_str(&encoded)?;
    let fields = value.as_object().expect("evidence serializes as an object");
    for forbidden in ["summary", "message", "payload", "tool_output", "detail"] {
        assert!(
            !fields.contains_key(forbidden),
            "evidence contains {forbidden}"
        );
    }

    let projection_input = FrontierProjectionInput::Absent;
    assert_eq!(projection_input, FrontierProjectionInput::Absent);
    let decision = FrontierPlanDecision::Skipped {
        reason: FrontierSkipReason::NotTriggered,
        evidence: evidence()?,
    };
    assert!(matches!(decision, FrontierPlanDecision::Skipped { .. }));

    let identity = FrontierMaterializationIdentity {
        projection_id: SessionContextProjectionId(Uuid::from_u128(3)),
        checkpoint_id: zen_agent_domain::CompactionCheckpointId(Uuid::from_u128(4)),
        observed_at: time::OffsetDateTime::from_unix_timestamp(1_800_000_000)?,
    };
    assert_eq!(identity.observed_at.unix_timestamp(), 1_800_000_000);
    Ok(())
}

#[test]
fn facts_keep_authority_and_range() -> Result<()> {
    let mut first_summary = summary()?;
    first_summary
        .constraints
        .push(fact("workspace", "only src", 8, 8)?);
    let replayed_summary: DeterministicFoldSummaryV1 =
        serde_json::from_str(&serde_json::to_string(&first_summary)?)?;
    assert_eq!(first_summary, replayed_summary);
    assert_eq!(first_summary.schema_version, 1);
    assert!(first_summary.validate().is_ok());
    let mut unordered = replayed_summary.clone();
    unordered.constraints.reverse();
    assert!(unordered.validate().is_err());
    let mut invalid = replayed_summary;
    invalid.constraints[0].source_range.start = 3;
    assert!(invalid.validate().is_err());

    let out_of_bounds = FrontierProjectionPayloadV1 {
        schema_version: 1,
        source_first_sequence_no: 1,
        source_last_sequence_no: 7,
        source_event_count: 7,
        summary: first_summary,
    };
    assert!(
        out_of_bounds.validate().is_err(),
        "sources must be inside the payload"
    );

    let mut claim = FrontierFactSeed {
        section: FrontierFactSection::Constraints,
        stable_key: "scope".into(),
        value: "only docs".into(),
        source_range: SourceSequenceRange::new(9, 9)?,
        source_kind: FrontierFactSourceKind::UserMessage,
    };
    assert!(claim.validate().is_ok());
    claim.source_kind = FrontierFactSourceKind::AssistantMessage;
    assert!(
        claim.validate().is_err(),
        "assistant cannot change a user restriction"
    );
    claim.section = FrontierFactSection::CompletedWork;
    assert!(
        claim.validate().is_err(),
        "intent is not completion evidence"
    );
    Ok(())
}
