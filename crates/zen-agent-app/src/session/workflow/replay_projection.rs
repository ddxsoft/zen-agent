use anyhow::Result;
use zen_agent_ports::{
    SessionProjectionPayloadEncoding, SessionProjectionRowEnvelope, SessionProjectionRowToken,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayProjectionPayload {
    LegacyTranscript(String),
    DeterministicFrontierJson(zen_agent_domain::FrontierProjectionPayloadV1),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayProjectionDecodeStatus {
    Absent,
    Decoded {
        token: SessionProjectionRowToken,
        payload: ReplayProjectionPayload,
        source_first_sequence_no: i64,
        source_event_count: usize,
    },
    Quarantined {
        token: SessionProjectionRowToken,
        reason_code: &'static str,
    },
}

pub fn decode_replay_projection(
    envelope: Option<SessionProjectionRowEnvelope>,
) -> Result<ReplayProjectionDecodeStatus> {
    let Some(envelope) = envelope else {
        return Ok(ReplayProjectionDecodeStatus::Absent);
    };
    envelope.validate_metadata()?;
    let source_first_sequence_no = envelope.source_first_sequence_no;
    let source_event_count = envelope.source_event_count;
    let token = envelope.token;
    match envelope.payload_encoding {
        SessionProjectionPayloadEncoding::LegacyTranscriptV0190 => {
            Ok(ReplayProjectionDecodeStatus::Decoded {
                token,
                payload: ReplayProjectionPayload::LegacyTranscript(envelope.encoded_payload),
                source_first_sequence_no,
                source_event_count,
            })
        }
        SessionProjectionPayloadEncoding::DeterministicFrontierJsonV1 => {
            let payload = match serde_json::from_str::<zen_agent_domain::FrontierProjectionPayloadV1>(
                &envelope.encoded_payload,
            ) {
                Ok(payload) => payload,
                Err(_) => {
                    return Ok(ReplayProjectionDecodeStatus::Quarantined {
                        token,
                        reason_code: "projection_payload_decode_failed",
                    });
                }
            };
            if payload.validate().is_err()
                || payload.source_first_sequence_no != envelope.source_first_sequence_no
                || payload.source_last_sequence_no != envelope.source_last_sequence_no
                || payload.source_last_sequence_no != token.through_sequence_no
                || payload.source_event_count != envelope.source_event_count
            {
                return Ok(ReplayProjectionDecodeStatus::Quarantined {
                    token,
                    reason_code: "projection_payload_validation_failed",
                });
            }
            Ok(ReplayProjectionDecodeStatus::Decoded {
                token,
                payload: ReplayProjectionPayload::DeterministicFrontierJson(payload),
                source_first_sequence_no,
                source_event_count,
            })
        }
    }
}
