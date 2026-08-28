use anyhow::Result;
use uuid::Uuid;
use zen_agent_app::{fold_frontier_summary_for_test, FrontierFoldInputForTest};
use zen_agent_domain::{
    DeterministicFoldSummaryV1, FrontierBaseIdentity, FrontierFact, FrontierFactSection,
    FrontierFactSeed, FrontierFactSourceKind, FrontierPlanningPolicy, FrontierProjectionInput,
    FrontierProjectionPayloadV1, FrontierSkipReason, SessionContextProjectionId, SessionId,
    SourceSequenceRange, FRONTIER_SUMMARY_SCHEMA_VERSION,
};

fn seed(key: &str, value: &str, start: i64, end: i64) -> Result<FrontierFactSeed> {
    Ok(FrontierFactSeed {
        section: FrontierFactSection::Decisions,
        stable_key: key.to_owned(),
        value: value.to_owned(),
        source_range: SourceSequenceRange::new(start, end)?,
        source_kind: FrontierFactSourceKind::AssistantMessage,
    })
}

fn absent_input(facts: Vec<FrontierFactSeed>) -> Result<FrontierFoldInputForTest> {
    Ok(FrontierFoldInputForTest {
        base_identity: FrontierBaseIdentity::Absent {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            bootstrap_start_sequence_no: 1,
        },
        base: FrontierProjectionInput::Absent,
        selected_range: SourceSequenceRange::new(1, 6)?,
        selected_event_count: 6,
        facts,
        policy: FrontierPlanningPolicy::v0191_default(),
    })
}

#[test]
fn fold_is_byte_stable_and_newest_fact_supersedes_older_values() -> Result<()> {
    let facts = vec![
        seed("runtime", "  use CRLF\r\n mode  ", 1, 2)?,
        seed("runtime", "use LF mode", 3, 4)?,
        seed("backend", "sqlite", 5, 6)?,
        seed("backend", "sqlite", 5, 6)?,
    ];
    let input = absent_input(facts)?;
    let first = fold_frontier_summary_for_test(input.clone())?;
    let second = fold_frontier_summary_for_test(input)?;
    assert_eq!(first, second);
    assert_eq!(first.payload.summary.decisions.len(), 2);
    assert!(first.encoded_projection.contains("use LF mode"));
    assert!(!first.encoded_projection.contains("use CRLF"));
    assert!(
        first.encoded_projection.find("backend").unwrap()
            < first.encoded_projection.find("runtime").unwrap()
    );
    Ok(())
}

