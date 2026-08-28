use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    decode_replay_projection_for_test, ReplayProjectionDecodeStatus, ReplayProjectionPayload,
};
use zen_agent_domain::{
    DeterministicFoldSummaryV1, FrontierFact, FrontierProjectionPayloadV1,
    SessionContextProjectionId, SessionId, SourceSequenceRange, FRONTIER_SUMMARY_SCHEMA_VERSION,
};
use zen_agent_ports::{
    SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
};

fn envelope(
    encoding: SessionProjectionPayloadEncoding,
    payload: &str,
) -> SessionProjectionRowEnvelope {
    SessionProjectionRowEnvelope {
        token: SessionProjectionRowToken {
            session_id: SessionId(Uuid::from_u128(1)),
            workspace_id: "workspace-1".to_owned(),
            projection_id: SessionContextProjectionId(Uuid::from_u128(2)),
            through_sequence_no: 8,
        },
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        compression_reason: "threshold_exceeded".to_owned(),
        payload_encoding: encoding,
        encoded_payload: payload.to_owned(),
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn deterministic_payload_json(schema_version: u16) -> Result<String> {
    let mut summary = DeterministicFoldSummaryV1::empty();
    summary.goal.push(FrontierFact {
        stable_key: "goal".to_owned(),
        value: "bounded replay".to_owned(),
        source_range: SourceSequenceRange::new(1, 8)?,
    });
    Ok(serde_json::to_string(&FrontierProjectionPayloadV1 {
        schema_version,
        source_first_sequence_no: 1,
        source_last_sequence_no: 8,
        source_event_count: 8,
        summary,
    })?)
}

#[test]
fn absent_and_legacy_projection_decode_without_json_guessing() -> Result<()> {
    assert_eq!(
        decode_replay_projection_for_test(None)?,
        ReplayProjectionDecodeStatus::Absent
    );
    let decoded = decode_replay_projection_for_test(Some(envelope(
        SessionProjectionPayloadEncoding::LegacyTranscriptV0190,
        "not-json legacy transcript",
    )))?;
    assert!(matches!(
        decoded,
        ReplayProjectionDecodeStatus::Decoded {
            payload: ReplayProjectionPayload::LegacyTranscript(ref value),
            ..
        } if value == "not-json legacy transcript"
    ));
    Ok(())
}

#[test]
fn malformed_deterministic_payload_is_quarantined_with_trusted_token() -> Result<()> {
    let envelope = envelope(
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
        "{malformed",
    );
    let expected_token = envelope.token.clone();
    let decoded = decode_replay_projection_for_test(Some(envelope))?;

    assert_eq!(
        decoded,
        ReplayProjectionDecodeStatus::Quarantined {
            token: expected_token,
            reason_code: "projection_payload_decode_failed",
        }
    );
    Ok(())
}

#[test]
fn deterministic_json_decodes_and_invalid_metadata_fails_closed() -> Result<()> {
    let encoded = deterministic_payload_json(FRONTIER_SUMMARY_SCHEMA_VERSION)?;
    let decoded = decode_replay_projection_for_test(Some(envelope(
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
        &encoded,
    )))?;
    assert!(matches!(
        decoded,
        ReplayProjectionDecodeStatus::Decoded {
            payload: ReplayProjectionPayload::DeterministicFrontierJson(ref payload),
            ..
        } if payload.schema_version == FRONTIER_SUMMARY_SCHEMA_VERSION
    ));

    let mut invalid = envelope(
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
        "{malformed",
    );
    invalid.token.workspace_id = "  ".to_owned();
    assert!(decode_replay_projection_for_test(Some(invalid)).is_err());

    let mut invalid_frontier = envelope(
        SessionProjectionPayloadEncoding::LegacyTranscriptV0190,
        "legacy",
    );
    invalid_frontier.token.through_sequence_no = 0;
    assert!(decode_replay_projection_for_test(Some(invalid_frontier)).is_err());
    Ok(())
}

#[test]
fn invalid_typed_schema_is_quarantined_with_the_trusted_row_token() -> Result<()> {
    let encoded = deterministic_payload_json(FRONTIER_SUMMARY_SCHEMA_VERSION + 1)?;
    let envelope = envelope(
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
        &encoded,
    );
    let expected_token = envelope.token.clone();
    assert_eq!(
        decode_replay_projection_for_test(Some(envelope))?,
        ReplayProjectionDecodeStatus::Quarantined {
            token: expected_token,
            reason_code: "projection_payload_validation_failed",
        }
    );
    Ok(())
}
