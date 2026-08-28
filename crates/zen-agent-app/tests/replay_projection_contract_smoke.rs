use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    decode_replay_projection_for_test, ReplayProjectionDecodeStatus, ReplayProjectionPayload,
};
use zen_agent_domain::{SessionContextProjectionId, SessionId};
use zen_agent_ports::{
    SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
};

fn envelope(
    encoding: SessionProjectionPayloadEncoding,
    payload: &str,
) -> SessionProjectionRowEnvelope {
    SessionProjectionRowEnvelope {
        token: SessionProjectionRowToken {
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "workspace-1".to_owned(),
            projection_id: SessionContextProjectionId(Uuid::new_v4()),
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
    let decoded = decode_replay_projection_for_test(Some(envelope(
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1,
        r#"{"version":1,"summary":"bounded"}"#,
    )))?;
    assert!(matches!(
        decoded,
        ReplayProjectionDecodeStatus::Decoded {
            payload: ReplayProjectionPayload::DeterministicFrontierJson(_),
            ..
        }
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