#[test]
fn fold_normalizes_unicode_and_rejects_unsafe_sources_without_echoing_values() -> Result<()> {
    let safe = absent_input(vec![seed("unicode", "  中文\r\n\r\n emoji 🧭  ", 1, 6)?])?;
    let output = fold_frontier_summary_for_test(safe)?;
    assert!(output.encoded_projection.contains("中文 emoji 🧭"));

    let unsafe_value = "Authorization: concealed-value";
    let unsafe_input = absent_input(vec![seed("unsafe", unsafe_value, 1, 6)?])?;
    let error = fold_frontier_summary_for_test(unsafe_input).expect_err("secret must reject");
    assert_eq!(error.reason, FrontierSkipReason::SecretLikeContent);
    assert!(!error.to_string().contains(unsafe_value));

    let mut raw = seed("tool", "bounded outcome", 1, 6)?;
    raw.source_kind = FrontierFactSourceKind::RawToolPayload;
    assert_eq!(
        fold_frontier_summary_for_test(absent_input(vec![raw])?)
            .expect_err("raw payload source must reject")
            .reason,
        FrontierSkipReason::SecretLikeContent
    );

    let mut payload_shaped = seed("tool", r#"{"status":"ok"}"#, 1, 6)?;
    payload_shaped.source_kind = FrontierFactSourceKind::MaterialToolOutcome;
    assert_eq!(
        fold_frontier_summary_for_test(absent_input(vec![payload_shaped])?)
            .expect_err("payload-shaped outcome must reject")
            .reason,
        FrontierSkipReason::SecretLikeContent
    );

    let unsafe_key = seed("token=concealed", "safe value", 1, 6)?;
    let error = fold_frontier_summary_for_test(absent_input(vec![unsafe_key])?)
        .expect_err("secret-like key must reject");
    assert_eq!(error.reason, FrontierSkipReason::SecretLikeContent);
    assert!(!error.to_string().contains("concealed"));
    Ok(())
}

#[test]
fn deterministic_base_is_safety_scanned_before_merge() -> Result<()> {
    let mut summary = DeterministicFoldSummaryV1::empty();
    summary.goal.push(FrontierFact {
        stable_key: "goal".to_owned(),
        value: "password=concealed".to_owned(),
        source_range: SourceSequenceRange::new(1, 2)?,
    });
    let payload = FrontierProjectionPayloadV1 {
        schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
        source_first_sequence_no: 1,
        source_last_sequence_no: 2,
        source_event_count: 2,
        summary,
    };
    let error = fold_frontier_summary_for_test(FrontierFoldInputForTest {
        base_identity: FrontierBaseIdentity::Present {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
            through_sequence_no: 2,
            source_first_sequence_no: 1,
            source_event_count: 2,
        },
        base: FrontierProjectionInput::DeterministicV1(payload),
        selected_range: SourceSequenceRange::new(3, 4)?,
        selected_event_count: 2,
        facts: vec![seed("next", "safe", 3, 4)?],
        policy: FrontierPlanningPolicy::v0191_default(),
    })
    .expect_err("unsafe deterministic base must reject");
    assert_eq!(error.reason, FrontierSkipReason::SecretLikeContent);
    assert!(!error.to_string().contains("concealed"));
    Ok(())
}

#[test]
fn legacy_projection_uses_only_trusted_present_coverage() -> Result<()> {
    let present = FrontierBaseIdentity::Present {
        session_id: SessionId(Uuid::from_u128(1)),
        workspace_id: "workspace-m2".to_owned(),
        projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
        through_sequence_no: 2,
        source_first_sequence_no: 1,
        source_event_count: 2,
    };
    let output = fold_frontier_summary_for_test(FrontierFoldInputForTest {
        base_identity: present,
        base: FrontierProjectionInput::LegacyTranscript(" legacy\r\n baseline ".to_owned()),
        selected_range: SourceSequenceRange::new(3, 4)?,
        selected_event_count: 2,
        facts: vec![seed("next", "new decision", 3, 4)?],
        policy: FrontierPlanningPolicy::v0191_default(),
    })?;
    assert_eq!(output.payload.source_first_sequence_no, 1);
    assert_eq!(output.payload.source_last_sequence_no, 4);
    assert_eq!(output.payload.source_event_count, 4);
    let legacy = &output.payload.summary.durable_references[0];
    assert_eq!(legacy.stable_key, "legacy_projection_baseline");
    assert_eq!(legacy.source_range, SourceSequenceRange::new(1, 2)?);

    let absent_legacy = FrontierFoldInputForTest {
        base_identity: FrontierBaseIdentity::Absent {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-m2".to_owned(),
            bootstrap_start_sequence_no: 1,
        },
        base: FrontierProjectionInput::LegacyTranscript("untrusted range".to_owned()),
        selected_range: SourceSequenceRange::new(1, 2)?,
        selected_event_count: 2,
        facts: vec![seed("next", "new decision", 1, 2)?],
        policy: FrontierPlanningPolicy::v0191_default(),
    };
    assert_eq!(
        fold_frontier_summary_for_test(absent_legacy)
            .expect_err("legacy without trusted base must reject")
            .reason,
        FrontierSkipReason::LegacyProjectionUnsafe
    );
    Ok(())
}

#[test]
fn fold_and_projection_budgets_accept_exact_measurements_and_reject_one_less() -> Result<()> {
    let input = absent_input(vec![seed("budget", "bounded", 1, 6)?])?;
    let measured = fold_frontier_summary_for_test(input.clone())?;

    let exact_policy = FrontierPlanningPolicy::new(
        measured.delta_bytes,
        measured.delta_units,
        measured.projection_bytes,
        measured.projection_units,
        20,
        150,
    )?;
    let exact = fold_frontier_summary_for_test(FrontierFoldInputForTest {
        policy: exact_policy,
        ..input.clone()
    })?;
    assert_eq!(exact.delta_bytes, measured.delta_bytes);
    assert_eq!(exact.projection_units, measured.projection_units);

    let delta_byte_over = FrontierPlanningPolicy::new(
        measured.delta_bytes - 1,
        measured.delta_units,
        measured.projection_bytes,
        measured.projection_units,
        20,
        150,
    )?;
    assert_eq!(
        fold_frontier_summary_for_test(FrontierFoldInputForTest {
            policy: delta_byte_over,
            ..input.clone()
        })
        .expect_err("one byte over delta budget must reject")
        .reason,
        FrontierSkipReason::SummaryBudgetExceeded
    );

    let delta_unit_over = FrontierPlanningPolicy::new(
        measured.delta_bytes,
        measured.delta_units - 1,
        measured.projection_bytes,
        measured.projection_units,
        20,
        150,
    )?;
    assert_eq!(
        fold_frontier_summary_for_test(FrontierFoldInputForTest {
            policy: delta_unit_over,
            ..input.clone()
        })
        .expect_err("one unit over delta budget must reject")
        .reason,
        FrontierSkipReason::SummaryBudgetExceeded
    );

    let projection_byte_over = FrontierPlanningPolicy::new(
        measured.delta_bytes,
        measured.delta_units,
        measured.projection_bytes - 1,
        measured.projection_units,
        20,
        150,
    )?;
    assert_eq!(
        fold_frontier_summary_for_test(FrontierFoldInputForTest {
            policy: projection_byte_over,
            ..input.clone()
        })
        .expect_err("one byte over projection budget must reject")
        .reason,
        FrontierSkipReason::ProjectionBudgetExceeded
    );

    let projection_unit_over = FrontierPlanningPolicy::new(
        measured.delta_bytes,
        measured.delta_units,
        measured.projection_bytes,
        measured.projection_units - 1,
        20,
        150,
    )?;
    assert_eq!(
        fold_frontier_summary_for_test(FrontierFoldInputForTest {
            policy: projection_unit_over,
            ..input
        })
        .expect_err("one unit over projection budget must reject")
        .reason,
        FrontierSkipReason::ProjectionBudgetExceeded
    );
    Ok(())
}
